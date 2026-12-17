//! MCP tool groups stay fixed for the lifetime of the stdio transport.
use super::Groups;
use crate::{
    cli::Options,
    config::{self, application, files, plan::Plan, settings},
    diagnostics::Log,
    parser::Document,
    snapshot::{Store, load, quiet},
};
use serde_json::Value;
use std::path::Path;

fn initial(root: &Path, pinned: Option<&str>, log: Log) -> Result<Document, String> {
    // A missing plan is a startup error. An existing, broken plan must be
    // repairable without restarting the server. Still validate tool settings.
    if config::find(root).is_none() {
        return config::load(root, pinned, log);
    }
    Ok(load(root, pinned, quiet()).unwrap_or(Document {
        value: Value::Null,
        merges: vec![],
        root: None,
    }))
}

impl Store {
    pub fn start(options: &Options, log: Log) -> Result<(Self, Groups), String> {
        let root = files::absolute(&options.root);
        let project = application::project_using(
            &root,
            options.cli_config.as_deref(),
            None,
            log,
            initial,
            false,
        )?;
        let cfg = &project.settings;
        let groups = Groups::new(settings::groups(&cfg.value));
        let mut store = Self::new(options);
        if project.doc.value.is_object() {
            let plan = Plan::from_project(project)?;
            if let Err(e) = store.install(plan) {
                log.warn(format!(
                    "The plan cannot be loaded; every tool reports it until it is fixed: {e}"
                ));
            }
        }
        if let Some(snap) = store.installed() {
            log.debug(format!("Plan loaded events={}", snap.plan.events.len()));
        } else if let Err(e) = store.current() {
            log.warn(format!(
                "The plan cannot be loaded; every tool reports it until it is fixed: {e}"
            ))
        }
        Ok((store, groups))
    }
}
