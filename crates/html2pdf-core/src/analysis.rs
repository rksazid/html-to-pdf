use scraper::{Html, Selector};

use crate::{AssetKind, AssetReference, DetectedFeature, FeatureKind};

#[derive(Debug, Clone)]
pub struct DocumentAnalysis {
    pub detected_features: Vec<DetectedFeature>,
    pub asset_references: Vec<AssetReference>,
    pub inline_stylesheets: Vec<String>,
    pub inline_svgs: Vec<String>,
    pub uses_remote_assets: bool,
}

#[derive(Debug, Clone)]
pub struct StylesheetAnalysis {
    pub detected_features: Vec<DetectedFeature>,
    pub uses_remote_assets: bool,
}

pub fn analyze_html(html: &str) -> DocumentAnalysis {
    let document = Html::parse_document(html);
    let mut detected_features = Vec::new();
    let mut asset_references = Vec::new();
    let mut inline_stylesheets = Vec::new();
    let mut inline_svgs = Vec::new();
    let mut uses_remote_assets = false;

    let stylesheet_selector = Selector::parse(r#"link[rel~="stylesheet"]"#).unwrap();
    for element in document.select(&stylesheet_selector) {
        let href = element.value().attr("href");
        add_feature(
            &mut detected_features,
            FeatureKind::ExternalCss,
            href.unwrap_or("link[rel=stylesheet]"),
        );
        if href.is_some_and(is_remote_url) {
            uses_remote_assets = true;
        }
        if href.is_some_and(looks_like_web_font_source) {
            add_feature(
                &mut detected_features,
                FeatureKind::WebFont,
                href.unwrap_or("remote font stylesheet"),
            );
        }
        if let Some(href) = href {
            add_asset_reference(&mut asset_references, AssetKind::Stylesheet, href);
        }
    }

    let style_selector = Selector::parse("style").unwrap();
    for element in document.select(&style_selector) {
        let css = element.text().collect::<Vec<_>>().join(" ");
        add_feature(&mut detected_features, FeatureKind::InlineStyle, "<style>");
        merge_stylesheet_analysis(
            analyze_stylesheet(&css),
            &mut detected_features,
            &mut uses_remote_assets,
        );
        inline_stylesheets.push(css);
    }

    let image_selector = Selector::parse("img").unwrap();
    for element in document.select(&image_selector) {
        if let Some(src) = element.value().attr("src") {
            if is_remote_url(src) {
                add_feature(&mut detected_features, FeatureKind::RemoteImage, src);
                uses_remote_assets = true;
            }
            if is_data_uri(src) {
                add_feature(&mut detected_features, FeatureKind::DataUri, src);
            } else {
                add_asset_reference(&mut asset_references, AssetKind::Image, src);
            }
        }
    }

    let svg_selector = Selector::parse("svg").unwrap();
    for element in document.select(&svg_selector) {
        add_feature(&mut detected_features, FeatureKind::Svg, "<svg>");
        inline_svgs.push(element.html());
    }

    let table_selector = Selector::parse("table").unwrap();
    if document.select(&table_selector).next().is_some() {
        add_feature(&mut detected_features, FeatureKind::Table, "<table>");
    }

    let canvas_selector = Selector::parse("canvas").unwrap();
    if document.select(&canvas_selector).next().is_some() {
        add_feature(&mut detected_features, FeatureKind::Canvas, "<canvas>");
    }

    let script_selector = Selector::parse("script").unwrap();
    for element in document.select(&script_selector) {
        if let Some(src) = element.value().attr("src") {
            add_feature(&mut detected_features, FeatureKind::ExternalScript, src);
            if is_remote_url(src) {
                uses_remote_assets = true;
            }
            add_asset_reference(&mut asset_references, AssetKind::Script, src);
        } else {
            add_feature(
                &mut detected_features,
                FeatureKind::InlineScript,
                "<script>",
            );
        }
        let script_text = element.text().collect::<Vec<_>>().join(" ");
        analyze_script_text(&script_text, &mut detected_features);
    }

    let any_selector = Selector::parse("*").unwrap();
    for element in document.select(&any_selector) {
        let name = element.value().name();
        if name.contains('-') {
            add_feature(&mut detected_features, FeatureKind::CustomElements, name);
        }
        if element.value().attr("shadowrootmode").is_some() {
            add_feature(
                &mut detected_features,
                FeatureKind::ShadowDom,
                "shadowrootmode attribute",
            );
        }
        if let Some(style) = element.value().attr("style") {
            merge_stylesheet_analysis(
                analyze_stylesheet(style),
                &mut detected_features,
                &mut uses_remote_assets,
            );
        }
        for (_, value) in element.value().attrs() {
            if is_data_uri(value) {
                add_feature(&mut detected_features, FeatureKind::DataUri, value);
            }
        }
    }

    DocumentAnalysis {
        detected_features,
        asset_references,
        inline_stylesheets,
        inline_svgs,
        uses_remote_assets,
    }
}

pub fn analyze_stylesheet(css: &str) -> StylesheetAnalysis {
    let lowered = css.to_ascii_lowercase();
    let mut detected_features = Vec::new();
    let mut uses_remote_assets = false;

    if lowered.contains("@media print") {
        add_feature(
            &mut detected_features,
            FeatureKind::PrintMedia,
            "@media print",
        );
    }

    if lowered.contains("@font-face") {
        add_feature(&mut detected_features, FeatureKind::WebFont, "@font-face");
    }

    if lowered.contains("display:flex") || lowered.contains("display: flex") {
        add_feature(
            &mut detected_features,
            FeatureKind::Flexbox,
            "display: flex",
        );
    }

    if lowered.contains("display:grid") || lowered.contains("display: grid") {
        add_feature(&mut detected_features, FeatureKind::Grid, "display: grid");
    }

    if lowered.contains("position:fixed") || lowered.contains("position: fixed") {
        add_feature(
            &mut detected_features,
            FeatureKind::FixedPosition,
            "position: fixed",
        );
    }

    if lowered.contains("url(http://") || lowered.contains("url(https://") {
        uses_remote_assets = true;
    }

    StylesheetAnalysis {
        detected_features,
        uses_remote_assets,
    }
}

fn analyze_script_text(script: &str, detected_features: &mut Vec<DetectedFeature>) {
    let lowered = script.to_ascii_lowercase();

    if lowered.contains("attachshadow(") {
        add_feature(detected_features, FeatureKind::ShadowDom, "attachShadow()");
    }

    if lowered.contains("customelements.define(") {
        add_feature(
            detected_features,
            FeatureKind::CustomElements,
            "customElements.define()",
        );
    }
}

fn add_feature(
    detected_features: &mut Vec<DetectedFeature>,
    kind: FeatureKind,
    evidence: impl Into<String>,
) {
    if detected_features.iter().any(|feature| feature.kind == kind) {
        return;
    }

    detected_features.push(DetectedFeature {
        kind,
        evidence: evidence.into(),
    });
}

fn add_asset_reference(
    asset_references: &mut Vec<AssetReference>,
    kind: AssetKind,
    source: impl Into<String>,
) {
    let source = source.into();
    if asset_references
        .iter()
        .any(|asset| asset.kind == kind && asset.source == source)
    {
        return;
    }

    asset_references.push(AssetReference { kind, source });
}

fn merge_stylesheet_analysis(
    stylesheet_analysis: StylesheetAnalysis,
    detected_features: &mut Vec<DetectedFeature>,
    uses_remote_assets: &mut bool,
) {
    for feature in stylesheet_analysis.detected_features {
        add_feature(detected_features, feature.kind, feature.evidence);
    }
    if stylesheet_analysis.uses_remote_assets {
        *uses_remote_assets = true;
    }
}

fn is_remote_url(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    lowered.starts_with("http://") || lowered.starts_with("https://")
}

fn is_data_uri(value: &str) -> bool {
    value.to_ascii_lowercase().starts_with("data:")
}

fn looks_like_web_font_source(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    lowered.contains("fonts.googleapis.com") || lowered.contains("fonts.gstatic.com")
}
