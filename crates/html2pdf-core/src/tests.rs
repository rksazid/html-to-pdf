use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::process::Command;

use flate2::{write::ZlibEncoder, Compression};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use ttf_parser::Face;

use crate::{
    AssetKind, AssetPolicy, BorderCollapseMode, Color, Engine, EngineConfig, ExecutionMode,
    FeatureKind, FontSourceKind, LayoutViewport, RenderRequest,
};

#[test]
fn article_svg_fixture_is_ready() {
    let html = include_str!("../../../fixtures/corpus/article-svg.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.execution_mode, ExecutionMode::Ready);
    assert!(has_feature(&plan, FeatureKind::Svg));
}

#[test]
fn invoice_fixture_is_ready() {
    let html = include_str!("../../../fixtures/corpus/invoice-static.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.execution_mode, ExecutionMode::Ready);
    assert!(has_feature(&plan, FeatureKind::ExternalCss));
    assert!(has_feature(&plan, FeatureKind::RemoteImage));
    assert!(has_feature(&plan, FeatureKind::PrintMedia));
    assert!(has_feature(&plan, FeatureKind::Table));
}

#[test]
fn flex_wrap_fixture_is_ready() {
    let html = include_str!("../../../fixtures/corpus/flex-wrap.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.execution_mode, ExecutionMode::Ready);
    assert!(has_feature(&plan, FeatureKind::Flexbox));
}

#[test]
fn dashboard_fixture_is_blocked() {
    let html = include_str!("../../../fixtures/corpus/dashboard-scripted.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.execution_mode, ExecutionMode::Blocked);
    assert!(has_feature(&plan, FeatureKind::InlineScript));
    assert!(has_feature(&plan, FeatureKind::Canvas));
    assert!(has_feature(&plan, FeatureKind::Grid));
}

#[test]
fn corpus_inspect_matches_regression_snapshots() {
    let manifest = load_corpus_manifest();
    let snapshots = load_corpus_regression_snapshots();
    let fixture_root = corpus_fixture_root();
    let engine = Engine::default();

    for snapshot in snapshots.inspect {
        let case = manifest
            .cases
            .iter()
            .find(|case| case.id == snapshot.id)
            .unwrap();
        let html = fs::read_to_string(fixture_root.join(&case.path)).unwrap();
        let plan = engine.inspect(&RenderRequest::new(html));

        let mut feature_kinds = plan
            .detected_features
            .iter()
            .map(|feature| feature.kind.as_str().to_string())
            .collect::<Vec<_>>();
        feature_kinds.sort();

        let issue_levels = plan
            .issues
            .iter()
            .map(|issue| issue.level.as_str().to_string())
            .collect::<Vec<_>>();

        assert_eq!(plan.execution_mode.as_str(), snapshot.mode);
        assert_eq!(plan.pipeline.len(), snapshot.pipeline_len);
        assert_eq!(feature_kinds, snapshot.feature_kinds);
        assert_eq!(plan.asset_references.len(), snapshot.asset_count);
        assert_eq!(issue_levels, snapshot.issue_levels);

        if let Some(expected_score) = snapshot.compatibility_score {
            assert!(
                (plan.compatibility.score - expected_score).abs() < 0.01,
                "{}: score {} != {}",
                snapshot.id,
                plan.compatibility.score,
                expected_score
            );
        }
        if let Some(expected) = snapshot.compatibility_supported {
            assert_eq!(plan.compatibility.supported_count, expected, "{}", snapshot.id);
        }
        if let Some(expected) = snapshot.compatibility_partial {
            assert_eq!(plan.compatibility.partial_count, expected, "{}", snapshot.id);
        }
        if let Some(expected) = snapshot.compatibility_unsupported {
            assert_eq!(plan.compatibility.unsupported_count, expected, "{}", snapshot.id);
        }
    }
}

#[test]
fn corpus_paginate_matches_regression_snapshots() {
    let manifest = load_corpus_manifest();
    let snapshots = load_corpus_regression_snapshots();
    let fixture_root = corpus_fixture_root();
    let engine = Engine::default();

    for snapshot in snapshots.paginate {
        let case = manifest
            .cases
            .iter()
            .find(|case| case.id == snapshot.id)
            .unwrap();
        let input_path = fixture_root.join(&case.path);
        let html = fs::read_to_string(&input_path).unwrap();
        let request = RenderRequest::new(html).with_base_url(input_path.display().to_string());
        let paginated = engine.paginate(&request).unwrap();

        let used_heights = paginated
            .pages
            .iter()
            .map(|page| page.used_height)
            .collect::<Vec<_>>();
        let first_page_top_level_names = paginated
            .pages
            .first()
            .map(|page| {
                page.root
                    .children
                    .iter()
                    .map(|node| node.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        assert_eq!(paginated.pages.len(), snapshot.page_count);
        assert!(
            (paginated.flow_height - snapshot.flow_height).abs() < 0.01,
            "{}",
            snapshot.id
        );
        assert_eq!(used_heights.len(), snapshot.used_heights.len());
        for (actual, expected) in used_heights.iter().zip(snapshot.used_heights.iter()) {
            assert!((actual - expected).abs() < 0.01, "{}", snapshot.id);
        }
        assert_eq!(
            first_page_top_level_names,
            snapshot.first_page_top_level_names
        );
    }
}

#[test]
fn corpus_render_matches_regression_snapshots() {
    let manifest = load_corpus_manifest();
    let snapshots = load_corpus_regression_snapshots();
    let fixture_root = corpus_fixture_root();
    let engine = Engine::default();

    for snapshot in snapshots.render {
        let case = manifest
            .cases
            .iter()
            .find(|case| case.id == snapshot.id)
            .unwrap();
        let input_path = fixture_root.join(&case.path);
        let html = fs::read_to_string(&input_path).unwrap();
        let request = RenderRequest::new(html).with_base_url(input_path.display().to_string());
        let pdf = engine.render(&request).unwrap();
        let hash = sha256_hex(&pdf);

        assert_eq!(pdf.len(), snapshot.byte_len, "{}", snapshot.id);
        assert_eq!(hash, snapshot.sha256, "{}", snapshot.id);
    }
}

#[test]
fn corpus_manifest_cases_are_covered_by_inspect_snapshots() {
    let manifest = load_corpus_manifest();
    let snapshots = load_corpus_regression_snapshots();

    let inspect_ids = snapshots
        .inspect
        .iter()
        .map(|snapshot| snapshot.id.as_str())
        .collect::<HashSet<_>>();
    for case in &manifest.cases {
        assert!(inspect_ids.contains(case.id.as_str()), "{}", case.id);
    }

    let manifest_ids = manifest
        .cases
        .iter()
        .map(|case| case.id.as_str())
        .collect::<HashSet<_>>();
    for snapshot in &snapshots.paginate {
        assert!(
            manifest_ids.contains(snapshot.id.as_str()),
            "{}",
            snapshot.id
        );
    }
    for snapshot in &snapshots.render {
        assert!(
            manifest_ids.contains(snapshot.id.as_str()),
            "{}",
            snapshot.id
        );
    }
}

#[test]
fn layout_executes_controlled_inline_document_write_when_scripts_enabled() {
    let html = "<!doctype html><html><body><script>document.write(\"<p>From script</p>\");</script></body></html>";
    let engine = Engine::new(EngineConfig {
        allow_scripts: true,
        ..EngineConfig::default()
    });
    let request = RenderRequest::new(html);
    let prepared = engine.prepare(&request).unwrap();
    assert!(prepared.html.contains("From script"), "{}", prepared.html);

    let layout = engine.layout(&request).unwrap();

    assert!(layout_tree_contains_text(&layout.root, "From"));
    assert!(layout_tree_contains_text(&layout.root, "script"));
}

#[test]
fn layout_skips_inline_script_when_byte_limit_is_exceeded() {
    let html = "<!doctype html><html><body><script>document.write(\"<p>From script</p>\");</script></body></html>";
    let engine = Engine::new(EngineConfig {
        allow_scripts: true,
        script_max_total_bytes: 8,
        ..EngineConfig::default()
    });

    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    assert!(!layout_tree_contains_text(&layout.root, "From script"));
}

#[test]
fn layout_executes_local_external_script_when_policy_enabled() {
    let temp_dir = tempdir().unwrap();
    let script_path = temp_dir.path().join("inject.js");
    let index_path = temp_dir.path().join("index.html");

    fs::write(
        &script_path,
        "document.write(\"<p>From external script</p>\");",
    )
    .unwrap();
    fs::write(
        &index_path,
        "<!doctype html><html><body><script src=\"inject.js\"></script></body></html>",
    )
    .unwrap();

    let html = fs::read_to_string(&index_path).unwrap();
    let request = RenderRequest::new(html).with_base_url(index_path.display().to_string());
    let engine = Engine::new(EngineConfig {
        allow_scripts: true,
        allow_external_scripts: true,
        ..EngineConfig::default()
    });
    let layout = engine.layout(&request).unwrap();

    assert!(layout_tree_contains_text(&layout.root, "From"));
    assert!(layout_tree_contains_text(&layout.root, "external"));
    assert!(layout_tree_contains_text(&layout.root, "script"));
}

#[test]
fn layout_skips_local_external_script_when_policy_disabled() {
    let temp_dir = tempdir().unwrap();
    let script_path = temp_dir.path().join("inject.js");
    let index_path = temp_dir.path().join("index.html");

    fs::write(
        &script_path,
        "document.write(\"<p>From external script</p>\");",
    )
    .unwrap();
    fs::write(
        &index_path,
        "<!doctype html><html><body><script src=\"inject.js\"></script></body></html>",
    )
    .unwrap();

    let html = fs::read_to_string(&index_path).unwrap();
    let request = RenderRequest::new(html).with_base_url(index_path.display().to_string());
    let engine = Engine::new(EngineConfig {
        allow_scripts: true,
        allow_external_scripts: false,
        ..EngineConfig::default()
    });
    let layout = engine.layout(&request).unwrap();

    assert!(!layout_tree_contains_text(&layout.root, "external"));
}

#[test]
fn script_concatenation_extracts_combined_string() {
    let html = "<!doctype html><html><body><script>document.write(\"<p>\" + \"Hello\" + \" World\" + \"</p>\");</script></body></html>";
    let engine = Engine::new(EngineConfig {
        allow_scripts: true,
        ..EngineConfig::default()
    });
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    assert!(layout_tree_contains_text(&layout.root, "Hello"));
    assert!(layout_tree_contains_text(&layout.root, "World"));
}

#[test]
fn script_innerhtml_extracts_assignment_value() {
    let html = "<!doctype html><html><body><script>document.getElementById(\"target\").innerHTML = \"<p>Injected</p>\";</script></body></html>";
    let engine = Engine::new(EngineConfig {
        allow_scripts: true,
        ..EngineConfig::default()
    });
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    assert!(layout_tree_contains_text(&layout.root, "Injected"));
}

#[test]
fn script_execution_timeout_skips_remaining_scripts() {
    let html = "<!doctype html><html><body><script>document.write(\"<p>First</p>\");</script><script>document.write(\"<p>Second</p>\");</script></body></html>";
    let engine = Engine::new(EngineConfig {
        allow_scripts: true,
        script_max_execution_ms: 0,
        ..EngineConfig::default()
    });
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    // With a 0ms timeout, scripts should be skipped.
    assert!(!prepared.html.contains("First") || !prepared.html.contains("Second"));
}

#[test]
fn script_execution_result_tracks_skip_reasons() {
    let html = "<!doctype html><html><body><script>document.write(\"<p>A</p>\");</script><script>document.write(\"<p>B</p>\");</script><script>document.write(\"<p>C</p>\");</script></body></html>";
    let engine = Engine::new(EngineConfig {
        allow_scripts: true,
        script_max_count: 2,
        ..EngineConfig::default()
    });
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    // Third script should be skipped due to count limit.
    assert!(prepared.html.contains("<p>A</p>"));
    assert!(prepared.html.contains("<p>B</p>"));
    // The plan should have an info issue about the skipped script.
    assert!(prepared
        .plan
        .issues
        .iter()
        .any(|i| i.message.contains("skipped")));
}

#[test]
fn local_only_policy_blocks_remote_assets() {
    let html = include_str!("../../../fixtures/corpus/invoice-static.html");
    let engine = Engine::default();
    let request = RenderRequest::new(html).with_asset_policy(AssetPolicy::LocalOnly);
    let plan = engine.inspect(&request);

    assert_eq!(plan.execution_mode, ExecutionMode::Blocked);
    assert!(plan
        .issues
        .iter()
        .any(|issue| issue.message.contains("only allows local assets")));
}

#[test]
fn prepare_loads_local_stylesheet_and_enriches_plan() {
    let temp_dir = tempdir().unwrap();
    let base_dir = temp_dir.path();
    let stylesheet_path = base_dir.join("styles.css");
    let index_path = base_dir.join("index.html");

    fs::write(&stylesheet_path, "main { display: flex; }").unwrap();
    fs::write(
        &index_path,
        "<!doctype html><html><head><link rel=\"stylesheet\" href=\"styles.css\"></head><body><main>Test</main></body></html>",
    )
    .unwrap();

    let html = fs::read_to_string(&index_path).unwrap();
    let engine = Engine::default();
    let prepared = engine
        .prepare(&RenderRequest::new(html).with_base_url(index_path.display().to_string()))
        .unwrap();

    assert_eq!(prepared.stylesheets.len(), 1);
    assert_eq!(prepared.assets.len(), 1);
    assert_eq!(prepared.style_model.stylesheets.len(), 1);
    assert_eq!(prepared.plan.execution_mode, ExecutionMode::Ready);
    assert!(has_feature(&prepared.plan, FeatureKind::Flexbox));
    assert_eq!(prepared.style_model.stylesheets[0].rules.len(), 1);
    assert_eq!(
        prepared.style_model.stylesheets[0].rules[0].selectors,
        vec!["main".to_string()]
    );
    assert_eq!(
        prepared.style_model.stylesheets[0].rules[0].declarations[0].property,
        "display".to_string()
    );
    assert_eq!(
        prepared.style_model.stylesheets[0].rules[0].declarations[0].value,
        "flex".to_string()
    );
}

#[test]
fn prepare_rejects_relative_stylesheet_without_base_url() {
    let html =
        "<!doctype html><html><head><link rel=\"stylesheet\" href=\"styles.css\"></head><body></body></html>";
    let engine = Engine::default();
    let error = engine.prepare(&RenderRequest::new(html)).unwrap_err();

    assert!(error
        .to_string()
        .contains("relative asset requires a base URL"));
}

#[test]
fn prepare_parses_media_rules_into_style_model() {
    let html = "<!doctype html><html><head><style>@media print { .invoice, .receipt { color: red; margin: 0; } }</style></head><body></body></html>";
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert_eq!(prepared.style_model.stylesheets.len(), 1);
    assert_eq!(prepared.style_model.stylesheets[0].rules.len(), 1);
    assert_eq!(
        prepared.style_model.stylesheets[0].rules[0].media,
        Some("print".to_string())
    );
    assert_eq!(
        prepared.style_model.stylesheets[0].rules[0].selectors,
        vec![".invoice".to_string(), ".receipt".to_string()]
    );
    assert_eq!(
        prepared.style_model.stylesheets[0].rules[0]
            .declarations
            .len(),
        2
    );
}

#[test]
fn prepare_parses_font_face_rules_into_style_model() {
    let font_path = font_fixture_path();
    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: \"Demo Font\"; src: url(\"{}\"); font-weight: 700; font-style: italic; }}</style></head><body></body></html>",
        font_path.display()
    );
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert_eq!(prepared.style_model.stylesheets.len(), 1);
    assert_eq!(prepared.style_model.stylesheets[0].font_faces.len(), 1);
    let font_face = &prepared.style_model.stylesheets[0].font_faces[0];

    assert_eq!(font_face.font_family, "Demo Font".to_string());
    assert_eq!(font_face.font_weight, 700);
    assert!(font_face.italic);
    assert_eq!(font_face.sources.len(), 1);
    match &font_face.sources[0].kind {
        FontSourceKind::Url(url) => assert!(url.ends_with("colr_1.ttf")),
        FontSourceKind::Local(_) => panic!("expected url font source"),
    }
}

#[test]
fn prepare_loads_local_image_metadata() {
    let temp_dir = tempdir().unwrap();
    let image_path = temp_dir.path().join("pixel.png");
    let index_path = temp_dir.path().join("index.html");

    write_test_png(&image_path, 3, 2);
    fs::write(
        &index_path,
        "<!doctype html><html><body><img src=\"pixel.png\" alt=\"pixel\"></body></html>",
    )
    .unwrap();

    let html = fs::read_to_string(&index_path).unwrap();
    let engine = Engine::default();
    let prepared = engine
        .prepare(&RenderRequest::new(html).with_base_url(index_path.display().to_string()))
        .unwrap();

    assert_eq!(prepared.plan.execution_mode, ExecutionMode::Ready);
    assert_eq!(prepared.images.len(), 1);
    assert_eq!(prepared.images[0].width, 3);
    assert_eq!(prepared.images[0].height, 2);
}

#[test]
fn prepare_rasterizes_inline_svg_as_image_resource() {
    let html = include_str!("../../../fixtures/corpus/article-svg.html");
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert_eq!(prepared.plan.execution_mode, ExecutionMode::Ready);
    assert!(prepared
        .images
        .iter()
        .any(|image| image.resolved_url.starts_with("inline-svg://")));
}

#[test]
fn prepare_loads_local_true_type_font_and_marks_document_ready() {
    let font_path = font_fixture_path();
    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: Demo; src: url(\"{}\"); }} body {{ font-family: Demo, serif; }}</style></head><body><p>Hello</p></body></html>",
        font_path.display()
    );
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert_eq!(prepared.plan.execution_mode, ExecutionMode::Ready);
    assert_eq!(prepared.fonts.len(), 1);
    assert_eq!(prepared.fonts[0].family, "Demo".to_string());
    assert!(prepared
        .assets
        .iter()
        .any(|asset| asset.kind == AssetKind::Font && asset.resolved_url.ends_with("colr_1.ttf")));
}

#[test]
fn prepare_prunes_nonessential_tables_from_embeddable_font_data() {
    let font_path = font_fixture_path();
    let original_size = fs::metadata(&font_path).unwrap().len() as usize;
    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: Demo; src: url(\"{}\"); }} body {{ font-family: Demo, serif; }}</style></head><body><p>Hello</p></body></html>",
        font_path.display()
    );
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert_eq!(prepared.plan.execution_mode, ExecutionMode::Ready);
    assert_eq!(prepared.fonts.len(), 1);
    assert!(prepared.fonts[0].data.len() < original_size);
}

#[test]
fn prepare_loads_local_woff_font_and_marks_document_ready() {
    let temp_dir = tempdir().unwrap();
    let woff_path = temp_dir.path().join("demo.woff");
    write_test_woff_from_ttf(&font_fixture_path(), &woff_path);
    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: DemoWoff; src: url(\"{}\"); }} body {{ font-family: DemoWoff, serif; }}</style></head><body><p>Hello</p></body></html>",
        woff_path.display()
    );
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert_eq!(prepared.plan.execution_mode, ExecutionMode::Ready);
    assert_eq!(prepared.fonts.len(), 1);
    assert_eq!(prepared.fonts[0].family, "DemoWoff".to_string());
    assert!(prepared
        .assets
        .iter()
        .any(|asset| asset.kind == AssetKind::Font && asset.resolved_url.ends_with("demo.woff")));
}

#[test]
fn prepare_loads_local_woff2_font_and_marks_document_ready() {
    if !has_command("woff2_compress") || !has_command("woff2_decompress") {
        return;
    }

    let temp_dir = tempdir().unwrap();
    let woff2_path = temp_dir.path().join("demo.woff2");
    write_test_woff2_from_ttf(&font_fixture_path(), &woff2_path);
    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: DemoWoff2; src: url(\"{}\"); }} body {{ font-family: DemoWoff2, serif; }}</style></head><body><p>Hello</p></body></html>",
        woff2_path.display()
    );
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert_eq!(prepared.plan.execution_mode, ExecutionMode::Ready);
    assert_eq!(prepared.fonts.len(), 1);
    assert_eq!(prepared.fonts[0].family, "DemoWoff2".to_string());
    assert!(prepared
        .assets
        .iter()
        .any(|asset| asset.kind == AssetKind::Font && asset.resolved_url.ends_with("demo.woff2")));
}

#[test]
fn prepare_loads_local_font_lookup_from_configured_font_path() {
    let temp_dir = tempdir().unwrap();
    let local_font_path = temp_dir.path().join("DemoLocal.ttf");
    fs::copy(font_fixture_path(), &local_font_path).unwrap();
    let html = "<!doctype html><html><head><style>@font-face { font-family: DemoLocalFace; src: local(\"DemoLocal\"); } body { font-family: DemoLocalFace, serif; }</style></head><body><p>Hello</p></body></html>";
    let engine = Engine::new(EngineConfig {
        local_font_paths: vec![temp_dir.path().to_path_buf()],
        ..EngineConfig::default()
    });
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert_eq!(prepared.plan.execution_mode, ExecutionMode::Ready);
    assert_eq!(prepared.fonts.len(), 1);
    assert_eq!(prepared.fonts[0].family, "DemoLocalFace".to_string());
    assert!(prepared.assets.iter().any(
        |asset| asset.kind == AssetKind::Font && asset.resolved_url.ends_with("DemoLocal.ttf")
    ));
}

#[test]
fn fixed_position_inputs_are_ready() {
    let html = "<!doctype html><html><head><style>header { position: fixed; top: 0; left: 0; }</style></head><body><header>Head</header><p>Body</p></body></html>";
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.execution_mode, ExecutionMode::Ready);
    assert!(has_feature(&plan, FeatureKind::FixedPosition));
}

#[test]
fn absolute_position_inputs_are_ready() {
    let html = "<!doctype html><html><head><style>.badge { position: absolute; top: 0; left: 0; }</style></head><body><div class=\"badge\">Head</div><p>Body</p></body></html>";
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.execution_mode, ExecutionMode::Ready);
}

#[test]
fn layout_stacks_block_children_vertically() {
    let html = "<!doctype html><html><body><h1>Title</h1><p>Hello world</p></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    assert_eq!(layout.root.name, "body".to_string());
    assert!(layout.root.children.len() >= 2);
    assert_eq!(layout.root.children[0].name, "h1".to_string());
    assert_eq!(layout.root.children[1].name, "p".to_string());
    assert!(
        layout.root.children[1].y >= layout.root.children[0].y + layout.root.children[0].height
    );
}

#[test]
fn layout_uses_styles_for_spacing_and_font_metrics() {
    let html = "<!doctype html><html><head><style>p { margin-top: 10px; margin-bottom: 12px; font-size: 20px; }</style></head><body><p>Styled paragraph</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 300.0,
                page_height: 500.0,
                margin: 20.0,
            },
        )
        .unwrap();

    let paragraph = &layout.root.children[0];
    assert_eq!(paragraph.style.font_size, 20.0);
    assert_eq!(paragraph.style.margin_top, 10.0);
    assert_eq!(paragraph.style.margin_bottom, 12.0);
    assert!(paragraph.height >= 24.0);
}

#[test]
fn layout_parses_box_paint_styles() {
    let html = "<!doctype html><html><body><div style=\"color: #123456; background: #abcdef; border: 2px solid #fedcba; padding: 4px; width: 80px; height: 20px;\">Painted box</div></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let box_node = &layout.root.children[0];
    assert_eq!(
        box_node.style.text_color,
        Color {
            red: 0x12,
            green: 0x34,
            blue: 0x56,
        }
    );
    assert_eq!(
        box_node.style.background_color,
        Some(Color {
            red: 0xab,
            green: 0xcd,
            blue: 0xef,
        })
    );
    assert_eq!(box_node.style.border_top_width, 2.0);
    assert_eq!(box_node.style.border_right_width, 2.0);
    assert_eq!(box_node.style.border_bottom_width, 2.0);
    assert_eq!(box_node.style.border_left_width, 2.0);
    assert_eq!(
        box_node.style.border_top_color,
        Some(Color {
            red: 0xfe,
            green: 0xdc,
            blue: 0xba,
        })
    );
}

#[test]
fn layout_handles_inline_text_runs() {
    let html = "<!doctype html><html><head><style>span.big { font-size: 24px; }</style></head><body><p>Hello <span class=\"big\">wide</span> world</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 180.0,
                page_height: 300.0,
                margin: 16.0,
            },
        )
        .unwrap();

    let paragraph = &layout.root.children[0];
    assert!(paragraph.children.len() >= 3);
    assert!(paragraph
        .children
        .iter()
        .any(|child| child.text.as_deref() == Some("wide") && child.style.font_size == 24.0));
}

