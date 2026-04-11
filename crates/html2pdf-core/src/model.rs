use std::path::PathBuf;

use crate::PipelineStage;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetPolicy {
    LocalOnly,
    AllowRemote,
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub allow_remote_assets: bool,
    pub allow_scripts: bool,
    pub allow_external_scripts: bool,
    pub script_max_count: usize,
    pub script_max_total_bytes: usize,
    pub script_max_execution_ms: u64,
    pub local_font_paths: Vec<PathBuf>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            allow_remote_assets: true,
            allow_scripts: false,
            allow_external_scripts: false,
            script_max_count: 16,
            script_max_total_bytes: 128 * 1024,
            script_max_execution_ms: 2000,
            local_font_paths: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Script execution results
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ScriptExecutionResult {
    pub scripts_found: usize,
    pub scripts_executed: usize,
    pub scripts_skipped: usize,
    pub total_bytes_processed: usize,
    pub mutations: Vec<ScriptMutation>,
    pub skip_reasons: Vec<ScriptSkipReason>,
    pub timed_out: bool,
}

impl Default for ScriptExecutionResult {
    fn default() -> Self {
        Self {
            scripts_found: 0,
            scripts_executed: 0,
            scripts_skipped: 0,
            total_bytes_processed: 0,
            mutations: Vec::new(),
            skip_reasons: Vec::new(),
            timed_out: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScriptMutation {
    pub kind: ScriptMutationKind,
    pub injected_html: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptMutationKind {
    DocumentWrite,
    InnerHtml,
}

impl ScriptMutationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DocumentWrite => "document.write",
            Self::InnerHtml => "innerHTML",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScriptSkipReason {
    pub script_index: usize,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    Stylesheet,
    Image,
    Font,
    Script,
}

impl AssetKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stylesheet => "stylesheet",
            Self::Image => "image",
            Self::Font => "font",
            Self::Script => "script",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetReference {
    pub kind: AssetKind,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAsset {
    pub kind: AssetKind,
    pub source: String,
    pub resolved_url: String,
    pub is_remote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedImage {
    pub source: String,
    pub resolved_url: String,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontSourceKind {
    Url(String),
    Local(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFaceSource {
    pub kind: FontSourceKind,
    pub format_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFaceRule {
    pub font_family: String,
    pub font_weight: u16,
    pub italic: bool,
    pub sources: Vec<FontFaceSource>,
}

#[derive(Debug, Clone)]
pub struct PreparedFont {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub source: String,
    pub resolved_url: String,
    pub post_script_name: String,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub italic_angle: f32,
    pub bbox_left: i16,
    pub bbox_bottom: i16,
    pub bbox_right: i16,
    pub bbox_top: i16,
    pub monospaced: bool,
    pub data: Vec<u8>,
    pub widths: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StylesheetOrigin {
    Inline,
    External(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StylesheetInput {
    pub origin: StylesheetOrigin,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleDeclaration {
    pub property: String,
    pub value: String,
    pub important: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleRule {
    pub selectors: Vec<String>,
    pub declarations: Vec<StyleDeclaration>,
    pub media: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedStylesheet {
    pub origin: StylesheetOrigin,
    pub rules: Vec<StyleRule>,
    pub font_faces: Vec<FontFaceRule>,
    pub parse_issues: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleModel {
    pub stylesheets: Vec<ParsedStylesheet>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    Block,
    Inline,
    Flex,
    Grid,
    None,
}

impl DisplayMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Inline => "inline",
            Self::Flex => "flex",
            Self::Grid => "grid",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionMode {
    Static,
    Relative,
    Absolute,
    Fixed,
}

impl PositionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Relative => "relative",
            Self::Absolute => "absolute",
            Self::Fixed => "fixed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexWrapMode {
    NoWrap,
    Wrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JustifyContent {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignItems {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignContent {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GridTrackSize {
    Fixed(f32),
    Fraction(f32),
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridAutoFlow {
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridLine {
    Auto,
    Line(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageBreak {
    Auto,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakInside {
    Auto,
    Avoid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderCollapseMode {
    Separate,
    Collapse,
}

#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub display: DisplayMode,
    pub position: PositionMode,
    pub font_family: String,
    pub text_color: Color,
    pub background_color: Option<Color>,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub line_height: f32,
    pub break_before: PageBreak,
    pub break_after: PageBreak,
    pub break_inside: BreakInside,
    pub border_collapse: BorderCollapseMode,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrapMode,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub align_content: AlignContent,
    pub align_self: Option<AlignItems>,
    pub row_gap: f32,
    pub column_gap: f32,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Option<f32>,
    pub specified_width: Option<f32>,
    pub specified_height: Option<f32>,
    pub inset_top: Option<f32>,
    pub inset_right: Option<f32>,
    pub inset_bottom: Option<f32>,
    pub inset_left: Option<f32>,
    pub border_top_width: f32,
    pub border_right_width: f32,
    pub border_bottom_width: f32,
    pub border_left_width: f32,
    pub border_top_color: Option<Color>,
    pub border_right_color: Option<Color>,
    pub border_bottom_color: Option<Color>,
    pub border_left_color: Option<Color>,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub margin_left: f32,
    pub padding_top: f32,
    pub padding_right: f32,
    pub padding_bottom: f32,
    pub padding_left: f32,
    pub grid_template_columns: Vec<GridTrackSize>,
    pub grid_template_rows: Vec<GridTrackSize>,
    pub grid_auto_flow: GridAutoFlow,
    pub grid_column_start: GridLine,
    pub grid_column_end: GridLine,
    pub grid_row_start: GridLine,
    pub grid_row_end: GridLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutNodeKind {
    Document,
    Block,
    Inline,
    Text,
    Image,
}

impl LayoutNodeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Block => "block",
            Self::Inline => "inline",
            Self::Text => "text",
            Self::Image => "image",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LayoutNode {
    pub kind: LayoutNodeKind,
    pub name: String,
    pub repeat_on_page_break: bool,
    pub repeat_at_page_end: bool,
    pub text: Option<String>,
    pub asset_url: Option<String>,
    pub table_cell_rowspan: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub style: ComputedStyle,
    pub children: Vec<LayoutNode>,
}

#[derive(Debug, Clone, Copy)]
pub struct LayoutViewport {
    pub page_width: f32,
    pub page_height: f32,
    pub margin: f32,
}

impl Default for LayoutViewport {
    fn default() -> Self {
        Self {
            page_width: 595.0,
            page_height: 842.0,
            margin: 48.0,
        }
    }
}

impl LayoutViewport {
    pub fn content_width(&self) -> f32 {
        (self.page_width - (self.margin * 2.0)).max(0.0)
    }

    pub fn content_height(&self) -> f32 {
        (self.page_height - (self.margin * 2.0)).max(0.0)
    }
}

#[derive(Debug, Clone)]
pub struct LayoutDocument {
    pub viewport: LayoutViewport,
    pub root: LayoutNode,
    pub content_height: f32,
}

#[derive(Debug, Clone)]
pub struct PaginatedPage {
    pub number: usize,
    pub root: LayoutNode,
    pub used_height: f32,
}

#[derive(Debug, Clone)]
pub struct PaginatedDocument {
    pub viewport: LayoutViewport,
    pub pages: Vec<PaginatedPage>,
    pub flow_height: f32,
}

#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub html: String,
    pub base_url: Option<String>,
    pub asset_policy: AssetPolicy,
}

impl RenderRequest {
    pub fn new(html: impl Into<String>) -> Self {
        Self {
            html: html.into(),
            base_url: None,
            asset_policy: AssetPolicy::AllowRemote,
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    pub fn with_asset_policy(mut self, asset_policy: AssetPolicy) -> Self {
        self.asset_policy = asset_policy;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IssueLevel {
    Info,
    Warning,
    Error,
}

impl IssueLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionMode {
    Ready,
    Conditional,
    Blocked,
}

impl ExecutionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Conditional => "conditional",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureKind {
    ExternalCss,
    InlineStyle,
    RemoteImage,
    Svg,
    WebFont,
    PrintMedia,
    Table,
    Flexbox,
    Grid,
    FixedPosition,
    InlineScript,
    ExternalScript,
    Canvas,
    ShadowDom,
    CustomElements,
    DataUri,
}

impl FeatureKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ExternalCss => "external_css",
            Self::InlineStyle => "inline_style",
            Self::RemoteImage => "remote_image",
            Self::Svg => "svg",
            Self::WebFont => "web_font",
            Self::PrintMedia => "print_media",
            Self::Table => "table",
            Self::Flexbox => "flexbox",
            Self::Grid => "grid",
            Self::FixedPosition => "fixed_position",
            Self::InlineScript => "inline_script",
            Self::ExternalScript => "external_script",
            Self::Canvas => "canvas",
            Self::ShadowDom => "shadow_dom",
            Self::CustomElements => "custom_elements",
            Self::DataUri => "data_uri",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedFeature {
    pub kind: FeatureKind,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningIssue {
    pub level: IssueLevel,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct RenderPlan {
    pub execution_mode: ExecutionMode,
    pub detected_features: Vec<DetectedFeature>,
    pub asset_references: Vec<AssetReference>,
    pub issues: Vec<PlanningIssue>,
    pub pipeline: Vec<PipelineStage>,
    pub compatibility: CompatibilitySummary,
}

impl RenderPlan {
    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.level == IssueLevel::Error)
    }
}

// ---------------------------------------------------------------------------
// Compatibility scoring
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportLevel {
    Supported,
    Partial,
    Unsupported,
    Ignored,
}

impl SupportLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Partial => "partial",
            Self::Unsupported => "unsupported",
            Self::Ignored => "ignored",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PropertyObservation {
    pub property: String,
    pub support: SupportLevel,
    pub weight: f32,
}

#[derive(Debug, Clone)]
pub struct CompatibilityRisk {
    pub property: String,
    pub support: SupportLevel,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct CompatibilitySummary {
    pub score: f32,
    pub supported_count: usize,
    pub partial_count: usize,
    pub unsupported_count: usize,
    pub ignored_count: usize,
    pub top_risks: Vec<CompatibilityRisk>,
    pub provisional: bool,
}

impl Default for CompatibilitySummary {
    fn default() -> Self {
        Self {
            score: 1.0,
            supported_count: 0,
            partial_count: 0,
            unsupported_count: 0,
            ignored_count: 0,
            top_risks: Vec::new(),
            provisional: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PreparedDocument {
    pub html: String,
    pub plan: RenderPlan,
    pub stylesheets: Vec<StylesheetInput>,
    pub assets: Vec<ResolvedAsset>,
    pub images: Vec<PreparedImage>,
    pub fonts: Vec<PreparedFont>,
    pub style_model: StyleModel,
}
