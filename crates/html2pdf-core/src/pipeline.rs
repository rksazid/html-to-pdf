use crate::{
    analysis::{self, DocumentAnalysis},
    AssetPolicy, EngineConfig, ExecutionMode, FeatureKind, IssueLevel, PlanningIssue, RenderPlan,
    RenderRequest,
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
    };

    refresh_plan(request, config, &mut plan, analysis.uses_remote_assets);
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
                level: IssueLevel::Error,
                message: "grid layout is outside the initial support envelope".to_string(),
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
                    plan.issues.push(PlanningIssue {
                        level: IssueLevel::Warning,
                        message: "external scripts are not executed in controlled mode".to_string(),
                    });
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
