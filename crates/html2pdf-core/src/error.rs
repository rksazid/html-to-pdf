use std::error::Error;
use std::fmt::{Display, Formatter};

use crate::RenderPlan;

pub type Result<T> = std::result::Result<T, RenderError>;

#[derive(Debug, Clone)]
pub enum RenderError {
    InvalidBaseUrl(String),
    AssetResolution { asset: String, reason: String },
    ResourceLoad { url: String, reason: String },
    PlanningBlocked(RenderPlan),
    RenderingUnavailable(RenderPlan),
}

impl Display for RenderError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBaseUrl(value) => write!(f, "invalid base URL: {value}"),
            Self::AssetResolution { asset, reason } => {
                write!(f, "failed to resolve asset {asset}: {reason}")
            }
            Self::ResourceLoad { url, reason } => {
                write!(f, "failed to load resource {url}: {reason}")
            }
            Self::PlanningBlocked(plan) => {
                write!(
                    f,
                    "rendering blocked for mode {}",
                    plan.execution_mode.as_str()
                )
            }
            Self::RenderingUnavailable(plan) => {
                write!(
                    f,
                    "rendering pipeline not implemented for mode {}",
                    plan.execution_mode.as_str()
                )
            }
        }
    }
}

impl Error for RenderError {}
