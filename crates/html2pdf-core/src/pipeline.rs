use crate::{
    analysis::{self, DocumentAnalysis},
    AssetPolicy, CompatibilityRisk, CompatibilitySummary, EngineConfig, ExecutionMode, FeatureKind,
    IssueLevel, PlanningIssue, RenderPlan, RenderRequest, SupportLevel,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelineStage {
    InputLoading,
    AssetResolution,
    HtmlParsing,
    CssParsing,
    ScriptExecution,
    StyleComputation,
    FormattingTree,
    Layout,
    Pagination,
    PaintList,
    PdfEmission,
}

impl PipelineStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InputLoading => "input_loading",
            Self::AssetResolution => "asset_resolution",
            Self::HtmlParsing => "html_parsing",
            Self::CssParsing => "css_parsing",
            Self::ScriptExecution => "script_execution",
            Self::StyleComputation => "style_computation",
            Self::FormattingTree => "formatting_tree",
            Self::Layout => "layout",
            Self::Pagination => "pagination",
            Self::PaintList => "paint_list",
            Self::PdfEmission => "pdf_emission",
        }
    }
}

pub fn build_plan(request: &RenderRequest, config: &EngineConfig) -> RenderPlan {
    let analysis = analysis::analyze_html(&request.html);
    build_plan_from_analysis(request, config, &analysis)
}

pub fn build_plan_from_analysis(
    request: &RenderRequest,
    config: &EngineConfig,
    analysis: &DocumentAnalysis,
) -> RenderPlan {
    let mut plan = RenderPlan {
        execution_mode: ExecutionMode::Ready,
        detected_features: analysis.detected_features.clone(),
        asset_references: analysis.asset_references.clone(),
        issues: Vec::new(),
        pipeline: default_pipeline(),
        compatibility: CompatibilitySummary::default(),
    };

    refresh_plan(request, config, &mut plan, analysis.uses_remote_assets);
    plan.compatibility = compute_provisional_compatibility(&plan);
    plan
}

pub fn reclassify_plan(
    request: &RenderRequest,
    config: &EngineConfig,
    plan: &mut RenderPlan,
    uses_remote_assets: bool,
) {
    plan.pipeline = default_pipeline();
    refresh_plan(request, config, plan, uses_remote_assets);
}

pub fn recompute_execution_mode(plan: &mut RenderPlan) {
    plan.execution_mode = if plan
        .issues
        .iter()
        .any(|issue| issue.level == IssueLevel::Error)
    {
        ExecutionMode::Blocked
    } else if plan
        .issues
        .iter()
        .any(|issue| issue.level == IssueLevel::Warning)
    {
        ExecutionMode::Conditional
    } else {
        ExecutionMode::Ready
    };
}