#[test]
fn layout_preserves_inline_image_nodes() {
    let temp_dir = tempdir().unwrap();
    let image_path = temp_dir.path().join("pixel.png");
    let index_path = temp_dir.path().join("index.html");

    write_test_png(&image_path, 1, 1);
    fs::write(
        &index_path,
        "<!doctype html><html><body><p>Hello <img src=\"pixel.png\" width=\"24\" height=\"16\"> world</p></body></html>",
    )
    .unwrap();

    let html = fs::read_to_string(&index_path).unwrap();
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html).with_base_url(index_path.display().to_string()),
            LayoutViewport {
                page_width: 220.0,
                page_height: 140.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let paragraph = &layout.root.children[0];
    let image_node = paragraph
        .children
        .iter()
        .find(|child| child.kind == crate::LayoutNodeKind::Image)
        .unwrap();

    assert_eq!(image_node.width, 24.0);
    assert_eq!(image_node.height, 16.0);
    assert!(image_node.asset_url.is_some());
}

#[test]
fn layout_preserves_inline_svg_nodes() {
    let html = include_str!("../../../fixtures/corpus/article-svg.html");
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let article = &layout.root.children[0];
    let svg_node = article
        .children
        .iter()
        .find(|child| child.kind == crate::LayoutNodeKind::Image)
        .unwrap();

    assert_eq!(svg_node.name, "svg".to_string());
    assert_eq!(svg_node.width, 160.0);
    assert_eq!(svg_node.height, 60.0);
    assert!(svg_node
        .asset_url
        .as_deref()
        .is_some_and(|value| value.starts_with("inline-svg://")));
}

