//! Keep source paths and nested fields available in the local reference.
//! The HTTP view never forwards extension data, bound check inputs or PII.
use super::http::{Query, Result};
use crate::{
    checks::Checks,
    config::plan::Plan,
    generators::example::candidate,
    inspection::protected,
    model::{Event, array, entries, text},
    resolver::{Shape, origin},
    snapshot::Snapshot,
    type_info,
};
use serde_json::{Value, json};

pub(super) struct Project<'a> {
    plan: &'a Plan,
    event: &'a Event,
    checks: Checks<'a>,
}
impl<'a> Project<'a> {
    pub fn new(plan: &'a Plan, event: &'a Event) -> Self {
        Self {
            plan,
            event,
            checks: Checks::new(
                &plan.spec()["checks"],
                &plan.settings["checks"]["bindings"],
                false,
            ),
        }
    }
    pub fn sample(&self, field: &Value) -> Option<Value> {
        candidate(field, self.plan, &self.checks)
    }

    pub fn field(&self, shape: &Shape<'_>, name: &str, def: &Value) -> Value {
        let p = self.plan;
        let mut row = json!({});
        let mut children = Vec::new();
        let hidden = protected(def);
        let mut count = 0;
        type_info::children(def, &mut vec![], &mut |field, path| {
            count += 1;
            // Keep the response and DOM bounded on very wide objects.
            if count > 501 {
                return;
            }
            let mut origins = json!({});
            let mut constraints = json!({});
            for (k, v) in entries(field) {
                if k.starts_with("x-")
                    || matches!(
                        k.as_str(),
                        "properties"
                            | "fragments"
                            | "items"
                            | "typeLimits"
                            | "typeParents"
                            | "titleFrom"
                            | "policy"
                            | "pii"
                    )
                {
                    continue;
                }
                if hidden
                    && !matches!(
                        k.as_str(),
                        "type" | "typeId" | "title" | "description" | "required"
                    )
                {
                    continue;
                }
                if k == "typeId" {
                    continue;
                }
                let keyword = if k == "dict" { "enum" } else { k };
                origins[keyword] = json!(origin::nested(p, self.event, shape, name, path, keyword));
                match k.as_str() {
                    "required" | "type" | "typeId" | "title" | "description" | "example" => (),
                    "dict" => {
                        if let Some(values) = p.dicts.get(text(v)) {
                            if values.len() <= 12 {
                                constraints["enum"] = json!(values)
                            } else {
                                constraints["enumCount"] = json!(values.len())
                            }
                        }
                    }
                    "enum" if array(v).len() > 128 => {
                        constraints["enumCount"] = json!(array(v).len())
                    }
                    "checks" => {
                        constraints[k] = json!(
                            entries(v)
                                .filter_map(|(id, enabled)| (enabled != false).then_some(id))
                                .collect::<Vec<_>>()
                        )
                    }
                    _ => constraints[k] = v.clone(),
                }
            }
            let required = if path.is_empty() {
                shape.required(field)
            } else {
                field["required"] == true || field.get("value").is_some()
            };
            let mut out = json!({
                "name":path.last().map(String::as_str).unwrap_or(name),
                "type":field["type"],"title":field["title"],"description":field["description"],"typeId":field["typeId"],
                "required":required,"protected":hidden,"origins":origins,"constraints":constraints,
                "example":(!hidden).then_some(&field["example"]),"dictionary":null,
            });
            if path.is_empty() {
                row = out;
            } else {
                out["path"] = json!(path);
                children.push(out);
            }
        });
        row["nested"] = Value::Array(children);
        if count > 501 {
            row["omitted"] = json!(count - 501);
        }
        row
    }
}

fn hide_bindings(def: &mut Value) {
    if let Some(checks) = def.get_mut("checks") {
        *checks = json!(
            entries(checks)
                .filter_map(|(id, v)| (v != false).then_some(id))
                .collect::<Vec<_>>()
        );
    }
    if let Some(item) = def.get_mut("items") {
        hide_bindings(item)
    }
    for k in ["properties", "fragments"] {
        if let Some(children) = def.get_mut(k).and_then(Value::as_object_mut) {
            for child in children.values_mut() {
                hide_bindings(child);
            }
        }
    }
}

pub(super) fn detail(s: &Snapshot, q: &Query) -> Result<Value> {
    if s.plan.profile() != crate::Spec::December {
        return Err((404, "This plan has no named types"));
    }
    if q.keys().any(|k| {
        !matches!(
            k.as_str(),
            "id" | "generation" | "section" | "cursor" | "limit"
        )
    }) {
        return Err((400, "Unknown type option"));
    }
    let id = q.get("id").ok_or((400, "Specify a type"))?;
    if !s.plan.types.declarations.contains_key(id) {
        return Err((404, "Unknown type"));
    }
    let mut args = json!({"id":id});
    for k in ["section", "cursor"] {
        if let Some(v) = q.get(k) {
            args[k] = json!(v);
        }
    }
    if let Some(limit) = q.get("limit") {
        args["limit"] = json!(
            limit
                .parse::<usize>()
                .map_err(|_| (400, "Invalid type page size"))?
        );
    }
    let mut out = type_info::detail(s, &args).map_err(|e| {
        if e.contains("exceeds") {
            (
                422,
                "Type entry too large. Inspect the declaration locally.",
            )
        } else {
            (400, "Invalid type request. Restart from the first page.")
        }
    })?;
    for k in ["effective", "declaration"] {
        hide_bindings(&mut out[k]);
        if let Some(rows) = out.get_mut("members").and_then(Value::as_array_mut) {
            for member in rows {
                if let Some(field) = member.get_mut(k) {
                    hide_bindings(field)
                }
            }
        }
    }
    Ok(out)
}
