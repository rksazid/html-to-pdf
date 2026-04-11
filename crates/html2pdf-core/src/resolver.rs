use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::read::ZlibDecoder;
use image::ImageReader;
use reqwest::blocking::Client;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};
use ttf_parser::{name_id, Face, GlyphId};
use url::Url;

use crate::{
    analysis::{self, DocumentAnalysis},
    AssetKind, AssetPolicy, EngineConfig, FontFaceRule, FontSourceKind, IssueLevel, PlanningIssue,
    PreparedDocument, PreparedFont, PreparedImage, RenderError, RenderPlan, RenderRequest,
    ResolvedAsset, Result, ScriptExecutionResult, StylesheetInput, StylesheetOrigin,
};

pub fn prepare_document(
    request: &RenderRequest,
    config: &EngineConfig,
    html: String,
    analysis: DocumentAnalysis,
    mut plan: RenderPlan,
    script_result: ScriptExecutionResult,
) -> Result<PreparedDocument> {
    let base_url = parse_base_url(request.base_url.as_deref())?;
    let mut uses_remote_assets = analysis.uses_remote_assets;
    let mut assets = Vec::new();
    let mut images = Vec::new();
    let mut stylesheets = analysis
        .inline_stylesheets
        .iter()
        .cloned()
        .map(|content| StylesheetInput {
            origin: StylesheetOrigin::Inline,
            content,
        })
        .collect::<Vec<_>>();

    for (index, svg_markup) in analysis.inline_svgs.iter().enumerate() {
        images.push(load_inline_svg_resource(svg_markup, index)?);
    }

    for asset in &analysis.asset_references {
        let resolved_asset = resolve_asset(asset.kind, &asset.source, base_url.as_ref())?;
        if resolved_asset.is_remote {
            enforce_remote_policy(
                &request.asset_policy,
                config.allow_remote_assets,
                &resolved_asset,
            )?;
        }

        if asset.kind == AssetKind::Stylesheet {
            let content = load_text_resource(&resolved_asset.resolved_url)?;
            let stylesheet_analysis = analysis::analyze_stylesheet(&content);
            if stylesheet_analysis.uses_remote_assets {
                uses_remote_assets = true;
                plan.issues.push(PlanningIssue {
                    level: IssueLevel::Warning,
                    message: format!(
                        "stylesheet {} references additional remote assets",
                        resolved_asset.resolved_url
                    ),
                });
            }
            for feature in stylesheet_analysis.detected_features {
                if plan
                    .detected_features
                    .iter()
                    .any(|existing| existing.kind == feature.kind)
                {
                    continue;
                }
                plan.detected_features.push(feature);
            }
            stylesheets.push(StylesheetInput {
                origin: StylesheetOrigin::External(resolved_asset.resolved_url.clone()),
                content,
            });
        }

        if asset.kind == AssetKind::Image {
            images.push(load_image_resource(&resolved_asset)?);
        }

        assets.push(resolved_asset);
    }

    let style_model = crate::style::build_style_model(&stylesheets);
    let font_outcome = prepare_fonts(&style_model, base_url.as_ref(), request, config);
    assets.extend(font_outcome.assets.iter().cloned());
    if font_outcome.uses_remote_assets {
        uses_remote_assets = true;
    }

    crate::pipeline::reclassify_plan(request, config, &mut plan, uses_remote_assets);
    apply_font_outcome_to_plan(&mut plan, &font_outcome);
    crate::pipeline::recompute_execution_mode(&mut plan);

    // Surface script execution results in the plan.
    if script_result.scripts_found > 0 {
        if script_result.timed_out {
            plan.issues.push(PlanningIssue {
                level: IssueLevel::Warning,
                message: format!(
                    "script execution timed out after processing {}/{} scripts",
                    script_result.scripts_executed, script_result.scripts_found
                ),
            });
        }
        if script_result.scripts_skipped > 0 {
            for skip in &script_result.skip_reasons {
                plan.issues.push(PlanningIssue {
                    level: IssueLevel::Info,
                    message: format!(
                        "script {} skipped: {}",
                        skip.script_index, skip.reason
                    ),
                });
            }
        }
    }

    // Upgrade compatibility score now that external stylesheets are resolved.
    let stylesheet_features: Vec<crate::FeatureKind> = plan
        .detected_features
        .iter()
        .map(|f| f.kind)
        .collect();
    crate::pipeline::upgrade_compatibility_from_stylesheets(&mut plan, &stylesheet_features);

    Ok(PreparedDocument {
        html,
        plan,
        stylesheets,
        assets,
        images,
        fonts: font_outcome.fonts,
        style_model,
    })
}

fn resolve_asset(kind: AssetKind, source: &str, base_url: Option<&Url>) -> Result<ResolvedAsset> {
    let resolved_url = resolve_url(source, base_url)?;
    let is_remote = matches!(resolved_url.scheme(), "http" | "https");

    Ok(ResolvedAsset {
        kind,
        source: source.to_string(),
        resolved_url: resolved_url.to_string(),
        is_remote,
    })
}