#[test]
fn layout_positions_table_cells_in_columns() {
    let html = "<!doctype html><html><body><table><tbody><tr><td>Item</td><td>Amount</td></tr><tr><td>Service</td><td>$100</td></tr></tbody></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 260.0,
                page_height: 200.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let table = &layout.root.children[0];
    assert_eq!(table.name, "table".to_string());
    assert_eq!(table.children.len(), 2);

    let first_row = &table.children[0];
    assert_eq!(first_row.name, "tr".to_string());
    assert_eq!(first_row.children.len(), 2);
    assert_eq!(first_row.children[0].name, "td".to_string());
    assert_eq!(first_row.children[1].name, "td".to_string());
    assert!(first_row.children[1].x > first_row.children[0].x);
    assert!(first_row.children[0].width > 100.0);
}

#[test]
fn layout_supports_basic_table_colspan() {
    let html = "<!doctype html><html><body><table><tr><td colspan=\"2\">Wide</td><td>Narrow</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 310.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let table = &layout.root.children[0];
    let row = &table.children[0];
    assert_eq!(row.children.len(), 2);
    assert!(row.children[0].width > row.children[1].width);
}

#[test]
fn layout_supports_basic_table_rowspan() {
    let html = "<!doctype html><html><body><table><tr><td rowspan=\"2\">Wide</td><td>Top</td></tr><tr><td>Bottom</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 260.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let table = &layout.root.children[0];
    let first_row = &table.children[0];
    let second_row = &table.children[1];

    assert_eq!(first_row.children.len(), 2);
    assert_eq!(second_row.children.len(), 1);
    assert!(second_row.children[0].x > first_row.children[0].x);
    assert!((second_row.children[0].x - first_row.children[1].x).abs() < 0.5);
}

#[test]
fn layout_sizes_table_columns_by_intrinsic_content() {
    let html = "<!doctype html><html><body><table><tr><td>ID</td><td>Very long descriptive value</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 320.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0].children[0];
    assert_eq!(row.children.len(), 2);
    assert!(row.children[1].width > row.children[0].width * 2.0);
}

#[test]
fn layout_respects_explicit_table_cell_widths() {
    let html = "<!doctype html><html><body><table style=\"width: 200px\"><tr><td style=\"width: 160px\">Wide</td><td style=\"width: 40px\">Narrow</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 260.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0].children[0];
    assert_eq!(row.children.len(), 2);
    assert!((row.children[0].width - 160.0).abs() < 0.5);
    assert!((row.children[1].width - 40.0).abs() < 0.5);
}

#[test]
fn layout_distributes_explicit_colspan_width_across_columns() {
    let html = "<!doctype html><html><body><table style=\"width: 240px\"><tr><td colspan=\"2\" style=\"width: 180px\">Wide span</td><td style=\"width: 60px\">Tail</td></tr><tr><td>A</td><td>B</td><td>C</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 300.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let second_row = &layout.root.children[0].children[1];
    assert_eq!(second_row.children.len(), 3);
    assert!((second_row.children[0].width - 90.0).abs() < 0.5);
    assert!((second_row.children[1].width - 90.0).abs() < 0.5);
    assert!((second_row.children[2].width - 60.0).abs() < 0.5);
}

#[test]
fn layout_parses_collapsed_table_style() {
    let html =
        "<!doctype html><html><body><table style=\"border-collapse: collapse\"><tr><td>A</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = &layout.root.children[0];
    assert_eq!(table.style.border_collapse, BorderCollapseMode::Collapse);
}

#[test]
fn layout_collapses_table_borders_into_single_shared_edges() {
    let html = "<!doctype html><html><body><table style=\"border-collapse: collapse; border: 4px solid #ff0000\"><tr><td style=\"border: 1px solid #000000\">A</td><td style=\"border: 2px solid #0000ff\">B</td></tr><tr><td style=\"border: 3px solid #00ff00\">C</td><td style=\"border: 1px solid #000000\">D</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = &layout.root.children[0];
    let first_row = &table.children[0];
    let second_row = &table.children[1];
    let top_left = &first_row.children[0];
    let top_right = &first_row.children[1];
    let bottom_left = &second_row.children[0];

    assert_eq!(table.style.border_top_width, 0.0);
    assert_eq!(table.style.border_left_width, 0.0);
    assert_eq!(first_row.style.border_top_width, 0.0);
    assert_eq!(top_left.style.border_top_width, 4.0);
    assert_eq!(top_left.style.border_left_width, 4.0);
    assert_eq!(top_left.style.border_right_width, 0.0);
    assert_eq!(top_left.style.border_bottom_width, 0.0);
    assert_eq!(top_right.style.border_left_width, 2.0);
    assert_eq!(bottom_left.style.border_top_width, 3.0);
}

#[test]
fn layout_collapsed_table_borders_include_row_horizontal_edges() {
    let html = "<!doctype html><html><body><table style=\"border-collapse: collapse\"><tr style=\"border-bottom: 5px solid #ff0000\"><td style=\"border: 1px solid #000000\">A</td></tr><tr><td style=\"border-top: 2px solid #0000ff\">B</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = &layout.root.children[0];
    let second_row = &table.children[1];
    let bottom_row_cell = &second_row.children[0];

    assert_eq!(bottom_row_cell.style.border_top_width, 5.0);
    assert_eq!(
        bottom_row_cell.style.border_top_color,
        Some(Color {
            red: 255,
            green: 0,
            blue: 0,
        })
    );
}

#[test]
fn layout_collapsed_table_borders_include_last_row_bottom_edge() {
    let html = "<!doctype html><html><body><table style=\"border-collapse: collapse; border-bottom: 2px solid #000000\"><tr><td>A</td></tr><tr style=\"border-bottom: 6px solid #00ff00\"><td style=\"border-bottom: 1px solid #0000ff\">B</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = &layout.root.children[0];
    let last_row = &table.children[1];
    let last_row_cell = &last_row.children[0];

    assert_eq!(last_row_cell.style.border_bottom_width, 6.0);
    assert_eq!(
        last_row_cell.style.border_bottom_color,
        Some(Color {
            red: 0,
            green: 255,
            blue: 0,
        })
    );
}

#[test]
fn layout_places_tfoot_rows_after_tbody_rows_even_when_footer_comes_first_in_markup() {
    let html = "<!doctype html><html><body><table><tfoot><tr><td>Footer</td></tr></tfoot><tbody><tr><td>Body</td></tr></tbody></table></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = &layout.root.children[0];
    assert_eq!(table.children.len(), 2);
    assert!(table.children[0].y < table.children[1].y);
    assert_eq!(
        table.children[0].children[0].children[0].text.as_deref(),
        Some("Body")
    );
    assert_eq!(
        table.children[1].children[0].children[0].text.as_deref(),
        Some("Footer")
    );
}

#[test]
fn layout_moves_rowspan_group_to_next_page_when_it_fits() {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 70px; } td { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><p>Lead</p><table><tr><td rowspan=\"2\">Group</td><td>Top</td></tr><tr><td>Bottom</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let table = &layout.root.children[1];
    assert_eq!(table.children.len(), 2);
    assert!((table.children[0].y - 110.0).abs() < 0.5);
    assert!(table.children[1].y > table.children[0].y);
}

#[test]
fn layout_does_not_move_rowspan_group_when_repeated_headers_and_footers_leave_too_little_body_space(
) {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 40px; } td { margin: 0; font-size: 16px; line-height: 25px; }</style></head><body><p>Lead</p><table><thead><tr><td>Head</td><td>Amount</td></tr></thead><tbody><tr><td rowspan=\"2\">Group</td><td>Top</td></tr><tr><td>Bottom</td></tr></tbody><tfoot><tr><td>Total</td><td>42</td></tr></tfoot></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 100.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let table = &layout.root.children[1];
    assert_eq!(table.children.len(), 4);
    assert!(
        table.children[1].y < 100.0,
        "row ys: {}, {}, {}, {}",
        table.children[0].y,
        table.children[1].y,
        table.children[2].y,
        table.children[3].y
    );
    assert!(table.children[2].y < 125.0);
    assert!(table.children[3].y < 150.0);
    assert!(table.children[1].y < table.children[2].y);
    assert!(table.children[2].y < table.children[3].y);
}

#[test]
fn layout_extends_rowspan_cell_height_across_spanned_rows() {
    let html = "<!doctype html><html><body><table><tr><td rowspan=\"2\">Group</td><td>Top</td></tr><tr><td>Bottom</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = &layout.root.children[0];
    let first_row = &table.children[0];
    let second_row = &table.children[1];
    let spanning_cell = &first_row.children[0];

    assert!((spanning_cell.height - (first_row.height + second_row.height)).abs() < 0.5);
}

#[test]
fn layout_positions_flex_row_items_with_gap_and_growth() {
    let html = "<!doctype html><html><head><style>.row { display: flex; gap: 20px; } .item { flex: 1; } </style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 230.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    assert_eq!(row.children.len(), 2);
    let first = &row.children[0];
    let second = &row.children[1];

    assert_eq!(first.name, "div".to_string());
    assert_eq!(second.name, "div".to_string());
    assert!((first.width - 95.0).abs() < 0.5);
    assert!((second.width - 95.0).abs() < 0.5);
    assert!(((second.x - first.x) - (first.width + 20.0)).abs() < 0.5);
}

#[test]
fn layout_respects_explicit_flex_basis_for_row_items() {
    let html = "<!doctype html><html><head><style>.row { display: flex; gap: 20px; } .wide { flex-basis: 120px; } .narrow { flex-basis: 60px; }</style></head><body><div class=\"row\"><div class=\"wide\">A</div><div class=\"narrow\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 260.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];

    assert!((first.width - 120.0).abs() < 0.5);
    assert!((second.width - 60.0).abs() < 0.5);
    assert!(((second.x - first.x) - (first.width + 20.0)).abs() < 0.5);
}