fn refresh_plan(
    request: &RenderRequest,
    config: &EngineConfig,
    plan: &mut RenderPlan,
    uses_remote_assets: bool,
) {
    plan.issues.clear();

    if uses_remote_assets {
        match request.asset_policy {
            AssetPolicy::LocalOnly => plan.issues.push(PlanningIssue {
                level: IssueLevel::Error,
                message:
                    "input requests remote assets while the render request only allows local assets"
                        .to_string(),
            }),
            AssetPolicy::AllowRemote => {}
        }
        if !config.allow_remote_assets {
            plan.issues.push(PlanningIssue {
                level: IssueLevel::Error,
                message: "remote assets are disabled by engine policy".to_string(),
            });
        }
    }

    for feature in &plan.detected_features {
        match feature.kind {
            FeatureKind::WebFont => plan.issues.push(PlanningIssue {
                level: IssueLevel::Warning,
                message:
                    "custom web font support depends on loading supported embeddable font sources during prepare"
                        .to_string(),
            }),
            FeatureKind::Grid => plan.issues.push(PlanningIssue {
                level: IssueLevel::Warning,
                message: "grid layout is partially supported; complex grid features may degrade"
                    .to_string(),
            }),
            FeatureKind::InlineScript => {
                if config.allow_scripts {
                    plan.issues.push(PlanningIssue {
                        level: IssueLevel::Warning,
                        message: "scripts run in controlled mode with execution limits".to_string(),
                    });
                } else {
                    plan.issues.push(PlanningIssue {
                        level: IssueLevel::Error,
                        message: "scripts are disabled by engine policy".to_string(),
                    });
                }
            }
            FeatureKind::ExternalScript => {
                if config.allow_scripts {
                    if config.allow_external_scripts {
                        plan.issues.push(PlanningIssue {
                            level: IssueLevel::Warning,
                            message: "external scripts run only in controlled local-file mode with execution limits".to_string(),
                        });
                    } else {
                        plan.issues.push(PlanningIssue {
                            level: IssueLevel::Warning,
                            message: "external scripts are skipped unless allow_external_scripts is enabled".to_string(),
                        });
                    }
                } else {
                    plan.issues.push(PlanningIssue {
                        level: IssueLevel::Error,
                        message: "scripts are disabled by engine policy".to_string(),
                    });
                }
            }
            FeatureKind::Canvas => plan.issues.push(PlanningIssue {
                level: IssueLevel::Error,
                message: "canvas rendering is outside the current project scope".to_string(),
            }),
            FeatureKind::ShadowDom => plan.issues.push(PlanningIssue {
                level: IssueLevel::Error,
                message: "Shadow DOM support is outside the current project scope".to_string(),
            }),
            FeatureKind::CustomElements => plan.issues.push(PlanningIssue {
                level: IssueLevel::Error,
                message: "custom elements are outside the current project scope".to_string(),
            }),
            _ => {}
        }
    }

    recompute_execution_mode(plan);

    if plan.detected_features.iter().any(|feature| {
        matches!(
            feature.kind,
            FeatureKind::InlineScript | FeatureKind::ExternalScript
        )
    }) {
        plan.pipeline.insert(4, PipelineStage::ScriptExecution);
    }
}

fn default_pipeline() -> Vec<PipelineStage> {
    vec![
        PipelineStage::InputLoading,
        PipelineStage::AssetResolution,
        PipelineStage::HtmlParsing,
        PipelineStage::CssParsing,
        PipelineStage::StyleComputation,
        PipelineStage::FormattingTree,
        PipelineStage::Layout,
        PipelineStage::Pagination,
        PipelineStage::PaintList,
        PipelineStage::PdfEmission,
    ]
}

// ---------------------------------------------------------------------------
// Compatibility scoring
// ---------------------------------------------------------------------------

/// Compute a provisional compatibility score from detected features only.
/// This score is available at inspect time before external assets are loaded.
fn compute_provisional_compatibility(plan: &RenderPlan) -> CompatibilitySummary {
    let mut observations = Vec::new();

    for feature in &plan.detected_features {
        let (support, weight, reason) = feature_support(feature.kind);
        observations.push((feature.kind.as_str().to_string(), support, weight, reason));
    }

    build_summary(&observations, true)
}

/// Upgrade compatibility score after external stylesheets are resolved and
/// parsed. Called from the resolver/prepare layer.
pub fn upgrade_compatibility_from_stylesheets(
    plan: &mut RenderPlan,
    stylesheet_features: &[FeatureKind],
) {
    let mut observations = Vec::new();

    for feature in &plan.detected_features {
        let (support, weight, reason) = feature_support(feature.kind);
        observations.push((feature.kind.as_str().to_string(), support, weight, reason));
    }

    for &kind in stylesheet_features {
        if plan.detected_features.iter().any(|f| f.kind == kind) {
            continue;
        }
        let (support, weight, reason) = feature_support(kind);
        observations.push((kind.as_str().to_string(), support, weight, reason));
    }

    plan.compatibility = build_summary(&observations, false);
}

