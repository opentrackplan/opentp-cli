//! OpenTrackPlan CLI and library entry points.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SPEC_VERSION: &str = "2026-09";
pub const PREVIOUS_SPEC_VERSION: &str = "2026-01";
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