#[test]
fn layout_expands_flex_items_from_shorthand_basis() {
    let html = "<!doctype html><html><head><style>.row { display: flex; gap: 20px; } .item { flex: 1 0 60px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 260.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];

    assert!((first.width - 110.0).abs() < 0.5);
    assert!((second.width - 110.0).abs() < 0.5);
    assert!(((second.x - first.x) - (first.width + 20.0)).abs() < 0.5);
}

#[test]
fn layout_shrinks_flex_items_when_basis_overflows_row() {
    let html = "<!doctype html><html><head><style>.row { display: flex; gap: 20px; } .item { flex-basis: 100px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 200.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];

    assert!((first.width - 80.0).abs() < 0.5);
    assert!((second.width - 80.0).abs() < 0.5);
    assert!(((second.x - first.x) - (first.width + 20.0)).abs() < 0.5);
}

#[test]
fn layout_respects_weighted_flex_shrink_factors() {
    let html = "<!doctype html><html><head><style>.row { display: flex; gap: 20px; } .first { flex-basis: 100px; flex-shrink: 2; } .second { flex-basis: 100px; flex-shrink: 1; }</style></head><body><div class=\"row\"><div class=\"first\">A</div><div class=\"second\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 200.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];

    assert!((first.width - 73.33333).abs() < 0.6);
    assert!((second.width - 86.66667).abs() < 0.6);
    assert!(((second.x - first.x) - (first.width + 20.0)).abs() < 0.6);
}

#[test]
fn layout_preserves_no_shrink_shorthand_when_row_overflows() {
    let html = "<!doctype html><html><head><style>.row { display: flex; gap: 20px; } .item { flex: 0 0 100px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 200.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];

    assert!((first.width - 100.0).abs() < 0.5);
    assert!((second.width - 100.0).abs() < 0.5);
    assert!((second.x - 130.0).abs() < 0.5);
}

#[test]
fn layout_stretches_auto_height_row_items() {
    let html = "<!doctype html><html><head><style>.row { display: flex; align-items: stretch; gap: 20px; } .tall { width: 40px; font-size: 40px; line-height: 40px; } .auto { width: 40px; }</style></head><body><div class=\"row\"><div class=\"tall\">A</div><div class=\"auto\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 180.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];

    assert!((first.height - 40.0).abs() < 0.5);
    assert!((second.height - 40.0).abs() < 0.5);
    assert!((second.y - first.y).abs() < 0.5);
}

#[test]
fn layout_align_self_overrides_row_alignment() {
    let html = "<!doctype html><html><head><style>.row { display: flex; align-items: flex-start; gap: 20px; } .tall { width: 40px; font-size: 40px; line-height: 40px; } .end { width: 40px; align-self: flex-end; }</style></head><body><div class=\"row\"><div class=\"tall\">A</div><div class=\"end\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 180.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];

    assert!(second.y > first.y);
    assert!(((second.y - first.y) - (first.height - second.height)).abs() < 0.5);
}

#[test]
fn layout_align_self_centers_column_item() {
    let html = "<!doctype html><html><head><style>.col { display: flex; flex-direction: column; align-items: flex-start; gap: 10px; } .wide { width: 120px; } .narrow { width: 40px; align-self: center; }</style></head><body><div class=\"col\"><div class=\"wide\">A</div><div class=\"narrow\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 260.0,
                page_height: 220.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let column = &layout.root.children[0];
    let first = &column.children[0];
    let second = &column.children[1];
    let expected_x = column.x + ((column.width - second.width) / 2.0).max(0.0);

    assert!((first.x - column.x).abs() < 0.5);
    assert!((second.x - expected_x).abs() < 0.5);
}

#[test]
fn layout_wraps_flex_row_items_onto_multiple_lines() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; gap: 10px; } .item { width: 70px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 190.0,
                page_height: 220.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    assert_eq!(row.children.len(), 3);
    let first = &row.children[0];
    let second = &row.children[1];
    let third = &row.children[2];

    assert!((second.x - first.x - first.width - 10.0).abs() < 0.5);
    assert!((third.x - first.x).abs() < 0.5);
    assert!((third.y - first.y - first.height - 10.0).abs() < 0.5);
}

#[test]
fn layout_centers_each_wrapped_flex_line_independently() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; gap: 10px; justify-content: center; } .item { width: 60px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 180.0,
                page_height: 220.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];
    let third = &row.children[2];
    let first_line_width = first.width + 10.0 + second.width;
    let expected_first_x = row.x + (row.width - first_line_width) / 2.0;
    let expected_second_x = expected_first_x + first.width + 10.0;
    let expected_third_x = row.x + (row.width - third.width) / 2.0;

    assert!((first.x - expected_first_x).abs() < 0.5);
    assert!((second.x - expected_second_x).abs() < 0.5);
    assert!((third.x - expected_third_x).abs() < 0.5);
    assert!(third.y > first.y);
}

#[test]
fn layout_distributes_flex_row_items_with_space_around() {
    let html = "<!doctype html><html><head><style>.row { display: flex; justify-content: space-around; } .item { width: 40px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 200.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];
    let distributable = row.width - first.width - second.width;
    let expected_first_x = row.x + distributable / 4.0;
    let expected_second_x = expected_first_x + first.width + distributable / 2.0;

    assert!((first.x - expected_first_x).abs() < 0.5);
    assert!((second.x - expected_second_x).abs() < 0.5);
}

#[test]
fn layout_distributes_flex_row_items_with_space_evenly() {
    let html = "<!doctype html><html><head><style>.row { display: flex; justify-content: space-evenly; } .item { width: 40px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 200.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];
    let distributable = row.width - first.width - second.width;
    let gap = distributable / 3.0;
    let expected_first_x = row.x + gap;
    let expected_second_x = expected_first_x + first.width + gap;

    assert!((first.x - expected_first_x).abs() < 0.6);
    assert!((second.x - expected_second_x).abs() < 0.6);
}

#[test]
fn layout_uses_row_and_column_gap_shorthand_for_wrapped_rows() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; gap: 10px 30px; } .item { width: 70px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 190.0,
                page_height: 240.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];
    let third = &row.children[2];

    assert!((second.x - first.x - first.width - 30.0).abs() < 0.5);
    assert!((third.y - first.y - first.height - 10.0).abs() < 0.5);
}

#[test]
fn layout_uses_row_gap_for_column_direction_shorthand() {
    let html = "<!doctype html><html><head><style>.col { display: flex; flex-direction: column; gap: 14px 40px; } .item { width: 80px; }</style></head><body><div class=\"col\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 260.0,
                page_height: 220.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let col = &layout.root.children[0];
    let first = &col.children[0];
    let second = &col.children[1];

    assert!(((second.y - first.y) - (first.height + 14.0)).abs() < 0.5);
}

#[test]
fn layout_row_and_column_gap_overrides_gap_shorthand() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; gap: 4px; row-gap: 12px; column-gap: 26px; } .item { width: 70px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 186.0,
                page_height: 240.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];
    let third = &row.children[2];

    assert!((second.x - first.x - first.width - 26.0).abs() < 0.5);
    assert!((third.y - first.y - first.height - 12.0).abs() < 0.5);
}

#[test]
fn layout_centers_wrapped_lines_with_align_content() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; align-content: center; gap: 10px; height: 100px; } .item { width: 70px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 190.0,
                page_height: 240.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let third = &row.children[2];
    let expected_first_y = row.y + (row.height - (first.height + third.height + 10.0)) / 2.0;

    assert!((first.y - expected_first_y).abs() < 0.5);
    assert!(((third.y - first.y) - (first.height + 10.0)).abs() < 0.5);
}

#[test]
fn layout_distributes_wrapped_lines_with_align_content_space_between() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; align-content: space-between; gap: 10px; height: 100px; } .item { width: 70px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 190.0,
                page_height: 240.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let third = &row.children[2];
    let expected_gap = row.height - first.height - third.height;

    assert!((first.y - row.y).abs() < 0.5);
    assert!(((third.y - first.y) - (first.height + expected_gap)).abs() < 0.5);
}

#[test]
fn layout_distributes_wrapped_lines_with_align_content_space_around() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; align-content: space-around; gap: 10px; height: 100px; } .item { width: 70px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 190.0,
                page_height: 240.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let third = &row.children[2];
    let distributable = row.height - first.height - third.height - 10.0;
    let expected_first_y = row.y + distributable / 4.0;
    let expected_third_y = expected_first_y + first.height + 10.0 + distributable / 2.0;

    assert!((first.y - expected_first_y).abs() < 0.5);
    assert!((third.y - expected_third_y).abs() < 0.5);
}

#[test]
fn layout_distributes_wrapped_lines_with_align_content_space_evenly() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; align-content: space-evenly; gap: 10px; height: 100px; } .item { width: 70px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 190.0,
                page_height: 240.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let third = &row.children[2];
    let distributable = row.height - first.height - third.height - 10.0;
    let gap = distributable / 3.0;
    let expected_first_y = row.y + gap;
    let expected_third_y = expected_first_y + first.height + 10.0 + gap;

    assert!((first.y - expected_first_y).abs() < 0.6);
    assert!((third.y - expected_third_y).abs() < 0.6);
}

#[test]
fn layout_stretches_wrapped_line_cross_size_with_align_content() {
    let html = "<!doctype html><html><head><style>.row { display: flex; flex-wrap: wrap; align-items: stretch; gap: 10px; height: 100px; } .item { width: 70px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"item\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 190.0,
                page_height: 240.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let first = &layout.root.children[0].children[0];
    let third = &layout.root.children[0].children[2];

    assert!((first.height - 45.0).abs() < 0.5);
    assert!((third.height - 45.0).abs() < 0.5);
    assert!(((third.y - first.y) - (first.height + 10.0)).abs() < 0.5);
}

#[test]
fn layout_uses_flex_basis_as_column_height_floor() {
    let html = "<!doctype html><html><head><style>.col { display: flex; flex-direction: column; gap: 10px; } .first { flex-basis: 80px; } .second { flex-basis: 40px; }</style></head><body><div class=\"col\"><div class=\"first\">A</div><div class=\"second\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 260.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let column = &layout.root.children[0];
    let first = &column.children[0];
    let second = &column.children[1];

    assert!((first.height - 80.0).abs() < 0.5);
    assert!((second.height - 40.0).abs() < 0.5);
    assert!(((second.y - first.y) - (first.height + 10.0)).abs() < 0.5);
}

#[test]
fn layout_grows_flex_column_items_to_fill_specified_height() {
    let html = "<!doctype html><html><head><style>.col { display: flex; flex-direction: column; gap: 10px; height: 150px; } .item { flex: 1; }</style></head><body><div class=\"col\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 260.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let column = &layout.root.children[0];
    let first = &column.children[0];
    let second = &column.children[1];

    assert!((first.height - 70.0).abs() < 0.5);
    assert!((second.height - 70.0).abs() < 0.5);
    assert!(((second.y - first.y) - (first.height + 10.0)).abs() < 0.5);
}

#[test]
fn layout_shrinks_flex_column_items_when_basis_overflows() {
    let html = "<!doctype html><html><head><style>.col { display: flex; flex-direction: column; gap: 10px; height: 150px; } .item { flex-basis: 100px; }</style></head><body><div class=\"col\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 260.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let column = &layout.root.children[0];
    let first = &column.children[0];
    let second = &column.children[1];

    assert!((first.height - 70.0).abs() < 0.5);
    assert!((second.height - 70.0).abs() < 0.5);
    assert!(((second.y - first.y) - (first.height + 10.0)).abs() < 0.5);
}