fn resolve_url(value: &str, base_url: Option<&Url>) -> Result<Url> {
    if let Ok(url) = Url::parse(value) {
        return Ok(url);
    }

    let path = Path::new(value);
    if path.is_absolute() {
        return file_url_from_path(path);
    }

    let Some(base_url) = base_url else {
        return Err(RenderError::AssetResolution {
            asset: value.to_string(),
            reason: "relative asset requires a base URL".to_string(),
        });
    };

    base_url
        .join(value)
        .map_err(|error| RenderError::AssetResolution {
            asset: value.to_string(),
            reason: error.to_string(),
        })
}

fn parse_base_url(base_url: Option<&str>) -> Result<Option<Url>> {
    let Some(base_url) = base_url else {
        return Ok(None);
    };

    if let Ok(url) = Url::parse(base_url) {
        return Ok(Some(url));
    }

    let path = Path::new(base_url);
    if !path.is_absolute() {
        return Err(RenderError::InvalidBaseUrl(base_url.to_string()));
    }

    if path.is_dir() || base_url.ends_with('/') {
        return Url::from_directory_path(path)
            .map(Some)
            .map_err(|_| RenderError::InvalidBaseUrl(base_url.to_string()));
    }

    file_url_from_path(path).map(Some)
}

fn file_url_from_path(path: &Path) -> Result<Url> {
    Url::from_file_path(path).map_err(|_| RenderError::AssetResolution {
        asset: path.display().to_string(),
        reason: "path could not be converted to a file URL".to_string(),
    })
}

fn enforce_remote_policy(
    asset_policy: &AssetPolicy,
    allow_remote_assets: bool,
    asset: &ResolvedAsset,
) -> Result<()> {
    if matches!(asset_policy, AssetPolicy::LocalOnly) {
        return Err(RenderError::AssetResolution {
            asset: asset.source.clone(),
            reason: "remote asset blocked by request policy".to_string(),
        });
    }

    if !allow_remote_assets {
        return Err(RenderError::AssetResolution {
            asset: asset.source.clone(),
            reason: "remote asset blocked by engine configuration".to_string(),
        });
    }

    Ok(())
}

fn load_text_resource(resolved_url: &str) -> Result<String> {
    let url = Url::parse(resolved_url).map_err(|error| RenderError::ResourceLoad {
        url: resolved_url.to_string(),
        reason: error.to_string(),
    })?;

    match url.scheme() {
        "file" => {
            let path = url.to_file_path().map_err(|_| RenderError::ResourceLoad {
                url: resolved_url.to_string(),
                reason: "invalid file URL".to_string(),
            })?;
            fs::read_to_string(path).map_err(|error| RenderError::ResourceLoad {
                url: resolved_url.to_string(),
                reason: error.to_string(),
            })
        }
        "http" | "https" => {
            let client = Client::builder()
                .build()
                .map_err(|error| RenderError::ResourceLoad {
                    url: resolved_url.to_string(),
                    reason: error.to_string(),
                })?;
            client
                .get(resolved_url)
                .send()
                .and_then(|response| response.error_for_status())
                .map_err(|error| RenderError::ResourceLoad {
                    url: resolved_url.to_string(),
                    reason: error.to_string(),
                })?
                .text()
                .map_err(|error| RenderError::ResourceLoad {
                    url: resolved_url.to_string(),
                    reason: error.to_string(),
                })
        }
        _ => Err(RenderError::ResourceLoad {
            url: resolved_url.to_string(),
            reason: "unsupported resource scheme".to_string(),
        }),
    }
}

fn load_image_resource(asset: &ResolvedAsset) -> Result<PreparedImage> {
    let bytes = load_binary_resource(&asset.resolved_url)?;
    if looks_like_svg_asset(&asset.resolved_url, &bytes) {
        return rasterize_svg_resource(
            String::from_utf8_lossy(&bytes).as_ref(),
            asset.source.clone(),
            asset.resolved_url.clone(),
        );
    }

    let reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| RenderError::ResourceLoad {
            url: asset.resolved_url.clone(),
            reason: error.to_string(),
        })?;
    let image = reader.decode().map_err(|error| RenderError::ResourceLoad {
        url: asset.resolved_url.clone(),
        reason: error.to_string(),
    })?;
    let rgb = image.to_rgb8();

    Ok(PreparedImage {
        source: asset.source.clone(),
        resolved_url: asset.resolved_url.clone(),
        width: rgb.width(),
        height: rgb.height(),
        pixels: rgb.into_raw(),
    })
}

fn load_inline_svg_resource(svg_markup: &str, index: usize) -> Result<PreparedImage> {
    rasterize_svg_resource(
        svg_markup,
        svg_markup.to_string(),
        format!("inline-svg://{}", index + 1),
    )
}

