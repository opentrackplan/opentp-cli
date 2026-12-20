//! Read-only MCP tools and stdio JSON-RPC transport.
mod store;
pub use crate::snapshot::{Snapshot, Store};

#[derive(Clone, Copy, Debug, Default)]
pub struct Groups {
    pub describe: bool,
    pub search: bool,
    pub validate: bool,
    pub generate: bool,
}
impl Groups {
    pub fn new<'a>(list: impl IntoIterator<Item = &'a str>) -> Self {
        let mut groups = Self::default();
        for name in list {
            match name {
                "describe" => groups.describe = true,
                "search" => groups.search = true,
                "validate" => groups.validate = true,
                "generate" => groups.generate = true,
                _ => (),
            }
        }
        groups
    }
    pub fn all() -> Self {
        Self::new(crate::config::settings::GROUPS)
    }
}
mod generate;
mod inspect;
mod preview;
mod suggest;
mod validate;
use crate::model::js_order;
use serde_json::Value;

pub const MAX_BYTES: usize = 256 * 1024;
impl Snapshot {
    pub fn call(&self, groups: Groups, name: &str, args: &Value) -> Result<Value, String> {
        let mut result = match name {
            "describe_plan" if groups.describe => inspect::describe(self, groups),
            "get_event" if groups.describe => inspect::event(self, args)?,
            "list_dictionaries"
                if groups.describe && self.plan.profile() != crate::Spec::December =>
            {
                inspect::dictionaries(self)
            }
            "get_dictionary" if groups.describe && self.plan.profile() != crate::Spec::December => {
                inspect::dictionary(self, args)?
            }
            "list_types" if groups.describe && self.plan.profile() == crate::Spec::December => {
                crate::type_info::list(self, args)?
            }
            "get_type" if groups.describe && self.plan.profile() == crate::Spec::December => {
                crate::type_info::detail(self, args)?
            }
            "suggest_event" if groups.describe => suggest::suggest(self, &args["taxonomy"])?,
            "search_events" if groups.search => inspect::search(self, args)?,
            "validate_event_draft" if groups.validate => validate::event(self, args)?,
            "preview_import" if groups.validate => preview::review(self, args)?,
            "validate_plan" if groups.validate => validate::plan(self, args)?,
            "generate" if groups.generate => generate::generate(self, args)?,
            _ => return Err(format!("Tool {name} not found")),
        };
        js_order(&mut result);
        Ok(result)
    }
}
mod catalog;
mod protocol;
pub use protocol::Server;

pub fn run(options: &crate::cli::Options, log: crate::diagnostics::Log) -> Result<u8, String> {
    use std::io;
    let (store, groups) = Store::start(options, log)?;
    let mut server = Server::new(store, groups);
    let root = crate::config::files::absolute(&options.root);
    log.info(format!(
        "OpenTrackPlan MCP server ready on stdio root={}",
        crate::config::files::quoted(&root)
    ));
    server
        .serve_with_disconnect(
            io::stdin().lock(),
            io::BufWriter::new(io::stdout().lock()),
            log,
            crate::diagnostics::closed_pipe,
        )
        .map_err(|e| e.to_string())?;
    Ok(0)
}