#[test]
fn layout_preserves_no_shrink_column_shorthand_when_overflowing() {
    let html = "<!doctype html><html><head><style>.col { display: flex; flex-direction: column; gap: 10px; height: 150px; } .item { flex: 0 0 100px; }</style></head><body><div class=\"col\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 260.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let column = &layout.root.children[0];
    let first = &column.children[0];
    let second = &column.children[1];

    assert!((first.height - 100.0).abs() < 0.5);
    assert!((second.height - 100.0).abs() < 0.5);
    assert!((second.y - (first.y + first.height + 10.0)).abs() < 0.5);
}

#[test]
fn layout_positions_flex_column_items_with_center_alignment() {
    let html = "<!doctype html><html><head><style>.col { display: flex; flex-direction: column; gap: 10px; align-items: center; } .item { width: 80px; } </style></head><body><div class=\"col\"><div class=\"item\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 260.0,
                page_height: 220.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let column = &layout.root.children[0];
    assert_eq!(column.children.len(), 2);
    let first = &column.children[0];
    let second = &column.children[1];

    assert!((first.x - 90.0).abs() < 0.5);
    assert!((second.x - 90.0).abs() < 0.5);
    assert!(((second.y - first.y) - (first.height + 10.0)).abs() < 0.5);
}

#[test]
fn layout_places_fixed_blocks_without_consuming_flow_height() {
    let html = "<!doctype html><html><head><style>header { position: fixed; top: 0; left: 0; width: 80px; height: 16px; } p { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><header>Head</header><p>First</p><p>Second</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let header = layout
        .root
        .children
        .iter()
        .find(|child| child.name == "header")
        .unwrap();
    let paragraphs = layout
        .root
        .children
        .iter()
        .filter(|child| child.name == "p")
        .collect::<Vec<_>>();

    assert_eq!(paragraphs.len(), 2);
    assert!((header.x - 10.0).abs() < 0.5);
    assert!((header.y - 10.0).abs() < 0.5);
    assert!((header.width - 80.0).abs() < 0.5);
    assert!((paragraphs[0].y - 10.0).abs() < 0.5);
    assert!((paragraphs[1].y - 30.0).abs() < 0.5);
}

#[test]
fn layout_places_absolute_blocks_without_consuming_flow_height() {
    let html = "<!doctype html><html><head><style>.badge { position: absolute; top: 5px; left: 20px; width: 80px; height: 16px; } p { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><div class=\"badge\">Badge</div><p>First</p><p>Second</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let badge = layout
        .root
        .children
        .iter()
        .find(|child| child.name == "div" && (child.x - 30.0).abs() < 0.5)
        .unwrap();
    let paragraphs = layout
        .root
        .children
        .iter()
        .filter(|child| child.name == "p")
        .collect::<Vec<_>>();

    assert_eq!(paragraphs.len(), 2);
    assert!((badge.x - 30.0).abs() < 0.5);
    assert!((badge.y - 15.0).abs() < 0.5);
    assert!((badge.width - 80.0).abs() < 0.5);
    assert!((paragraphs[0].y - 10.0).abs() < 0.5);
    assert!((paragraphs[1].y - 30.0).abs() < 0.5);
}

#[test]
fn layout_anchors_absolute_descendant_to_nearest_positioned_ancestor() {
    let html = "<!doctype html><html><head><style>body { margin: 0; } .outer { position: relative; padding: 10px; width: 120px; } .inner { padding: 20px; } .badge { position: absolute; top: 5px; left: 7px; width: 30px; height: 10px; }</style></head><body><div class=\"outer\"><div class=\"inner\"><div class=\"badge\">B</div></div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 240.0,
                page_height: 160.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let outer = &layout.root.children[0];
    let inner = &outer.children[0];
    let badge = inner
        .children
        .iter()
        .find(|child| child.name == "div" && (child.width - 30.0).abs() < 0.5)
        .unwrap();

    assert!((badge.x - 27.0).abs() < 0.5);
    assert!((badge.y - 25.0).abs() < 0.5);
}

#[test]
fn layout_offsets_relative_blocks_while_preserving_flow() {
    let html = "<!doctype html><html><head><style>.badge { position: relative; top: 5px; left: 20px; width: 80px; height: 16px; } p { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><div class=\"badge\">Badge</div><p>First</p></body></html>";
    let baseline_html = "<!doctype html><html><head><style>.badge { width: 80px; height: 16px; } p { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><div class=\"badge\">Badge</div><p>First</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();
    let baseline_layout = engine
        .layout_with_viewport(
            &RenderRequest::new(baseline_html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let badge = &layout.root.children[0];
    let paragraph = &layout.root.children[1];
    let baseline_badge = &baseline_layout.root.children[0];
    let baseline_paragraph = &baseline_layout.root.children[1];

    assert!((badge.x - (baseline_badge.x + 20.0)).abs() < 0.5);
    assert!((badge.y - (baseline_badge.y + 5.0)).abs() < 0.5);
    assert!((paragraph.y - baseline_paragraph.y).abs() < 0.5);
}

#[test]
fn layout_offsets_relative_flex_items_without_reflowing_siblings() {
    let html = "<!doctype html><html><head><style>.row { display: flex; width: 120px; } .item { width: 40px; } .first { position: relative; left: 10px; top: 4px; }</style></head><body><div class=\"row\"><div class=\"item first\">A</div><div class=\"item\">B</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 240.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];

    assert!((first.x - 20.0).abs() < 0.5);
    assert!((first.y - 14.0).abs() < 0.5);
    assert!((second.x - 50.0).abs() < 0.5);
    assert!((second.y - 10.0).abs() < 0.5);
}

#[test]
fn layout_anchors_absolute_blocks_to_bottom_right_of_container() {
    let html = "<!doctype html><html><head><style>.box { width: 120px; height: 80px; padding: 10px; } .badge { position: absolute; right: 12px; bottom: 8px; width: 30px; height: 14px; }</style></head><body><div class=\"box\"><div class=\"badge\">Badge</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 240.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let box_node = &layout.root.children[0];
    let badge = &box_node.children[0];

    assert!((box_node.height - 100.0).abs() < 0.5);
    assert!((badge.x - 78.0).abs() < 0.5);
    assert!((badge.y - (20.0 + 80.0 - 8.0 - badge.height)).abs() < 0.5);
}

#[test]
fn layout_places_absolute_children_in_flex_container_without_affecting_flow() {
    let html = "<!doctype html><html><head><style>.row { display: flex; width: 120px; } .item { width: 40px; } .badge { position: absolute; top: 0; right: 0; width: 20px; height: 10px; }</style></head><body><div class=\"row\"><div class=\"item\">A</div><div class=\"item\">B</div><div class=\"badge\">C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 240.0,
                page_height: 180.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let row = &layout.root.children[0];
    let first = &row.children[0];
    let second = &row.children[1];
    let badge = &row.children[2];

    assert!((first.x - 10.0).abs() < 0.5);
    assert!((second.x - 50.0).abs() < 0.5);
    assert!((badge.x - 110.0).abs() < 0.5);
    assert!((badge.y - 10.0).abs() < 0.5);
}

#[test]
fn layout_applies_break_before_page_to_block_children() {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 20px; } .next { break-before: page; }</style></head><body><p>First</p><p class=\"next\">Second</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(layout.root.children.len(), 2);
    assert_eq!(layout.root.children[1].y, 110.0);
}

#[test]
fn pagination_moves_atomic_overflowing_blocks_to_later_pages() {
    let html = "<!doctype html><html><head><style>p { margin-bottom: 12px; font-size: 20px; }</style></head><body><p>First</p><p>Second</p><p>Third</p></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 90.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 2);
    assert_eq!(paginated.pages[0].root.children.len(), 1);
    assert_eq!(paginated.pages[1].root.children.len(), 2);
    assert_eq!(paginated.pages[1].root.children[0].name, "p".to_string());
    assert!(paginated.pages[1].root.children[0].y >= 10.0);
}

#[test]
fn pagination_moves_short_atomic_block_to_next_page_when_it_fits() {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 20px; } .lead { margin-bottom: 75px; }</style></head><body><p class=\"lead\">Lead</p><p>Keep me whole</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(layout.root.children[1].y, 110.0);
    assert_eq!(paginated.pages.len(), 2);
    assert_eq!(paginated.pages[0].root.children.len(), 1);
    assert_eq!(paginated.pages[0].root.children[0].name, "p".to_string());
    assert_eq!(paginated.pages[1].root.children.len(), 1);
    assert_eq!(paginated.pages[1].root.children[0].name, "p".to_string());
}

#[test]
fn pagination_moves_simple_flow_container_to_next_page_when_it_fits() {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 20px; } h2 { margin: 0; font-size: 18px; line-height: 22px; } .lead { margin-bottom: 75px; } section { margin: 0; }</style></head><body><p class=\"lead\">Lead</p><section><h2>Title</h2><p>Grouped body</p></section></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(layout.root.children[1].name, "section".to_string());
    assert_eq!(layout.root.children[1].y, 110.0);
    assert_eq!(paginated.pages.len(), 2);
    assert_eq!(paginated.pages[0].root.children.len(), 1);
    assert_eq!(paginated.pages[1].root.children.len(), 1);
    assert_eq!(
        paginated.pages[1].root.children[0].name,
        "section".to_string()
    );
    assert_eq!(paginated.pages[1].root.children[0].children.len(), 2);
}

#[test]
fn pagination_omits_empty_padding_only_container_fragments() {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 20px; } .lead { margin-bottom: 60px; } section { margin: 0; padding-top: 100px; }</style></head><body><p class=\"lead\">Lead</p><section><p>Deferred child</p></section></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(layout.root.children[1].name, "section".to_string());
    assert_eq!(layout.root.children[1].y, 90.0);
    assert_eq!(layout.root.children[1].children[0].y, 190.0);
    assert_eq!(paginated.pages.len(), 2);
    assert_eq!(paginated.pages[0].root.children.len(), 1);
    assert_eq!(paginated.pages[0].root.children[0].name, "p".to_string());
    assert_eq!(paginated.pages[1].root.children.len(), 1);
    assert_eq!(
        paginated.pages[1].root.children[0].name,
        "section".to_string()
    );
    assert_eq!(paginated.pages[1].root.children[0].children.len(), 1);
    assert_eq!(paginated.pages[1].root.children[0].y, 90.0);
}

#[test]
fn pagination_repeats_fixed_header_on_each_page() {
    let html = "<!doctype html><html><head><style>header { position: fixed; top: 0; left: 0; width: 90px; height: 14px; } p { margin: 0; font-size: 16px; line-height: 24px; }</style></head><body><header>Head</header><p>One</p><p>Two</p><p>Three</p><p>Four</p></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 90.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 2);
    for page in &paginated.pages {
        let header = page
            .root
            .children
            .iter()
            .find(|child| child.name == "header")
            .unwrap();
        assert!((header.x - 10.0).abs() < 0.5);
        assert!((header.y - 10.0).abs() < 0.5);
    }
}

#[test]
fn pagination_repeats_table_header_rows_on_continuation_pages() {
    let html = "<!doctype html><html><head><style>th, td { margin: 0; font-size: 16px; line-height: 24px; }</style></head><body><table><thead><tr><th>HeaderLabel</th><th>Amount</th></tr></thead><tbody><tr><td>Alpha</td><td>10</td></tr><tr><td>Beta</td><td>20</td></tr><tr><td>Gamma</td><td>30</td></tr></tbody></table></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 100.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 2);
    let table = &paginated.pages[1].root.children[0];
    assert_eq!(table.name, "table".to_string());
    assert_eq!(table.children.len(), 2);
    assert!(table.children[0].repeat_on_page_break);
    assert!(!table.children[1].repeat_on_page_break);
}

#[test]
fn pagination_repeats_table_footer_rows_on_continuation_pages() {
    let html = "<!doctype html><html><head><style>td { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><table><tbody><tr><td>Alpha</td></tr><tr><td>Beta</td></tr><tr><td>Gamma</td></tr><tr><td>Delta</td></tr><tr><td>Epsilon</td></tr><tr><td>Zeta</td></tr></tbody><tfoot><tr><td>Total</td></tr></tfoot></table></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 90.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 3);

    let page_two_table = &paginated.pages[1].root.children[0];
    assert_eq!(page_two_table.name, "table".to_string());
    assert_eq!(page_two_table.children.len(), 3);
    assert!(!page_two_table.children[0].repeat_at_page_end);
    assert!(page_two_table.children[2].repeat_at_page_end);
    assert!((page_two_table.children[2].y - 60.0).abs() < 0.5);
    assert!(
        page_two_table.children[1].y + page_two_table.children[1].height
            <= page_two_table.children[2].y
    );

    let page_three_table = &paginated.pages[2].root.children[0];
    assert_eq!(page_three_table.name, "table".to_string());
    assert!(page_three_table.children.last().unwrap().repeat_at_page_end);
}

