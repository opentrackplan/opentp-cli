//! Public identity is nominal. Only changes visible in the client or its
//! encoder require a separate shape. Presence at a use wraps the same type.
use super::names::{capitalize, stem};
use crate::{config::plan::Plan, model::entries};
use serde_json::Value;
use std::collections::BTreeMap;

fn same(a: &Value, b: &Value, child: bool) -> bool {
    if ["type", "typeId", "dict", "enum", "value"]
        .iter()
        .any(|k| a[*k] != b[*k])
        || child && ((a["required"] == true) != (b["required"] == true) || a["name"] != b["name"])
    {
        return false;
    }
    if a["type"] == "array" {
        return same(&a["items"], &b["items"], false);
    }
    if a["type"] != "object" {
        return true;
    }
    let left = &a["properties"];
    let right = &b["properties"];
    entries(left).count() == entries(right).count()
        && entries(left).all(|(k, f)| right.get(k).is_some_and(|other| same(f, other, true)))
}

pub(super) fn shared<'a>(plan: &Plan, def: &'a Value) -> Option<&'a str> {
    let id = def["typeId"].as_str()?;
    let original = &plan.types.declarations.get(id)?.field;
    same(def, original, false).then_some(id)
}

pub(super) fn symbol(id: &str) -> Result<String, String> {
    let mut name = capitalize(&stem(id).ok_or_else(|| format!("Type '{id}' has no usable name"))?);
    if matches!(
        name.as_str(),
        "String"
            | "Double"
            | "Int64"
            | "Long"
            | "Boolean"
            | "Bool"
            | "Any"
            | "Self"
            | "Scalar"
            | "List"
            | "Map"
            | "Types"
            | "Analytics"
            | "AppFields"
            | "Companion"
            | "Type"
            | "Protocol"
            | "Tracker"
            | "Array"
            | "Record"
            | "Number"
            | "Object"
            | "JSON"
            | "Error"
            | "Date"
            | "Promise"
            | "Math"
            | "Set"
            | "Symbol"
    ) {
        name.push_str("Value");
    }
    Ok(name)
}

#[derive(Default)]
pub(super) struct Names(BTreeMap<String, String>);

impl Names {
    pub fn reserve(&mut self, symbol: &str, origin: &str) -> Result<bool, String> {
        if let Some(first) = self.0.get(symbol) {
            if origin != first {
                return Err(format!(
                    "'{first}' and '{origin}' both generate the type '{symbol}'"
                ));
            }
            return Ok(false);
        }
        self.0.insert(symbol.into(), origin.into());
        Ok(true)
    }
}
