//! OpenTrackPlan CLI and library entry points.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
// The first migration still targets September. Only the explicit upgrade
// should use the current specification as its destination.
pub const JANUARY_VERSION: &str = "2026-01";
pub const SEPTEMBER_VERSION: &str = "2026-09";
pub const NOVEMBER_VERSION: &str = "2026-11";
pub const SPEC_VERSION: &str = "2026-12";

/// Only the plan root selects a profile. A child document must match it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Spec {
    #[default]
    September,
    November,
    December,
}

impl Spec {
    pub fn of(config: &serde_json::Value) -> Self {
        if config["opentp"] == SPEC_VERSION {
            Self::December
        } else if config["opentp"] == NOVEMBER_VERSION {
            Self::November
        } else {
            Self::September
        }
    }

    pub fn version(self) -> &'static str {
        match self {
            Self::September => SEPTEMBER_VERSION,
            Self::November => NOVEMBER_VERSION,
            Self::December => SPEC_VERSION,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod bundle;
pub mod checks;
#[cfg(not(target_arch = "wasm32"))]
pub mod cli;
pub mod config;
#[cfg(not(target_arch = "wasm32"))]
mod coverage;
pub mod diagnostics;
#[cfg(not(target_arch = "wasm32"))]
mod diff;
#[cfg(not(target_arch = "wasm32"))]
pub mod generators;
#[cfg(not(target_arch = "wasm32"))]
pub mod import;
pub mod inspection;
#[cfg(not(target_arch = "wasm32"))]
mod locations;
pub mod matching;
#[cfg(not(target_arch = "wasm32"))]
pub mod mcp;
#[cfg(not(target_arch = "wasm32"))]
pub mod migrate;
pub mod model;
pub mod parser;
#[cfg(feature = "wasm")]
pub mod portable;
pub mod resolver;
#[cfg(not(target_arch = "wasm32"))]
mod revision;
pub mod search;
#[cfg(not(target_arch = "wasm32"))]
mod serve;
pub mod snapshot;
pub mod transforms;
#[cfg(not(target_arch = "wasm32"))]
mod type_info;
pub mod validation;