fn load_binary_resource(resolved_url: &str) -> Result<Vec<u8>> {
    let url = Url::parse(resolved_url).map_err(|error| RenderError::ResourceLoad {
        url: resolved_url.to_string(),
        reason: error.to_string(),
    })?;

    match url.scheme() {
        "file" => {
            let path = url.to_file_path().map_err(|_| RenderError::ResourceLoad {
                url: resolved_url.to_string(),
                reason: "invalid file URL".to_string(),
            })?;
            fs::read(path).map_err(|error| RenderError::ResourceLoad {
                url: resolved_url.to_string(),
                reason: error.to_string(),
            })
        }
        "http" | "https" => {
            let client = Client::builder()
                .build()
                .map_err(|error| RenderError::ResourceLoad {
                    url: resolved_url.to_string(),
                    reason: error.to_string(),
                })?;
            client
                .get(resolved_url)
                .send()
                .and_then(|response| response.error_for_status())
                .map_err(|error| RenderError::ResourceLoad {
                    url: resolved_url.to_string(),
                    reason: error.to_string(),
                })?
                .bytes()
                .map(|bytes| bytes.to_vec())
                .map_err(|error| RenderError::ResourceLoad {
                    url: resolved_url.to_string(),
                    reason: error.to_string(),
                })
        }
        _ => Err(RenderError::ResourceLoad {
            url: resolved_url.to_string(),
            reason: "unsupported resource scheme".to_string(),
        }),
    }
}

fn rasterize_svg_resource(
    svg_markup: &str,
    source: String,
    resolved_url: String,
) -> Result<PreparedImage> {
    let options = Options::default();
    let tree = Tree::from_str(svg_markup, &options).map_err(|error| RenderError::ResourceLoad {
        url: resolved_url.clone(),
        reason: error.to_string(),
    })?;
    let size = tree.size().to_int_size();
    let mut pixmap =
        Pixmap::new(size.width(), size.height()).ok_or_else(|| RenderError::ResourceLoad {
            url: resolved_url.clone(),
            reason: "failed to allocate SVG raster surface".to_string(),
        })?;
    resvg::render(&tree, Transform::default(), &mut pixmap.as_mut());

    Ok(PreparedImage {
        source,
        resolved_url,
        width: pixmap.width(),
        height: pixmap.height(),
        pixels: rgba_to_rgb(pixmap.data()),
    })
}

#[derive(Debug, Default)]
struct FontPreparationOutcome {
    fonts: Vec<PreparedFont>,
    assets: Vec<ResolvedAsset>,
    issues: Vec<PlanningIssue>,
    uses_remote_assets: bool,
}

fn prepare_fonts(
    style_model: &crate::StyleModel,
    document_base_url: Option<&Url>,
    request: &RenderRequest,
    config: &EngineConfig,
) -> FontPreparationOutcome {
    let mut outcome = FontPreparationOutcome::default();

    for stylesheet in &style_model.stylesheets {
        let stylesheet_base_url = stylesheet_base_url(&stylesheet.origin, document_base_url);

        for font_face in &stylesheet.font_faces {
            if let Some((font, asset)) = prepare_font_face(
                font_face,
                stylesheet_base_url.as_ref(),
                request,
                config,
                &mut outcome,
            ) {
                if asset.is_remote {
                    outcome.uses_remote_assets = true;
                }
                outcome.assets.push(asset);
                outcome.fonts.push(font);
            }
        }
    }

    outcome
}

fn stylesheet_base_url(origin: &StylesheetOrigin, document_base_url: Option<&Url>) -> Option<Url> {
    match origin {
        StylesheetOrigin::Inline => document_base_url.cloned(),
        StylesheetOrigin::External(url) => Url::parse(url).ok(),
    }
}