fn feature_support(kind: FeatureKind) -> (SupportLevel, f32, &'static str) {
    match kind {
        // Fully supported features
        FeatureKind::ExternalCss => (SupportLevel::Supported, 0.1, "external CSS is fully supported"),
        FeatureKind::InlineStyle => (SupportLevel::Supported, 0.05, "inline styles are fully supported"),
        FeatureKind::RemoteImage => (SupportLevel::Supported, 0.1, "remote images are supported with policy gate"),
        FeatureKind::Svg => (SupportLevel::Supported, 0.1, "inline SVG is rasterized and supported"),
        FeatureKind::PrintMedia => (SupportLevel::Supported, 0.05, "@media print is supported"),
        FeatureKind::DataUri => (SupportLevel::Supported, 0.05, "data URIs are supported"),

        // Partially supported features
        FeatureKind::Table => (SupportLevel::Partial, 0.3, "tables supported; complex rowspan/colspan fragmentation may degrade"),
        FeatureKind::Flexbox => (SupportLevel::Partial, 0.2, "flex layout supported for row/column; wrapping is basic"),
        FeatureKind::WebFont => (SupportLevel::Partial, 0.2, "TrueType and WOFF supported; WOFF2 requires external tooling"),
        FeatureKind::FixedPosition => (SupportLevel::Partial, 0.15, "fixed positioning works for page overlays; stacking may differ"),

        // Unsupported features
        FeatureKind::Grid => (SupportLevel::Partial, 0.3, "grid layout supported for fixed/fr/auto tracks; complex features may degrade"),
        FeatureKind::InlineScript => (SupportLevel::Unsupported, 0.5, "scripts require engine policy opt-in"),
        FeatureKind::ExternalScript => (SupportLevel::Unsupported, 0.5, "external scripts require engine policy opt-in"),
        FeatureKind::Canvas => (SupportLevel::Unsupported, 0.5, "canvas rendering is out of scope"),
        FeatureKind::ShadowDom => (SupportLevel::Unsupported, 0.5, "Shadow DOM is out of scope"),
        FeatureKind::CustomElements => (SupportLevel::Unsupported, 0.4, "custom elements are out of scope"),
    }
}

fn build_summary(
    observations: &[(String, SupportLevel, f32, &str)],
    provisional: bool,
) -> CompatibilitySummary {
    let mut supported = 0usize;
    let mut partial = 0usize;
    let mut unsupported = 0usize;
    let mut ignored = 0usize;
    let mut total_weight = 0.0f32;
    let mut penalty = 0.0f32;
    let mut risks: Vec<CompatibilityRisk> = Vec::new();

    for (property, support, weight, reason) in observations {
        total_weight += weight;
        match support {
            SupportLevel::Supported => supported += 1,
            SupportLevel::Partial => {
                partial += 1;
                penalty += weight * 0.3;
                risks.push(CompatibilityRisk {
                    property: property.clone(),
                    support: *support,
                    reason: reason.to_string(),
                });
            }
            SupportLevel::Unsupported => {
                unsupported += 1;
                penalty += *weight;
                risks.push(CompatibilityRisk {
                    property: property.clone(),
                    support: *support,
                    reason: reason.to_string(),
                });
            }
            SupportLevel::Ignored => ignored += 1,
        }
    }

    let score = if total_weight > 0.0 {
        (1.0 - (penalty / total_weight).min(1.0)).max(0.0)
    } else {
        1.0
    };

    risks.sort_by(|a, b| {
        let a_severity = match a.support {
            SupportLevel::Unsupported => 0,
            SupportLevel::Partial => 1,
            _ => 2,
        };
        let b_severity = match b.support {
            SupportLevel::Unsupported => 0,
            SupportLevel::Partial => 1,
            _ => 2,
        };
        a_severity.cmp(&b_severity)
    });
    risks.truncate(3);

    CompatibilitySummary {
        score,
        supported_count: supported,
        partial_count: partial,
        unsupported_count: unsupported,
        ignored_count: ignored,
        top_risks: risks,
        provisional,
    }
}
