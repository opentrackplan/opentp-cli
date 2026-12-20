//! Collect the reachable public symbols while rendering the call plan. The
//! encoders return canonical wire keys, independent of tracker placement.
use super::{
    fields::{param_name, scalar_type},
    names::{capitalize, property_access, property_key},
};
use crate::{
    config::plan::Plan,
    generators::{calls::values, records},
    model::{entries, numbers},
};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Default)]
pub(super) struct Types {
    pub names: records::Names,
    pub definitions: Vec<String>,
}

pub(super) struct Field {
    pub ty: String,
    pub expr: String,
}

impl Types {
    pub fn field(
        &mut self,
        plan: &Plan,
        scope: &str,
        def: &Value,
        expr: String,
        optional: bool,
    ) -> Result<Field, String> {
        let array = def["type"] == "array";
        let part = if array { &def["items"] } else { def };
        let object = part["type"] == "object";
        let shared = records::shared(plan, part);
        let mut ty =
            if let Some(id) = shared.filter(|_| object || values(part, &plan.dicts).is_some()) {
                let symbol = records::symbol(id)?;
                if self.names.reserve(&symbol, &format!("type {id}"))? {
                    self.declare(plan, &symbol, part, object)?;
                }
                symbol
            } else if object {
                let symbol = records::symbol(scope)?;
                if self.names.reserve(&symbol, &format!("field {scope}"))? {
                    self.declare(plan, &symbol, part, true)?;
                }
                symbol
            } else {
                scalar_type(part, &plan.dicts)
            };
        let expr = if object {
            let encoded = if array {
                format!("{expr}.map(encode{ty})")
            } else {
                format!("encode{ty}({expr})")
            };
            if optional {
                format!("{expr} == null ? undefined : {encoded}")
            } else {
                encoded
            }
        } else {
            expr
        };
        if array {
            if ty.contains(" | ") {
                ty = format!("({ty})")
            }
            ty.push_str("[]")
        }
        Ok(Field { ty, expr })
    }
    fn declare(
        &mut self,
        plan: &Plan,
        name: &str,
        def: &Value,
        object: bool,
    ) -> Result<(), String> {
        if !object {
            self.definitions.push(format!(
                "export type {name} = {};\n",
                scalar_type(def, &plan.dicts)
            ));
            return Ok(());
        }
        let mut params = vec![];
        let mut enc = vec![];
        let mut names = BTreeMap::new();
        for (key, child) in entries(&def["properties"]) {
            let prop = property_key(key, true);
            if let Some(v) = child.get("value") {
                enc.push(format!("    {prop}: {},", numbers::literal(v)));
                continue;
            }
            let param = param_name(key, child);
            if let Some(other) = names.insert(param.clone(), key) {
                return Err(format!(
                    "Properties '{other}' and '{key}' of '{name}' both use '{param}'"
                ));
            }
            let optional = child["required"] != true;
            let f = self.field(
                plan,
                &format!("{name}.{}", capitalize(&param)),
                child,
                format!("input{}", property_access(&param)),
                optional,
            )?;
            params.push(super::fields::member(&param, child, !optional, &f.ty));
            enc.push(format!("    {prop}: {},", f.expr));
        }
        let input = if params.is_empty() { "_input" } else { "input" };
        let ty = if params.is_empty() {
            "Record<string, never>".into()
        } else {
            format!("{{\n{}\n}}", params.join("\n"))
        };
        self.definitions.push(format!("export type {name} = {ty};\n\nfunction encode{name}({input}: {name}): Record<string, unknown> {{\n  return compact({{\n{}\n  }}) ?? {{}};\n}}\n",enc.join("\n")));
        Ok(())
    }
}