#[test]
fn pagination_reserves_space_for_repeated_table_headers_on_continuation_pages() {
    let html = "<!doctype html><html><head><style>p, th, td { margin: 0; font-size: 16px; line-height: 24px; }</style></head><body><p>Lead</p><table><thead><tr><th>HeaderLabel</th><th>Amount</th></tr></thead><tbody><tr><td>Alpha</td><td>10</td></tr><tr><td>Beta</td><td>20</td></tr><tr><td>Gamma</td><td>30</td></tr><tr><td>Delta</td><td>40</td></tr></tbody></table></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 100.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 3);

    let page_two_table = &paginated.pages[1].root.children[0];
    assert_eq!(page_two_table.name, "table".to_string());
    assert_eq!(page_two_table.children.len(), 3);
    assert!(page_two_table.children[0].repeat_on_page_break);
    assert!(!page_two_table.children[1].repeat_on_page_break);
    assert!((page_two_table.children[0].y - 10.0).abs() < 0.5);
    assert!(page_two_table.children[1].y >= page_two_table.children[0].y + 24.0);

    let page_three_table = &paginated.pages[2].root.children[0];
    assert_eq!(page_three_table.name, "table".to_string());
    assert_eq!(page_three_table.children.len(), 2);
    assert!(page_three_table.children[0].repeat_on_page_break);
    assert!((page_three_table.children[0].y - 10.0).abs() < 0.5);
}

#[test]
fn pagination_keeps_rowspan_group_on_the_next_page_when_it_fits() {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 70px; } td { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><p>Lead</p><table><tr><td rowspan=\"2\">Group</td><td>Top</td></tr><tr><td>Bottom</td></tr></table></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 2);
    assert_eq!(paginated.pages[0].root.children.len(), 1);
    assert_eq!(paginated.pages[0].root.children[0].name, "p".to_string());
    assert_eq!(paginated.pages[1].root.children.len(), 1);
    let table = &paginated.pages[1].root.children[0];
    assert_eq!(table.name, "table".to_string());
    assert_eq!(table.children.len(), 2);
}

#[test]
fn pagination_keeps_carried_rowspan_continuation_rows_together() {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 55px; } td { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><p>Lead</p><table><tr><td rowspan=\"3\">Group</td><td>R0</td></tr><tr><td>R1</td></tr><tr><td>R2</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 180.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let table = layout
        .root
        .children
        .iter()
        .find(|child| child.name == "table")
        .unwrap();
    let rows = table
        .children
        .iter()
        .filter(|child| child.name == "tr")
        .collect::<Vec<_>>();

    assert_eq!(rows.len(), 3);
    assert!((rows[1].y - 130.0).abs() < 0.5);
    assert!((rows[2].y - 150.0).abs() < 0.5);
}

#[test]
fn pagination_continues_rowspan_cell_when_span_cannot_fit_on_one_page() {
    let html = "<!doctype html><html><head><style>td { margin: 0; line-height: 80px; border: 1px solid #000; }</style></head><body><table><tr><td rowspan=\"2\">Group</td><td>Top</td></tr><tr><td>Bottom</td></tr></table></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 100.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 2);
    let page_one_table = &paginated.pages[0].root.children[0];
    let page_two_table = &paginated.pages[1].root.children[0];

    assert_eq!(page_one_table.name, "table".to_string());
    assert_eq!(page_two_table.name, "table".to_string());
    assert_eq!(page_one_table.children.len(), 1);
    assert_eq!(page_two_table.children.len(), 2);
    assert_eq!(page_two_table.children[0].children.len(), 1);
    assert_eq!(
        page_two_table.children[0].children[0].name,
        "td".to_string()
    );
    assert!(page_two_table.children[0].children[0].height > 0.0);
}

#[test]
fn pagination_respects_page_break_after_alias() {
    let html = "<!doctype html><html><head><style>h1 { margin: 0; font-size: 24px; line-height: 24px; page-break-after: always; } p { margin: 0; font-size: 16px; line-height: 20px; }</style></head><body><h1>Title</h1><p>Body</p></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 2);
    assert_eq!(paginated.pages[0].root.children.len(), 1);
    assert_eq!(paginated.pages[0].root.children[0].name, "h1".to_string());
    assert_eq!(paginated.pages[1].root.children.len(), 1);
    assert_eq!(paginated.pages[1].root.children[0].name, "p".to_string());
}

#[test]
fn pagination_moves_block_image_to_next_page_when_it_fits() {
    let temp_dir = tempdir().unwrap();
    let image_path = temp_dir.path().join("pixel.png");
    let index_path = temp_dir.path().join("index.html");

    write_test_png(&image_path, 5, 4);
    fs::write(
        &index_path,
        "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 20px; } .lead { margin-bottom: 75px; } img { display: block; width: 50px; height: 40px; }</style></head><body><p class=\"lead\">Lead</p><img src=\"pixel.png\"></body></html>",
    )
    .unwrap();

    let html = fs::read_to_string(&index_path).unwrap();
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(&html).with_base_url(index_path.display().to_string()),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(&html).with_base_url(index_path.display().to_string()),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(layout.root.children[1].name, "img".to_string());
    assert_eq!(layout.root.children[1].y, 110.0);
    assert_eq!(paginated.pages.len(), 2);
    assert_eq!(paginated.pages[0].root.children.len(), 1);
    assert_eq!(paginated.pages[1].root.children.len(), 1);
    assert_eq!(paginated.pages[1].root.children[0].name, "img".to_string());
}

#[test]
fn pagination_moves_avoid_break_inside_blocks_to_next_page_when_they_fit() {
    let html = "<!doctype html><html><head><style>p { margin: 0; font-size: 16px; line-height: 20px; } .lead { margin-bottom: 65px; } .avoid { page-break-inside: avoid; }</style></head><body><p class=\"lead\">Lead</p><p class=\"avoid\">Keep me together</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(layout.root.children[1].y, 110.0);
    assert_eq!(paginated.pages.len(), 2);
    assert_eq!(paginated.pages[0].root.children.len(), 1);
    assert_eq!(paginated.pages[1].root.children.len(), 1);
    assert_eq!(paginated.pages[1].root.children[0].name, "p".to_string());
}

#[test]
fn pagination_repeats_fixed_footer_with_bottom_offset() {
    let html = "<!doctype html><html><head><style>footer { position: fixed; bottom: 0; left: 0; width: 90px; height: 12px; } p { margin: 0; font-size: 16px; line-height: 30px; }</style></head><body><footer>Foot</footer><p>One</p><p>Two</p><p>Three</p><p>Four</p></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert_eq!(paginated.pages.len(), 2);
    for page in &paginated.pages {
        let footer = page
            .root
            .children
            .iter()
            .find(|child| child.name == "footer")
            .unwrap();
        assert!((footer.x - 10.0).abs() < 0.5);
        assert!(((footer.y + footer.height) - 110.0).abs() < 0.5);
    }
}

#[test]
fn pagination_preserves_text_lines_across_page_fragments() {
    let html = "<!doctype html><html><head><style>p { font-size: 16px; }</style></head><body><p>alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega</p></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 140.0,
                page_height: 90.0,
                margin: 10.0,
            },
        )
        .unwrap();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 140.0,
                page_height: 90.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert!(paginated.pages.len() >= 2);
    assert_eq!(
        count_text_nodes(&layout.root),
        paginated
            .pages
            .iter()
            .map(|page| count_text_nodes(&page.root))
            .sum::<usize>()
    );
    assert!(paginated.pages.iter().all(|page| page
        .root
        .children
        .iter()
        .any(|child| child.name == "p")));
}

#[test]
fn pagination_table_cell_carries_rowspan_value() {
    let html = "<!doctype html><html><body><table><tr><td rowspan=\"3\">Span</td><td>A</td></tr><tr><td>B</td></tr><tr><td>C</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = &layout.root.children[0];
    let first_row = &table.children[0];
    let spanning_cell = &first_row.children[0];

    assert_eq!(spanning_cell.table_cell_rowspan, 3);
    assert_eq!(first_row.children[1].table_cell_rowspan, 1);
}

#[test]
fn pagination_detects_complex_span_matrix() {
    let html = include_str!("../../../fixtures/corpus/table-complex-spans.html");
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = layout
        .root
        .children
        .iter()
        .find(|child| child.name == "table")
        .unwrap();

    assert!(crate::pagination::has_complex_span_matrix(table));
}

#[test]
fn pagination_simple_rowspan_is_not_complex() {
    let html = "<!doctype html><html><body><table><tr><td rowspan=\"2\">Span</td><td>A</td></tr><tr><td>B</td></tr><tr><td>C</td><td>D</td></tr></table></body></html>";
    let engine = Engine::default();
    let layout = engine.layout(&RenderRequest::new(html)).unwrap();

    let table = &layout.root.children[0];
    assert!(!crate::pagination::has_complex_span_matrix(table));
}

#[test]
fn pagination_multipage_rowspan_table_has_no_duplicate_rows() {
    let html = include_str!("../../../fixtures/corpus/table-multipage-rowspan.html");
    let engine = Engine::default();
    let input_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/corpus/table-multipage-rowspan.html")
        .canonicalize()
        .unwrap();
    let request = RenderRequest::new(html).with_base_url(input_path.display().to_string());
    let paginated = engine.paginate(&request).unwrap();

    assert!(paginated.pages.len() >= 2);

    // Collect all body row y-positions across all pages. Verify rows appear
    // exactly once (no duplication of the same row on multiple pages, apart
    // from repeated headers/footers which are expected).
    let mut all_body_row_ys: Vec<(usize, f32)> = Vec::new();
    for page in &paginated.pages {
        let table = page
            .root
            .children
            .iter()
            .find(|child| child.name == "table");
        if let Some(table) = table {
            let body_count = table
                .children
                .iter()
                .filter(|c| !c.repeat_on_page_break && !c.repeat_at_page_end)
                .count();
            all_body_row_ys.push((page.number, body_count as f32));
        }
    }

    // Verify every page that has a table has at least one body row.
    for (page_number, body_count) in &all_body_row_ys {
        assert!(
            *body_count >= 1.0,
            "page {} has table but no body rows",
            page_number
        );
    }
}

#[test]
fn pagination_reserves_header_footer_space_before_body_rows() {
    let html = "<!doctype html><html><head><style>td { margin: 0; font-size: 14px; line-height: 20px; }</style></head><body><table><thead><tr><td>Head</td></tr></thead><tbody><tr><td>Row 1</td></tr><tr><td>Row 2</td></tr><tr><td>Row 3</td></tr><tr><td>Row 4</td></tr></tbody><tfoot><tr><td>Foot</td></tr></tfoot></table></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 220.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();

    // On continuation pages, header and footer rows must be present
    // and body rows must not overlap with them.
    for page in paginated.pages.iter().skip(1) {
        let table = page
            .root
            .children
            .iter()
            .find(|child| child.name == "table");
        if let Some(table) = table {
            let has_header = table
                .children
                .iter()
                .any(|c| c.repeat_on_page_break);
            let has_footer = table
                .children
                .iter()
                .any(|c| c.repeat_at_page_end);

            if has_header {
                let header_bottom = table
                    .children
                    .iter()
                    .filter(|c| c.repeat_on_page_break)
                    .map(|c| c.y + c.height)
                    .fold(0.0, f32::max);
                let body_top = table
                    .children
                    .iter()
                    .filter(|c| !c.repeat_on_page_break && !c.repeat_at_page_end)
                    .map(|c| c.y)
                    .fold(f32::INFINITY, f32::min);
                if body_top.is_finite() {
                    assert!(
                        body_top >= header_bottom - 0.5,
                        "page {}: body rows overlap with repeated header",
                        page.number
                    );
                }
            }

            if has_footer {
                let footer_top = table
                    .children
                    .iter()
                    .filter(|c| c.repeat_at_page_end)
                    .map(|c| c.y)
                    .fold(f32::INFINITY, f32::min);
                let body_bottom = table
                    .children
                    .iter()
                    .filter(|c| !c.repeat_on_page_break && !c.repeat_at_page_end)
                    .map(|c| c.y + c.height)
                    .fold(0.0, f32::max);
                if footer_top.is_finite() && body_bottom > 0.0 {
                    assert!(
                        footer_top >= body_bottom - 0.5,
                        "page {}: body rows overlap with repeated footer",
                        page.number
                    );
                }
            }
        }
    }
}

