//! Member paths are trees of literal keys. The array step has its own slot,
//! so a field called "each" or "0" never changes the traversal.
use crate::{
    config::plan::Plan,
    model::{Event, array, entries, text},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) fn unsafe_key(key: &str) -> bool {
    matches!(key, "__proto__" | "constructor" | "prototype") || key.trim().is_empty()
}

pub(crate) fn compile(list: &Value) -> Result<Value, String> {
    let mut tree = json!({});
    for item in array(list) {
        let path = array(&item["from"]);
        let dest = text(&item["to"]);
        if path.len() < 2
            || !path[0].is_string()
            || !path.last().is_some_and(Value::is_string)
            || unsafe_key(dest)
        {
            return Err(format!("Invalid or unsafe member rename {item}"));
        }
        let mut node = &mut tree;
        for step in path {
            if let Some(key) = step.as_str().filter(|s| !unsafe_key(s)) {
                node = &mut node["children"][key]
            } else if step["each"] == true {
                node = &mut node["each"]
            } else {
                return Err(format!("Invalid or unsafe member segment {step}"));
            }
        }
        if node.get("to").is_some() {
            return Err(format!("Duplicate member source {}", item["from"]));
        }
        node["to"] = json!(dest);
    }
    Ok(tree["children"].clone())
}

fn check(def: &Value, tree: &Value, at: &str) -> Result<(), String> {
    if let Some(each) = tree.get("each") {
        if def["type"] != "array" {
            return Err(format!("{at}: each requires an array"));
        }
        check(&def["items"], each, &format!("{at}[]"))?;
    }
    let Some(children) = tree.get("children") else {
        return Ok(());
    };
    if def["type"] != "object" {
        return Err(format!(
            "{at}: expected an object (use {{each: true}} for an array)"
        ));
    }
    for (name, child) in entries(children) {
        let prop = def["properties"]
            .get(name)
            .ok_or_else(|| format!("{at}: unknown member '{name}'"))?;
        check(prop, child, &format!("{at}.{name}"))?;
    }
    let mut destinations = BTreeMap::new();
    for (key, _) in entries(&def["properties"]) {
        let dest = children[key]["to"].as_str().unwrap_or(key);
        if let Some(first) = destinations.insert(dest, key) {
            return Err(format!(
                "{at}: '{first}' and '{key}' both map to member '{dest}'"
            ));
        }
    }
    Ok(())
}

pub(super) fn validate(p: &Plan, event: &Event, list: &Value) -> Result<(), String> {
    let paths = compile(list)?;
    for (name, tree) in entries(&paths) {
        let mut seen = false;
        for view in p.view().event(event).targets() {
            if let Ok(shape) = view.current()
                && let Some(field) = shape.fields.get(name.as_str())
            {
                check(
                    &field.field,
                    tree,
                    &format!("{} on {} field '{name}'", event.key, view.id()),
                )?;
                seen = true;
            }
        }
        if !seen {
            return Err(format!(
                "No current field '{name}' in event '{}'",
                event.key
            ));
        }
    }
    Ok(())
}