fn prepare_font_face(
    font_face: &FontFaceRule,
    stylesheet_base_url: Option<&Url>,
    request: &RenderRequest,
    config: &EngineConfig,
    outcome: &mut FontPreparationOutcome,
) -> Option<(PreparedFont, ResolvedAsset)> {
    let mut last_reason = None;

    for source in &font_face.sources {
        match &source.kind {
            FontSourceKind::Local(name) => {
                let Some((resolved_asset, bytes)) =
                    resolve_local_font_source(name, request, config, font_face, &mut last_reason)
                else {
                    continue;
                };

                if resolved_asset.is_remote {
                    outcome.uses_remote_assets = true;
                }

                match build_prepared_font(font_face, name, &resolved_asset, bytes) {
                    Ok(font) => return Some((font, resolved_asset)),
                    Err(error) => {
                        last_reason = Some(format!(
                            "font face {} could not embed {}: {}",
                            font_face.font_family, resolved_asset.resolved_url, error
                        ));
                    }
                }
            }
            FontSourceKind::Url(url) => {
                if !supports_font_source(url, source.format_hint.as_deref()) {
                    last_reason = Some(format!(
                        "font face {} source {} is not a supported embeddable font resource",
                        font_face.font_family, url
                    ));
                    continue;
                }

                let resolved_asset = match resolve_asset(AssetKind::Font, url, stylesheet_base_url)
                {
                    Ok(asset) => asset,
                    Err(error) => {
                        last_reason = Some(format!(
                            "font face {} could not resolve {}: {}",
                            font_face.font_family, url, error
                        ));
                        continue;
                    }
                };

                if resolved_asset.is_remote {
                    if let Err(error) = enforce_remote_policy(
                        &request.asset_policy,
                        config.allow_remote_assets,
                        &resolved_asset,
                    ) {
                        last_reason = Some(format!(
                            "font face {} could not load {}: {}",
                            font_face.font_family, resolved_asset.resolved_url, error
                        ));
                        continue;
                    }
                }

                let bytes = match load_binary_resource(&resolved_asset.resolved_url) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        last_reason = Some(format!(
                            "font face {} could not load {}: {}",
                            font_face.font_family, resolved_asset.resolved_url, error
                        ));
                        continue;
                    }
                };

                match build_prepared_font(font_face, url, &resolved_asset, bytes) {
                    Ok(font) => return Some((font, resolved_asset)),
                    Err(error) => {
                        last_reason = Some(format!(
                            "font face {} could not embed {}: {}",
                            font_face.font_family, resolved_asset.resolved_url, error
                        ));
                    }
                }
            }
        }
    }

    outcome.issues.push(PlanningIssue {
        level: IssueLevel::Warning,
        message: last_reason.unwrap_or_else(|| {
            format!(
                "font face {} did not provide an embeddable supported font source",
                font_face.font_family
            )
        }),
    });

    None
}

fn resolve_local_font_source(
    name: &str,
    request: &RenderRequest,
    config: &EngineConfig,
    font_face: &FontFaceRule,
    last_reason: &mut Option<String>,
) -> Option<(ResolvedAsset, Vec<u8>)> {
    let requested = normalize_local_font_lookup(name);
    let mut candidates = configured_local_font_roots(config);
    candidates.extend(default_system_font_roots());

    if let Some(base_url) = request.base_url.as_deref() {
        if let Ok(Some(url)) = parse_base_url(Some(base_url)) {
            if url.scheme() == "file" {
                if let Ok(path) = url.to_file_path() {
                    if let Some(parent) = path.parent() {
                        candidates.push(parent.to_path_buf());
                    }
                }
            }
        }
    }

    let mut visited = Vec::<PathBuf>::new();
    for root in candidates {
        if !root.exists() {
            continue;
        }
        let canonical = root.canonicalize().unwrap_or(root);
        if visited.contains(&canonical) {
            continue;
        }
        visited.push(canonical.clone());

        if let Some((resolved_asset, bytes)) = search_local_font_root(&canonical, &requested) {
            return Some((resolved_asset, bytes));
        }
    }

    *last_reason = Some(format!(
        "font face {} could not resolve local({name}) from configured or system font paths",
        font_face.font_family
    ));
    None
}

fn configured_local_font_roots(config: &EngineConfig) -> Vec<PathBuf> {
    config
        .local_font_paths
        .iter()
        .cloned()
        .filter(|path| !path.as_os_str().is_empty())
        .collect()
}

fn default_system_font_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();

    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Library/Fonts"));
    }

    roots.push(PathBuf::from("/Library/Fonts"));
    roots.push(PathBuf::from("/System/Library/Fonts"));
    roots.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
    roots
}

fn search_local_font_root(root: &Path, requested: &str) -> Option<(ResolvedAsset, Vec<u8>)> {
    let mut stack = vec![root.to_path_buf()];

    while let Some(path) = stack.pop() {
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let child_path = entry.path();
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };

            if metadata.is_dir() {
                stack.push(child_path);
                continue;
            }

            if !is_local_font_candidate(&child_path) {
                continue;
            }

            let bytes = match fs::read(&child_path) {
                Ok(bytes) => bytes,
                Err(_) => continue,
            };

            if !local_font_matches(&child_path, &bytes, requested) {
                continue;
            }

            let resolved_url = match file_url_from_path(&child_path) {
                Ok(url) => url.to_string(),
                Err(_) => continue,
            };

            let resolved_asset = ResolvedAsset {
                kind: AssetKind::Font,
                source: child_path.display().to_string(),
                resolved_url,
                is_remote: false,
            };

            return Some((resolved_asset, bytes));
        }
    }

    None
}

fn is_local_font_candidate(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };

    matches!(extension.to_ascii_lowercase().as_str(), "ttf" | "woff")
}