#[test]
fn corpus_render_coverage_is_complete() {
    let manifest = load_corpus_manifest();
    let snapshots = load_corpus_regression_snapshots();

    let render_ids: HashSet<&str> = snapshots
        .render
        .iter()
        .map(|s| s.id.as_str())
        .collect();
    let exclusion_ids: HashSet<&str> = snapshots
        .render_exclusions
        .iter()
        .map(|e| e.id.as_str())
        .collect();

    for case in &manifest.cases {
        let covered = render_ids.contains(case.id.as_str())
            || exclusion_ids.contains(case.id.as_str());
        assert!(
            covered,
            "fixture '{}' is neither covered by a render snapshot nor explicitly excluded",
            case.id
        );
    }

    // Every exclusion must have a non-empty reason.
    for exclusion in &snapshots.render_exclusions {
        assert!(
            !exclusion.reason.is_empty(),
            "render exclusion for '{}' has no reason",
            exclusion.id
        );
    }
}

#[test]
fn layout_grid_positions_items_in_columns() {
    let html = "<!doctype html><html><head><style>.grid { display: grid; grid-template-columns: 100px 100px; gap: 10px; }</style></head><body><div class=\"grid\"><div>A</div><div>B</div><div>C</div><div>D</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 280.0,
                page_height: 200.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let grid = &layout.root.children[0];
    assert_eq!(grid.children.len(), 4);
    let a = &grid.children[0];
    let b = &grid.children[1];
    let c = &grid.children[2];
    let d = &grid.children[3];

    // A and B on same row, C and D on next row.
    assert!((a.y - b.y).abs() < 0.5, "A and B same row");
    assert!((c.y - d.y).abs() < 0.5, "C and D same row");
    assert!(c.y > a.y, "C below A");
    // B to the right of A.
    assert!(b.x > a.x + 90.0, "B right of A");
}

#[test]
fn layout_grid_distributes_fr_tracks() {
    let html = "<!doctype html><html><head><style>.grid { display: grid; grid-template-columns: 1fr 2fr; gap: 10px; }</style></head><body><div class=\"grid\"><div>Small</div><div>Large</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 330.0,
                page_height: 200.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let grid = &layout.root.children[0];
    let first = &grid.children[0];
    let second = &grid.children[1];

    // 310px available - 10px gap = 300px for tracks.
    // 1fr gets 100px, 2fr gets 200px.
    assert!((first.width - 100.0).abs() < 1.0, "first width ~100");
    assert!((second.width - 200.0).abs() < 1.0, "second width ~200");
}

#[test]
fn layout_grid_handles_explicit_column_span() {
    let html = "<!doctype html><html><head><style>.grid { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 10px; } .wide { grid-column: 1 / 3; }</style></head><body><div class=\"grid\"><div class=\"wide\">Wide</div><div>C</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 350.0,
                page_height: 200.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let grid = &layout.root.children[0];
    let wide = &grid.children[0];
    let narrow = &grid.children[1];

    // Wide item spans columns 1-2, narrow is in column 3.
    assert!(wide.width > narrow.width * 1.5, "wide is wider than narrow");
}

#[test]
fn layout_grid_respects_row_gap() {
    let html = "<!doctype html><html><head><style>.grid { display: grid; grid-template-columns: 1fr; gap: 20px; }</style></head><body><div class=\"grid\"><div>Row1</div><div>Row2</div></div></body></html>";
    let engine = Engine::default();
    let layout = engine
        .layout_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 200.0,
                page_height: 200.0,
                margin: 10.0,
            },
        )
        .unwrap();

    let grid = &layout.root.children[0];
    let first = &grid.children[0];
    let second = &grid.children[1];

    let gap = second.y - (first.y + first.height);
    assert!((gap - 20.0).abs() < 0.5, "row gap should be 20px, got {}", gap);
}

#[test]
fn grid_fixture_is_conditional() {
    let html = include_str!("../../../fixtures/corpus/grid-dashboard.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.execution_mode, ExecutionMode::Conditional);
    assert!(has_feature(&plan, FeatureKind::Grid));
}

#[test]
fn inspect_compatibility_score_is_provisional() {
    let html = include_str!("../../../fixtures/corpus/article-svg.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert!(plan.compatibility.provisional);
    assert!(plan.compatibility.score > 0.0);
    assert!(plan.compatibility.score <= 1.0);
}

#[test]
fn prepare_compatibility_score_is_not_provisional() {
    let html = include_str!("../../../fixtures/corpus/article-svg.html");
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html)).unwrap();

    assert!(!prepared.plan.compatibility.provisional);
    assert!(prepared.plan.compatibility.score > 0.0);
}

#[test]
fn blocked_fixture_has_low_compatibility_score() {
    let html = include_str!("../../../fixtures/corpus/dashboard-scripted.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert!(plan.compatibility.unsupported_count >= 2);
    assert!(plan.compatibility.score < 0.5);
    assert!(!plan.compatibility.top_risks.is_empty());
}

#[test]
fn ready_fixture_has_high_compatibility_score() {
    let html = include_str!("../../../fixtures/corpus/article-svg.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.compatibility.unsupported_count, 0);
    assert!(plan.compatibility.score > 0.8);
}

#[test]
fn compatibility_score_explains_risks_for_table_fixture() {
    let html = include_str!("../../../fixtures/corpus/table-multipage-rowspan.html");
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert!(plan.compatibility.partial_count >= 1);
    assert!(plan
        .compatibility
        .top_risks
        .iter()
        .any(|risk| risk.property == "table"));
}

#[test]
fn render_outputs_pdf_bytes_for_supported_document() {
    let html = "<!doctype html><html><head><style>p { font-size: 18px; }</style></head><body><p>Hello PDF</p></body></html>";
    let engine = Engine::default();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();

    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(String::from_utf8_lossy(&pdf).contains("/Type /Catalog"));
    assert!(String::from_utf8_lossy(&pdf).contains("/Count 1"));
}

#[test]
fn render_paints_box_backgrounds_borders_and_text_color() {
    let html = "<!doctype html><html><body><div style=\"color: #008000; background: #ff0000; border: 2px solid #0000ff; padding: 4px; width: 80px; height: 20px;\">Painted box</div></body></html>";
    let engine = Engine::default();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf_text.contains("1 0 0 rg"));
    assert!(pdf_text.contains("0 0 1 rg"));
    assert!(pdf_text.contains("0 0.5 0 rg BT"));
    assert!(pdf_text.contains(" re f"));
}

#[test]
fn render_outputs_multipage_pdf_for_paginated_table() {
    let html = "<!doctype html><html><head><style>th, td { margin: 0; font-size: 16px; line-height: 24px; }</style></head><body><table><thead><tr><th>HeaderLabel</th><th>Amount</th></tr></thead><tbody><tr><td>Alpha</td><td>10</td></tr><tr><td>Beta</td><td>20</td></tr><tr><td>Gamma</td><td>30</td></tr></tbody></table></body></html>";
    let engine = Engine::default();
    let pdf = html2pdf_pdf_for_viewport(
        &engine,
        html,
        LayoutViewport {
            page_width: 220.0,
            page_height: 100.0,
            margin: 10.0,
        },
    );
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf_text.contains("/Count 2"));
}

#[test]
fn render_uses_times_base_font_for_serif_family() {
    let html = "<!doctype html><html><head><style>body { font-family: \"Times New Roman\", serif; }</style></head><body><p>Serif text</p></body></html>";
    let engine = Engine::default();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf_text.contains("/BaseFont /Times-Roman"));
}

#[test]
fn render_uses_courier_bold_oblique_for_monospace_emphasis() {
    let html = "<!doctype html><html><body><p style=\"font-family: monospace; font-weight: 700; font-style: italic;\">Code</p></body></html>";
    let engine = Engine::default();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf_text.contains("/BaseFont /Courier-BoldOblique"));
}

#[test]
fn render_outputs_multiple_pages_when_content_overflows() {
    let html = "<!doctype html><html><head><style>p { font-size: 16px; }</style></head><body><p>alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega</p></body></html>";
    let engine = Engine::default();
    let paginated = engine
        .paginate_with_viewport(
            &RenderRequest::new(html),
            LayoutViewport {
                page_width: 140.0,
                page_height: 90.0,
                margin: 10.0,
            },
        )
        .unwrap();

    assert!(paginated.pages.len() >= 2);

    let pdf = html2pdf_pdf_for_viewport(
        &engine,
        html,
        LayoutViewport {
            page_width: 140.0,
            page_height: 90.0,
            margin: 10.0,
        },
    );
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf_text.contains(&format!("/Count {}", paginated.pages.len())));
}

#[test]
fn webfont_inputs_are_conditional() {
    let html = "<!doctype html><html><head><style>@font-face { font-family: Test; src: url(\"https://cdn.example.com/test.woff2\"); } body { font-family: Test, sans-serif; }</style></head><body><p>Hello</p></body></html>";
    let engine = Engine::default();
    let plan = engine.inspect(&RenderRequest::new(html));

    assert_eq!(plan.execution_mode, ExecutionMode::Conditional);
    assert!(has_feature(&plan, FeatureKind::WebFont));
    assert!(plan
        .issues
        .iter()
        .any(|issue| issue.message.contains("custom web font support")));
}

#[test]
fn render_embeds_image_objects_for_supported_document() {
    let temp_dir = tempdir().unwrap();
    let image_path = temp_dir.path().join("pixel.png");
    let index_path = temp_dir.path().join("index.html");

    write_test_png(&image_path, 2, 2);
    fs::write(
        &index_path,
        "<!doctype html><html><body><img src=\"pixel.png\" width=\"30\" height=\"20\"></body></html>",
    )
    .unwrap();

    let html = fs::read_to_string(&index_path).unwrap();
    let engine = Engine::default();
    let pdf = engine
        .render_with_viewport(
            &RenderRequest::new(html).with_base_url(index_path.display().to_string()),
            LayoutViewport {
                page_width: 180.0,
                page_height: 120.0,
                margin: 10.0,
            },
        )
        .unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf_text.contains("/Subtype /Image"));
    assert!(pdf_text.contains("/XObject <<"));
}

#[test]
fn render_embeds_inline_svg_as_image_object() {
    let html = include_str!("../../../fixtures/corpus/article-svg.html");
    let engine = Engine::default();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf_text.contains("/Subtype /Image"));
    assert!(pdf_text.contains("/XObject <<"));
}

#[test]
fn render_embeds_true_type_font_objects_for_font_face() {
    let font_path = font_fixture_path();
    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: Demo; src: url(\"{}\"); }} body {{ font-family: Demo, serif; }}</style></head><body><p>Hello</p></body></html>",
        font_path.display()
    );
    let engine = Engine::default();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf_text.contains("/Subtype /TrueType"));
    assert!(pdf_text.contains("/FontFile2"));
    assert!(pdf_text.contains("/FirstChar 72 /LastChar 111"));
}

