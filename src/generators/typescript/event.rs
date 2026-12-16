use super::{
    Module, Rendered,
    fields::{convert, event_doc, member, param_name},
    names::{capitalize, constant_key},
    tree::Tree,
};
use crate::{
    model::{Event, entries, strings, text},
    validation::fields::presence,
};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn column_name(column: &str) -> Option<&'static str> {
    match column {
        "se_category" => Some("category"),
        "se_action" => Some("action"),
        "se_label" => Some("label"),
        "se_property" => Some("property"),
        "se_value" => Some("value"),
        _ => None,
    }
}
impl Module<'_> {
    pub(super) fn render_event<'e>(
        &self,
        event: &'e Event,
        eff: &Value,
        name: &str,
    ) -> Result<Rendered<'e>, String> {
        let ctx = self.context;
        let binding = self.binding;
        let key = &event.key;
        let at = format!("Event '{key}' on target {}", self.target);
        let placed = &binding["events"][key];
        let deprecated = eff["current"]
            .as_str()
            .is_some_and(|k| eff["versions"][k]["deprecated"] == true);
        let mut params = vec![];
        let mut names = HashMap::new();
        let mut data = Tree::default();
        let mut contexts: IndexMap<&str, Tree> = IndexMap::new();
        let mut columns = IndexMap::new();
        let mut present = HashSet::new();
        let mut uses_app = false;
        let mut optional = true;
        for (field, def) in entries(&eff["fields"]) {
            let entry = placed
                .get(field)
                .or_else(|| binding["fields"].get(field))
                .ok_or_else(|| format!("{at}: field '{field}' has no tracker path"))?;
            if entry["setBy"] == "tracker" {
                continue;
            }
            let path: Vec<_> = strings(&entry["segments"]).collect();
            let root = path.first().copied().unwrap_or_default();
            let second = path.get(1).copied().unwrap_or("undefined");
            let required = def["required"] == true
                || presence(def, !deprecated).is_some()
                || (self.structured
                    && root == "atomic"
                    && matches!(second, "se_category" | "se_action"));
            let expr = if entry["setBy"] == "app" {
                let Some(app) = self.app.get(field.as_str()) else {
                    continue;
                };
                uses_app = true;
                format!("app.{app}")
            } else if let Some(value) = def.get("value") {
                crate::model::numbers::literal(value)
            } else {
                let param = param_name(field, def);
                if let Some(other) = names.insert(param.clone(), field) {
                    return Err(format!(
                        "Event '{key}': fields '{other}' and '{field}' are both the param '{param}'"
                    ));
                }
                optional &= !required;
                params.push(member(&param, def, required, ctx));
                format!("params.{param}")
            };
            if self.generic {
                data.place(&path, expr, &at)?;
                continue;
            }
            match root {
                "atomic" => {
                    let Some(column) = column_name(second).filter(|_| self.structured) else {
                        return Err(format!(
                            "{at}: field '{field}' travels in atomic.{second}, which a tracking call cannot set per event (mark it setBy in the tracker binding of opentp.cli.yaml)"
                        ));
                    };
                    if required {
                        present.insert(second);
                    }
                    columns.insert(
                        column,
                        convert(expr, def, column == "value", &ctx.plan.dicts)?,
                    );
                }
                "contexts" => contexts.entry(second).or_default().place(
                    path.get(2..).unwrap_or_default(),
                    expr,
                    &at,
                )?,
                "event" => {
                    if self.structured {
                        return Err(format!(
                            "{at}: field '{field}' travels in event.*, which structured events (tracker.structured) do not have"
                        ));
                    }
                    data.place(&path[1..], expr, &at)?
                }
                _ => {
                    return Err(format!(
                        "{at}: field '{field}' has an unknown Snowplow path '{}'",
                        text(&entry["path"])
                    ));
                }
            }
        }
        if self.structured {
            let missing: Vec<_> = ["se_category", "se_action"]
                .into_iter()
                .filter(|col| !present.contains(col))
                .map(|col| format!("atomic.{col}"))
                .collect();
            if !missing.is_empty() {
                return Err(format!(
                    "{at}: a structured Snowplow event (tracker.structured) needs a field always sent to {}",
                    missing.join(" and ")
                ));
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