fn local_font_matches(path: &Path, bytes: &[u8], requested: &str) -> bool {
    let file_stem_matches = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(normalize_local_font_lookup)
        .is_some_and(|stem| stem == requested);

    if file_stem_matches {
        return true;
    }

    let fake_asset = ResolvedAsset {
        kind: AssetKind::Font,
        source: path.display().to_string(),
        resolved_url: path.display().to_string(),
        is_remote: false,
    };
    let Ok(data) = normalize_font_data(&fake_asset, bytes.to_vec()) else {
        return false;
    };
    let Ok(face) = Face::parse(&data, 0) else {
        return false;
    };

    let post_script_match = extract_post_script_name(&face)
        .map(|name| normalize_local_font_lookup(&name) == requested)
        .unwrap_or(false);
    if post_script_match {
        return true;
    }

    face.names()
        .into_iter()
        .filter(|name| name.is_unicode())
        .any(|name| {
            name.to_string()
                .map(|value| normalize_local_font_lookup(&value) == requested)
                .unwrap_or(false)
        })
}

fn normalize_local_font_lookup(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(|character| character.to_lowercase())
        .collect()
}

fn supports_font_source(url: &str, format_hint: Option<&str>) -> bool {
    if let Some(format_hint) = format_hint {
        let normalized = format_hint.trim().to_ascii_lowercase();
        if normalized.contains("truetype") {
            return true;
        }
        if normalized == "woff" {
            return true;
        }
        if normalized == "woff2" {
            return true;
        }
        if normalized.contains("opentype") {
            return false;
        }
    }

    let lower = url.to_ascii_lowercase();
    lower.ends_with(".ttf") || lower.ends_with(".woff") || lower.ends_with(".woff2")
}

fn build_prepared_font(
    font_face: &FontFaceRule,
    source: &str,
    asset: &ResolvedAsset,
    data: Vec<u8>,
) -> Result<PreparedFont> {
    let data = normalize_font_data(asset, data)?;
    let face = Face::parse(&data, 0).map_err(|error| RenderError::ResourceLoad {
        url: asset.resolved_url.clone(),
        reason: error.to_string(),
    })?;

    if !face.is_outline_embedding_allowed() {
        return Err(RenderError::ResourceLoad {
            url: asset.resolved_url.clone(),
            reason: "font does not permit outline embedding".to_string(),
        });
    }

    let bbox = face.global_bounding_box();
    let post_script_name = extract_post_script_name(&face)
        .unwrap_or_else(|| derive_post_script_name(font_face))
        .to_string();
    let widths = collect_pdf_widths(&face);

    Ok(PreparedFont {
        family: font_face.font_family.clone(),
        weight: font_face.font_weight,
        italic: font_face.italic,
        source: source.to_string(),
        resolved_url: asset.resolved_url.clone(),
        post_script_name: sanitize_post_script_name(&post_script_name),
        units_per_em: face.units_per_em(),
        ascender: face.ascender(),
        descender: face.descender(),
        line_gap: face.line_gap(),
        italic_angle: face.italic_angle(),
        bbox_left: bbox.x_min,
        bbox_bottom: bbox.y_min,
        bbox_right: bbox.x_max,
        bbox_top: bbox.y_max,
        monospaced: face.is_monospaced(),
        data,
        widths,
    })
}

fn normalize_font_data(asset: &ResolvedAsset, data: Vec<u8>) -> Result<Vec<u8>> {
    let sfnt_data = if data.starts_with(b"wOFF") {
        decode_woff_font(&data, &asset.resolved_url)?
    } else if data.starts_with(b"wOF2") {
        decode_woff2_font(&data, &asset.resolved_url)?
    } else {
        data
    };

    let Some(magic) = sfnt_data.get(0..4) else {
        return Err(RenderError::ResourceLoad {
            url: asset.resolved_url.clone(),
            reason: "font data is too short".to_string(),
        });
    };

    if magic != [0x00, 0x01, 0x00, 0x00] && magic != b"true" {
        return Err(RenderError::ResourceLoad {
            url: asset.resolved_url.clone(),
            reason: "only TrueType outline fonts are embeddable in the current PDF backend"
                .to_string(),
        });
    }

    prune_sfnt_tables(&sfnt_data, &asset.resolved_url)
}