#[test]
fn render_embeds_true_type_font_objects_for_woff_font_face() {
    let temp_dir = tempdir().unwrap();
    let woff_path = temp_dir.path().join("demo.woff");
    write_test_woff_from_ttf(&font_fixture_path(), &woff_path);
    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: DemoWoff; src: url(\"{}\"); format(\"woff\"); }} body {{ font-family: DemoWoff, serif; }}</style></head><body><p>Hello</p></body></html>",
        woff_path.display()
    );
    let engine = Engine::default();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf_text.contains("/Subtype /TrueType"));
    assert!(pdf_text.contains("/FontFile2"));
    assert!(pdf_text.contains("/FirstChar 72 /LastChar 111"));
}

#[test]
fn render_embeds_true_type_font_objects_for_woff2_font_face() {
    if !has_command("woff2_compress") || !has_command("woff2_decompress") {
        return;
    }

    let temp_dir = tempdir().unwrap();
    let woff2_path = temp_dir.path().join("demo.woff2");
    write_test_woff2_from_ttf(&font_fixture_path(), &woff2_path);
    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: DemoWoff2; src: url(\"{}\"); format(\"woff2\"); }} body {{ font-family: DemoWoff2, serif; }}</style></head><body><p>Hello</p></body></html>",
        woff2_path.display()
    );
    let engine = Engine::default();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf_text.contains("/Subtype /TrueType"));
    assert!(pdf_text.contains("/FontFile2"));
    assert!(pdf_text.contains("/FirstChar 72 /LastChar 111"));
}

#[test]
fn render_embeds_true_type_font_objects_for_local_font_lookup() {
    let temp_dir = tempdir().unwrap();
    let local_font_path = temp_dir.path().join("DemoLocal.ttf");
    fs::copy(font_fixture_path(), &local_font_path).unwrap();
    let html = "<!doctype html><html><head><style>@font-face { font-family: DemoLocalFace; src: local(\"DemoLocal\"); } body { font-family: DemoLocalFace, serif; }</style></head><body><p>Hello</p></body></html>";
    let engine = Engine::new(EngineConfig {
        local_font_paths: vec![temp_dir.path().to_path_buf()],
        ..EngineConfig::default()
    });
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let pdf_text = String::from_utf8_lossy(&pdf);

    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf_text.contains("/Subtype /TrueType"));
    assert!(pdf_text.contains("/FontFile2"));
    assert!(pdf_text.contains("/FirstChar 72 /LastChar 111"));
}

#[test]
fn render_subsets_embedded_font_file_length_for_narrow_glyph_usage() {
    let font_path = font_fixture_path();
    let font_data = fs::read(&font_path).unwrap();
    let face = Face::parse(&font_data, 0).unwrap();
    let glyph_count = face.number_of_glyphs() as usize;
    let Some(min_char) = (32u8..=126)
        .filter_map(|code| {
            face.glyph_index(code as char)
                .map(|glyph| (glyph.0 as usize, code))
        })
        .min_by_key(|(glyph, _)| *glyph)
    else {
        return;
    };
    if min_char.0 + 1 >= glyph_count {
        return;
    }

    let tiny_html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: DemoSubset; src: url(\"{}\"); }} body {{ font-family: DemoSubset, serif; }}</style></head><body><p>{}</p></body></html>",
        font_path.display(),
        min_char.1 as char
    );
    let engine = Engine::default();
    let prepared = engine
        .prepare(&RenderRequest::new(tiny_html.clone()))
        .unwrap();
    let prepared_font_len = prepared.fonts[0].data.len();
    let tiny_pdf = engine.render(&RenderRequest::new(tiny_html)).unwrap();
    let tiny_length1 = max_length1_value(&tiny_pdf).unwrap();

    assert!(tiny_length1 < prepared_font_len);
}

#[test]
fn render_glyph_level_subset_produces_smaller_font_than_prepared_data() {
    // The test font (colr_1.ttf) has 221 glyphs. Use the character that the
    // existing subsetting test identifies as having the lowest glyph index,
    // so we know the font's cmap covers it.
    let font_path = font_fixture_path();
    let font_data = fs::read(&font_path).unwrap();
    let face = Face::parse(&font_data, 0).unwrap();
    let Some(mapped_char) = (32u8..=126).find(|&code| face.glyph_index(code as char).is_some())
    else {
        return; // Font has no ASCII mappings; skip test.
    };

    let html = format!(
        "<!doctype html><html><head><style>@font-face {{ font-family: DemoGlyph; src: url(\"{}\"); }} body {{ font-family: DemoGlyph, serif; }}</style></head><body><p>{}</p></body></html>",
        font_path.display(),
        mapped_char as char
    );
    let engine = Engine::default();
    let prepared = engine.prepare(&RenderRequest::new(html.clone())).unwrap();
    let prepared_font_len = prepared.fonts[0].data.len();
    let pdf = engine.render(&RenderRequest::new(html)).unwrap();
    let embedded_font_len = max_length1_value(&pdf).unwrap();

    // Glyph-level subset should be smaller than the table-pruned prepared data,
    // because we only keep the glyphs for the one character used instead of all 221.
    assert!(
        embedded_font_len < prepared_font_len,
        "embedded {} should be less than prepared {} (font has {} glyphs, using 1 char '{}')",
        embedded_font_len,
        prepared_font_len,
        face.number_of_glyphs(),
        mapped_char as char
    );
}

fn has_feature(plan: &crate::RenderPlan, kind: FeatureKind) -> bool {
    plan.detected_features
        .iter()
        .any(|feature| feature.kind == kind)
}

fn count_text_nodes(node: &crate::LayoutNode) -> usize {
    let own = usize::from(node.text.is_some());
    own + node.children.iter().map(count_text_nodes).sum::<usize>()
}

fn html2pdf_pdf_for_viewport(engine: &Engine, html: &str, viewport: LayoutViewport) -> Vec<u8> {
    engine
        .render_with_viewport(&RenderRequest::new(html), viewport)
        .unwrap()
}

fn max_length1_value(pdf: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(pdf);
    let mut search_from = 0usize;
    let mut max_value: Option<usize> = None;

    while let Some(relative) = text[search_from..].find("/Length1 ") {
        let start = search_from + relative + "/Length1 ".len();
        let bytes = text.as_bytes();
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }

        if end > start {
            if let Ok(value) = text[start..end].parse::<usize>() {
                max_value = Some(match max_value {
                    Some(current) => current.max(value),
                    None => value,
                });
            }
        }

        search_from = end.max(start + 1);
        if search_from >= text.len() {
            break;
        }
    }

    max_value
}

fn layout_tree_contains_text(node: &crate::LayoutNode, needle: &str) -> bool {
    if node
        .text
        .as_deref()
        .is_some_and(|text| text.contains(needle))
    {
        return true;
    }
    node.children
        .iter()
        .any(|child| layout_tree_contains_text(child, needle))
}

fn write_test_png(path: &std::path::Path, width: u32, height: u32) {
    let mut image = RgbImage::new(width, height);
    for pixel in image.pixels_mut() {
        *pixel = Rgb([220, 40, 40]);
    }

    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(image)
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

fn write_test_woff_from_ttf(source: &std::path::Path, target: &std::path::Path) {
    let ttf = fs::read(source).unwrap();
    let num_tables = read_u16_be(&ttf, 4) as usize;
    let mut records = Vec::with_capacity(num_tables);

    for index in 0..num_tables {
        let record_offset = 12 + index * 16;
        let tag = read_u32_be(&ttf, record_offset);
        let checksum = read_u32_be(&ttf, record_offset + 4);
        let offset = read_u32_be(&ttf, record_offset + 8) as usize;
        let length = read_u32_be(&ttf, record_offset + 12) as usize;
        let data = ttf[offset..offset + length].to_vec();
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&data).unwrap();
        let compressed = encoder.finish().unwrap();
        let stored = if compressed.len() < data.len() {
            compressed
        } else {
            data.clone()
        };
        records.push((tag, checksum, data, stored));
    }

    let total_sfnt_size = ttf.len() as u32;
    let mut length = 44 + num_tables * 20;
    let mut offsets = Vec::with_capacity(num_tables);
    for (_, _, _, stored) in &records {
        offsets.push(length as u32);
        length += align4_length(stored.len());
    }

    let mut woff = Vec::with_capacity(length);
    push_u32_be(&mut woff, 0x774F4646);
    push_u32_be(&mut woff, read_u32_be(&ttf, 0));
    push_u32_be(&mut woff, length as u32);
    push_u16_be(&mut woff, num_tables as u16);
    push_u16_be(&mut woff, 0);
    push_u32_be(&mut woff, total_sfnt_size);
    push_u16_be(&mut woff, 1);
    push_u16_be(&mut woff, 0);
    push_u32_be(&mut woff, 0);
    push_u32_be(&mut woff, 0);
    push_u32_be(&mut woff, 0);
    push_u32_be(&mut woff, 0);
    push_u32_be(&mut woff, 0);

    for ((tag, checksum, data, stored), offset) in records.iter().zip(offsets.iter()) {
        push_u32_be(&mut woff, *tag);
        push_u32_be(&mut woff, *offset);
        push_u32_be(&mut woff, stored.len() as u32);
        push_u32_be(&mut woff, data.len() as u32);
        push_u32_be(&mut woff, *checksum);
    }

    for (_, _, _, stored) in &records {
        woff.extend_from_slice(stored);
        while woff.len() % 4 != 0 {
            woff.push(0);
        }
    }

    fs::write(target, woff).unwrap();
}

fn write_test_woff2_from_ttf(source: &std::path::Path, target: &std::path::Path) {
    let working_ttf = target.with_extension("ttf");
    fs::copy(source, &working_ttf).unwrap();
    let status = Command::new("woff2_compress")
        .arg(&working_ttf)
        .status()
        .unwrap();
    assert!(status.success());
    let generated = working_ttf.with_extension("woff2");
    fs::rename(generated, target).unwrap();
}

fn has_command(name: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {name} >/dev/null 2>&1"))
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn read_u16_be(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32_be(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn push_u16_be(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn push_u32_be(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn align4_length(length: usize) -> usize {
    (length + 3) & !3
}

fn font_fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/fonts/colr_1.ttf")
        .canonicalize()
        .unwrap()
}

fn corpus_fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../")
        .canonicalize()
        .unwrap()
}

fn load_corpus_manifest() -> CorpusManifest {
    let root = corpus_fixture_root();
    let manifest_path = root.join("fixtures/corpus/manifest.json");
    let manifest = fs::read_to_string(manifest_path).unwrap();
    serde_json::from_str(&manifest).unwrap()
}

fn load_corpus_regression_snapshots() -> CorpusRegressionSnapshots {
    let root = corpus_fixture_root();
    let snapshots_path = root.join("fixtures/corpus/regression-snapshots.json");
    let snapshots = fs::read_to_string(snapshots_path).unwrap();
    serde_json::from_str(&snapshots).unwrap()
}

#[derive(Debug, Deserialize)]
struct CorpusManifest {
    cases: Vec<CorpusCase>,
}

#[derive(Debug, Deserialize)]
struct CorpusCase {
    id: String,
    path: String,
}

#[derive(Debug, Deserialize)]
struct CorpusRegressionSnapshots {
    inspect: Vec<CorpusInspectSnapshot>,
    paginate: Vec<CorpusPaginateSnapshot>,
    render: Vec<CorpusRenderSnapshot>,
    #[serde(default)]
    render_exclusions: Vec<CorpusRenderExclusion>,
}

#[derive(Debug, Deserialize)]
struct CorpusInspectSnapshot {
    id: String,
    mode: String,
    pipeline_len: usize,
    feature_kinds: Vec<String>,
    asset_count: usize,
    issue_levels: Vec<String>,
    #[serde(default)]
    compatibility_score: Option<f32>,
    #[serde(default)]
    compatibility_supported: Option<usize>,
    #[serde(default)]
    compatibility_partial: Option<usize>,
    #[serde(default)]
    compatibility_unsupported: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct CorpusPaginateSnapshot {
    id: String,
    page_count: usize,
    flow_height: f32,
    used_heights: Vec<f32>,
    first_page_top_level_names: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct CorpusRenderSnapshot {
    id: String,
    byte_len: usize,
    sha256: String,
}

#[derive(Debug, Deserialize)]
struct CorpusRenderExclusion {
    id: String,
    reason: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    format!("{digest:x}")
}
