//! OpenTrackPlan CLI and library entry points.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
// The first migration still targets September. Only the explicit upgrade
// should use the current specification as its destination.
pub const JANUARY_VERSION: &str = "2026-01";
pub const SEPTEMBER_VERSION: &str = "2026-09";
pub const SPEC_VERSION: &str = "2026-11";

/// Only the plan root selects a profile. A child document must match it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Spec {
    #[default]
    September,
    November,
}

impl Spec {
    pub fn of(config: &serde_json::Value) -> Self {
        if config["opentp"] == SPEC_VERSION {
            Self::November
        } else {
            Self::September
        }
    }

    pub fn version(self) -> &'static str {
        match self {
            Self::September => SEPTEMBER_VERSION,
            Self::November => SPEC_VERSION,
        }
    }
}

pub mod checks;
pub mod cli;
pub mod config;
mod coverage;
pub mod diagnostics;
mod diff;
pub mod generators;
pub mod import;
pub mod inspection;
pub mod matching;
pub mod mcp;
pub mod migrate;
pub mod model;
pub mod parser;
pub mod resolver;
mod revision;
pub mod search;
mod serve;
pub mod snapshot;
pub mod transforms;
pub mod validation;