fn decode_woff_font(data: &[u8], url: &str) -> Result<Vec<u8>> {
    if data.len() < 44 {
        return Err(RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "WOFF header is truncated".to_string(),
        });
    }

    let flavor = read_u32(data, 4, url, "WOFF flavor")?;
    let length = read_u32(data, 8, url, "WOFF length")? as usize;
    let num_tables = read_u16(data, 12, url, "WOFF table count")? as usize;
    let total_sfnt_size = read_u32(data, 16, url, "WOFF sfnt size")? as usize;

    if length > data.len() {
        return Err(RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "WOFF payload is truncated".to_string(),
        });
    }

    let directory_end = 44usize
        .checked_add(
            num_tables
                .checked_mul(20)
                .ok_or_else(|| RenderError::ResourceLoad {
                    url: url.to_string(),
                    reason: "WOFF table directory is too large".to_string(),
                })?,
        )
        .ok_or_else(|| RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "WOFF table directory overflows".to_string(),
        })?;

    if directory_end > data.len() {
        return Err(RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "WOFF table directory is truncated".to_string(),
        });
    }

    let mut records = Vec::with_capacity(num_tables);
    for index in 0..num_tables {
        let offset = 44 + index * 20;
        records.push(WoffTableRecord {
            tag: read_u32(data, offset, url, "WOFF table tag")?,
            source_offset: read_u32(data, offset + 4, url, "WOFF table offset")? as usize,
            compressed_length: read_u32(data, offset + 8, url, "WOFF table compressed length")?
                as usize,
            original_length: read_u32(data, offset + 12, url, "WOFF table original length")?
                as usize,
            checksum: read_u32(data, offset + 16, url, "WOFF table checksum")?,
        });
    }

    records.sort_by_key(|record| record.tag);

    let mut table_data = Vec::with_capacity(records.len());
    for record in &records {
        let end = record
            .source_offset
            .checked_add(record.compressed_length)
            .ok_or_else(|| RenderError::ResourceLoad {
                url: url.to_string(),
                reason: "WOFF table range overflows".to_string(),
            })?;
        if end > data.len() {
            return Err(RenderError::ResourceLoad {
                url: url.to_string(),
                reason: "WOFF table payload is truncated".to_string(),
            });
        }

        let slice = &data[record.source_offset..end];
        let bytes = if record.compressed_length < record.original_length {
            let mut decoder = ZlibDecoder::new(slice);
            let mut decoded = Vec::with_capacity(record.original_length);
            decoder
                .read_to_end(&mut decoded)
                .map_err(|error| RenderError::ResourceLoad {
                    url: url.to_string(),
                    reason: format!("WOFF table decompression failed: {error}"),
                })?;
            if decoded.len() != record.original_length {
                return Err(RenderError::ResourceLoad {
                    url: url.to_string(),
                    reason: "WOFF table decompressed to an unexpected length".to_string(),
                });
            }
            decoded
        } else {
            if record.compressed_length != record.original_length {
                return Err(RenderError::ResourceLoad {
                    url: url.to_string(),
                    reason: "WOFF table uses an invalid stored length".to_string(),
                });
            }
            slice.to_vec()
        };
        table_data.push(bytes);
    }

    let num_tables_u16 = num_tables as u16;
    let entry_selector = if num_tables <= 1 {
        0
    } else {
        (usize::BITS - 1 - num_tables.leading_zeros()) as u16
    };
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = num_tables_u16
        .checked_mul(16)
        .and_then(|value| value.checked_sub(search_range))
        .ok_or_else(|| RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "WOFF table directory metrics overflow".to_string(),
        })?;

    let mut sfnt = Vec::with_capacity(total_sfnt_size.max(12 + num_tables * 16));
    push_u32(&mut sfnt, flavor);
    push_u16(&mut sfnt, num_tables_u16);
    push_u16(&mut sfnt, search_range);
    push_u16(&mut sfnt, entry_selector);
    push_u16(&mut sfnt, range_shift);

    let mut table_offset = 12 + num_tables * 16;
    let mut offsets = Vec::with_capacity(table_data.len());
    for bytes in &table_data {
        offsets.push(table_offset);
        table_offset += bytes.len();
        table_offset = align4(table_offset);
    }

    for (record, offset) in records.iter().zip(offsets.iter()) {
        push_u32(&mut sfnt, record.tag);
        push_u32(&mut sfnt, record.checksum);
        push_u32(&mut sfnt, *offset as u32);
        push_u32(&mut sfnt, record.original_length as u32);
    }

    for bytes in table_data {
        sfnt.extend_from_slice(&bytes);
        while sfnt.len() % 4 != 0 {
            sfnt.push(0);
        }
    }

    Ok(sfnt)
}

fn decode_woff2_font(data: &[u8], url: &str) -> Result<Vec<u8>> {
    let temp_root = std::env::temp_dir().join(format!(
        "html2pdf-woff2-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&temp_root).map_err(|error| RenderError::ResourceLoad {
        url: url.to_string(),
        reason: format!("failed to create temporary WOFF2 directory: {error}"),
    })?;

    let input_path = temp_root.join("font.woff2");
    let output_path = temp_root.join("font.ttf");
    fs::write(&input_path, data).map_err(|error| RenderError::ResourceLoad {
        url: url.to_string(),
        reason: format!("failed to stage temporary WOFF2 file: {error}"),
    })?;

    let status = Command::new("woff2_decompress")
        .arg(&input_path)
        .status()
        .map_err(|error| RenderError::ResourceLoad {
            url: url.to_string(),
            reason: format!("failed to execute woff2_decompress: {error}"),
        })?;

    if !status.success() {
        cleanup_woff2_temp_files(&temp_root, &input_path, &output_path);
        return Err(RenderError::ResourceLoad {
            url: url.to_string(),
            reason: format!("woff2_decompress exited with status {status}"),
        });
    }

    let bytes = fs::read(&output_path).map_err(|error| RenderError::ResourceLoad {
        url: url.to_string(),
        reason: format!("failed to read decompressed WOFF2 output: {error}"),
    })?;
    cleanup_woff2_temp_files(&temp_root, &input_path, &output_path);
    Ok(bytes)
}

