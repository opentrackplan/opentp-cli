use super::{
    Module, Rendered,
    fields::{event_doc, member, param_name},
    names::{capitalize, constant_key},
    tree::Tree,
};
use crate::{
    generators::calls::{Cast, Destination, Method, Source},
    model::numbers,
};
use indexmap::IndexMap;
use serde_json::json;
use std::collections::HashMap;

impl Module<'_> {
    pub(super) fn render_event<'e>(
        &self,
        method: &Method<'e>,
        name: &str,
    ) -> Result<Rendered<'e>, String> {
        let ctx = self.context;
        let event = method.event;
        let key = &event.key;
        let at = format!("Event '{key}' on target {}", self.target);
        let mut params = vec![];
        let mut names = HashMap::new();
        let mut data = Tree::default();
        let mut contexts: IndexMap<&str, Tree> = IndexMap::new();
        let mut columns = IndexMap::new();
        let mut uses_app = false;
        let mut optional = true;
        for placement in &method.fields {
            let field = placement.key;
            let def = &placement.def;
            let required = placement.required;
            let expr = match &placement.source {
                Source::App => {
                    uses_app = true;
                    format!("app.{}", self.app[field])
                }
                Source::Fixed(value) => numbers::literal(value),
                Source::Param => {
                    let param = param_name(field, def);
                    if let Some(other) = names.insert(param.clone(), field) {
                        return Err(format!(
                            "Event '{key}': fields '{other}' and '{field}' are both the param '{param}'"
                        ));
                    }
                    optional &= !required;
                    params.push(member(&param, def, required, ctx));
                    format!("params.{param}")
                }
            };
            match &placement.dest {
                Destination::Data(path) => data.place(path, expr, &at)?,
                Destination::Entity(alias, path) => {
                    contexts.entry(alias).or_default().place(path, expr, &at)?
                }
                Destination::Column(column) => {
                    let converted = match placement.cast {
                        Cast::Identity => expr,
                        _ if matches!(placement.source, Source::Fixed(_)) => expr,
                        cast => {
                            let name = if cast == Cast::Number {
                                "Number"
                            } else {
                                "String"
                            };
                            if required {
                                format!("{name}({expr})")
                            } else {
                                format!("{expr} === undefined ? undefined : {name}({expr})")
                            }
                        }
                    };
                    columns.insert(column, converted);
                }
            }
        }
        let name = capitalize(name);
        let function = format!("track{name}");
        let mut signature = "tracker: Tracker".to_owned();
        let mut code = String::new();
        let params = if params.is_empty() {
            None
        } else {
            let ty = format!("{name}Params");
            code.push_str(&format!(
                "export type {ty} = {{\n{}\n}};\n\n",
                params.join("\n")
            ));
            signature.push_str(&format!(", params: {ty}"));
            if optional {
                signature.push_str(" = {}")
            }
            Some(ty)
        };
        if uses_app {
            signature.push_str(", app: AppFields = {}")
        }
        let context_arg = if contexts.is_empty() {
            "[]".into()
        } else {
            let lines = contexts
                .iter()
                .map(|(alias, tree)| {
                    format!(
                        "    {{ schema: CONTEXTS{}, data: {} }},",
                        constant_key(alias),
                        tree.render("    ")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("[\n{lines}\n  ]")
        };
        let call = if self.generic {
            format!(
                "  tracker.send({}, compact({}) ?? {{}});",
                json!(key),
                data.render("  ")
            )
        } else if self.structured {
            let members = columns
                .into_iter()
                .map(|(prop, value)| format!("    {prop}: {value},"))
                .collect::<Vec<_>>()
                .join("\n");
            format!("  tracker.trackStructEvent(structured({{\n{members}\n  }}, {context_arg}));")
        } else {
            format!(
                "  tracker.trackSelfDescribingEvent(selfDescribing({}, {context_arg}));",
                data.render("  ")
            )
        };
        code.push_str(&event_doc(event, ctx, ""));
        code.push_str(&format!(
            "export function {function}({signature}): void {{\n{call}\n}}\n"
        ));
        Ok(Rendered {
            event,
            function,
            params,
            optional,
            uses_app,
            contexts: !contexts.is_empty(),
            code,
        })
    }
}
