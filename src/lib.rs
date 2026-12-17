//! OpenTrackPlan CLI and library entry points.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SPEC_VERSION: &str = "2026-09";
pub const PREVIOUS_SPEC_VERSION: &str = "2026-01";
pub const DRAFT_SPEC_VERSION: &str = "2026-12";

/// Only the plan root selects a profile. A child document must match it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Spec {
    #[default]
    September,
    December,
}

impl Spec {
    pub fn of(config: &serde_json::Value) -> Self {
        if config["opentp"] == DRAFT_SPEC_VERSION {
            Self::December
        } else {
            Self::September
        }
    }

    pub fn version(self) -> &'static str {
        match self {
            Self::September => SPEC_VERSION,
            Self::December => DRAFT_SPEC_VERSION,
        }
    }
}

pub mod checks;
pub mod cli;
pub mod config;
pub mod diagnostics;
pub mod generators;
pub mod import;
pub mod mcp;
pub mod migrate;
pub mod model;
pub mod parser;
pub mod resolver;
pub mod search;
pub mod transforms;
pub mod validation;