fn prune_sfnt_tables(data: &[u8], url: &str) -> Result<Vec<u8>> {
    if data.len() < 12 {
        return Err(RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "sfnt header is truncated".to_string(),
        });
    }

    let flavor = read_u32(data, 0, url, "sfnt flavor")?;
    let num_tables = read_u16(data, 4, url, "sfnt table count")? as usize;
    let directory_len = 12usize
        .checked_add(
            num_tables
                .checked_mul(16)
                .ok_or_else(|| RenderError::ResourceLoad {
                    url: url.to_string(),
                    reason: "sfnt table directory is too large".to_string(),
                })?,
        )
        .ok_or_else(|| RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "sfnt table directory overflows".to_string(),
        })?;

    if directory_len > data.len() {
        return Err(RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "sfnt table directory is truncated".to_string(),
        });
    }

    let mut tables = Vec::new();
    for index in 0..num_tables {
        let offset = 12 + index * 16;
        let tag = read_u32(data, offset, url, "sfnt table tag")?;
        if !should_keep_sfnt_table(tag) {
            continue;
        }
        let source_offset = read_u32(data, offset + 8, url, "sfnt table offset")? as usize;
        let original_length = read_u32(data, offset + 12, url, "sfnt table length")? as usize;
        let source_end = source_offset.checked_add(original_length).ok_or_else(|| {
            RenderError::ResourceLoad {
                url: url.to_string(),
                reason: "sfnt table range overflows".to_string(),
            }
        })?;
        if source_end > data.len() {
            return Err(RenderError::ResourceLoad {
                url: url.to_string(),
                reason: "sfnt table payload is truncated".to_string(),
            });
        }
        tables.push(SfntTableRecord {
            tag,
            checksum: read_u32(data, offset + 4, url, "sfnt table checksum")?,
            data: data[source_offset..source_end].to_vec(),
        });
    }

    if !has_required_sfnt_tables(&tables) {
        return Err(RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "sfnt font is missing required TrueType tables after pruning".to_string(),
        });
    }

    if tables.len() == num_tables {
        return Ok(data.to_vec());
    }

    tables.sort_by_key(|table| table.tag);
    let num_tables_u16 = tables.len() as u16;
    let entry_selector = if tables.len() <= 1 {
        0
    } else {
        (usize::BITS - 1 - tables.len().leading_zeros()) as u16
    };
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = num_tables_u16
        .checked_mul(16)
        .and_then(|value| value.checked_sub(search_range))
        .ok_or_else(|| RenderError::ResourceLoad {
            url: url.to_string(),
            reason: "sfnt table directory metrics overflow".to_string(),
        })?;

    let mut subset = Vec::new();
    push_u32(&mut subset, flavor);
    push_u16(&mut subset, num_tables_u16);
    push_u16(&mut subset, search_range);
    push_u16(&mut subset, entry_selector);
    push_u16(&mut subset, range_shift);

    let mut table_offset = 12 + tables.len() * 16;
    let mut offsets = Vec::with_capacity(tables.len());
    for table in &tables {
        offsets.push(table_offset);
        table_offset += table.data.len();
        table_offset = align4(table_offset);
    }

    for (table, offset) in tables.iter().zip(offsets.iter()) {
        push_u32(&mut subset, table.tag);
        push_u32(&mut subset, table.checksum);
        push_u32(&mut subset, *offset as u32);
        push_u32(&mut subset, table.data.len() as u32);
    }

    for table in tables {
        subset.extend_from_slice(&table.data);
        while subset.len() % 4 != 0 {
            subset.push(0);
        }
    }

    Ok(subset)
}

fn cleanup_woff2_temp_files(root: &Path, input_path: &Path, output_path: &Path) {
    let _ = fs::remove_file(input_path);
    let _ = fs::remove_file(output_path);
    let _ = fs::remove_dir(root);
}

struct SfntTableRecord {
    tag: u32,
    checksum: u32,
    data: Vec<u8>,
}

fn should_keep_sfnt_table(tag: u32) -> bool {
    !matches!(
        tag,
        0x43424c43
            | 0x43424454
            | 0x45424c43
            | 0x45424454
            | 0x73626978
            | 0x434f4c52
            | 0x4350414c
            | 0x53564720
            | 0x47444546
            | 0x47504f53
            | 0x47535542
            | 0x4d415448
            | 0x66656174
            | 0x6d6f7278
            | 0x6b657278
            | 0x7472616b
            | 0x616e6b72
            | 0x61766172
            | 0x66766172
            | 0x67766172
            | 0x68766172
            | 0x6d766172
            | 0x76766172
            | 0x53544154
    )
}

fn has_required_sfnt_tables(tables: &[SfntTableRecord]) -> bool {
    let tags = tables.iter().map(|table| table.tag).collect::<Vec<_>>();
    tags.contains(&0x68656164)
        && tags.contains(&0x68686561)
        && tags.contains(&0x6d617870)
        && tags.contains(&0x686d7478)
        && tags.contains(&0x636d6170)
        && tags.contains(&0x6c6f6361)
        && tags.contains(&0x676c7966)
}

struct WoffTableRecord {
    tag: u32,
    source_offset: usize,
    compressed_length: usize,
    original_length: usize,
    checksum: u32,
}

fn read_u16(data: &[u8], offset: usize, url: &str, label: &str) -> Result<u16> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or_else(|| RenderError::ResourceLoad {
            url: url.to_string(),
            reason: format!("{label} is truncated"),
        })?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], offset: usize, url: &str, label: &str) -> Result<u32> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| RenderError::ResourceLoad {
            url: url.to_string(),
            reason: format!("{label} is truncated"),
        })?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

fn extract_post_script_name(face: &Face<'_>) -> Option<String> {
    face.names()
        .into_iter()
        .find(|name| name.name_id == name_id::POST_SCRIPT_NAME && name.is_unicode())
        .and_then(|name| name.to_string())
}

fn derive_post_script_name(font_face: &FontFaceRule) -> String {
    let style = match (font_face.font_weight >= 600, font_face.italic) {
        (true, true) => "BoldItalic",
        (true, false) => "Bold",
        (false, true) => "Italic",
        (false, false) => "Regular",
    };
    format!(
        "{}-{style}",
        sanitize_post_script_name(&font_face.font_family)
    )
}

fn sanitize_post_script_name(value: &str) -> String {
    let filtered = value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '-')
        .collect::<String>();

    if filtered.is_empty() {
        "Html2PdfFont".to_string()
    } else {
        filtered
    }
}

fn collect_pdf_widths(face: &Face<'_>) -> Vec<u16> {
    let default_width = face
        .glyph_hor_advance(GlyphId(0))
        .unwrap_or(face.units_per_em() / 2);

    (32u8..=126u8)
        .map(|code| {
            face.glyph_index(code as char)
                .and_then(|glyph| face.glyph_hor_advance(glyph))
                .unwrap_or(default_width)
        })
        .map(|advance| scale_font_metric(advance as i32, face.units_per_em()))
        .collect()
}

fn scale_font_metric(value: i32, units_per_em: u16) -> u16 {
    ((value as f32 * 1000.0) / units_per_em as f32)
        .round()
        .max(0.0) as u16
}

fn apply_font_outcome_to_plan(plan: &mut RenderPlan, outcome: &FontPreparationOutcome) {
    let had_webfont_issue = plan
        .issues
        .iter()
        .any(|issue| issue.message.contains("custom web font"));

    plan.issues
        .retain(|issue| !issue.message.contains("custom web font"));

    if outcome.issues.is_empty() {
        if had_webfont_issue
            && outcome.fonts.is_empty()
            && plan
                .detected_features
                .iter()
                .any(|feature| feature.kind == crate::FeatureKind::WebFont)
        {
            plan.issues.push(PlanningIssue {
                level: IssueLevel::Warning,
                message: "custom web font inputs were detected but no supported embeddable font source was prepared".to_string(),
            });
        }
        return;
    }

    plan.issues.extend(outcome.issues.iter().cloned());
}

fn rgba_to_rgb(pixels: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((pixels.len() / 4) * 3);

    for chunk in pixels.chunks_exact(4) {
        let alpha = chunk[3] as u16;
        let red = blend_channel(chunk[0], alpha);
        let green = blend_channel(chunk[1], alpha);
        let blue = blend_channel(chunk[2], alpha);
        rgb.extend_from_slice(&[red, green, blue]);
    }

    rgb
}

fn blend_channel(value: u8, alpha: u16) -> u8 {
    (((value as u16 * alpha) + (255 * (255 - alpha))) / 255) as u8
}

fn looks_like_svg_asset(resolved_url: &str, bytes: &[u8]) -> bool {
    if resolved_url.to_ascii_lowercase().ends_with(".svg") {
        return true;
    }

    let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]);
    let trimmed = prefix.trim_start_matches(char::is_whitespace);
    trimmed.starts_with("<svg") || trimmed.starts_with("<?xml")
}
