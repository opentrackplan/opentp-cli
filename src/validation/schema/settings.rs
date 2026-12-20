//! Settings have a separate, public, line-oriented error format. Interpret the
//! same checked-in schema as the editor, including the binding union.
use super::{Additional, File, Schema, matches_type, valid_id, valid_version};
use crate::model::{entries, kind, path, text};
use serde_json::Value;

pub fn problems(document: &Value) -> Vec<String> {
    let mut result = vec![];
    check(
        super::Bundle {
            file: File::Settings,
            spec: crate::Spec::default(),
        }
        .root(),
        Some(document),
        "",
        &mut result,
    );
    result
}
pub fn webhook_problems(config: &Value) -> Vec<String> {
    let mut result = vec![];
    let binding = &super::Bundle {
        file: File::Settings,
        spec: crate::Spec::default(),
    }
    .root()
    .properties["checks"]
        .properties["bindings"];
    let Some(Additional::Rule(rule)) = &binding.additional_properties else {
        unreachable!()
    };
    check(
        &rule.any_of[0].properties["webhook"],
        Some(config),
        "",
        &mut result,
    );
    result
}
fn choices(values: &[Value]) -> String {
    format!(
        "Invalid option: expected one of {}",
        values
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("|")
    )
}
fn check(rule: &Schema, value: Option<&Value>, at: &str, out: &mut Vec<String>) {
    let label = if at.is_empty() { "(root)" } else { at };
    let problem = |v: &str| format!("{label}: {v}");
    if !rule.any_of.is_empty() {
        let mut branches = vec![];
        let binding = at.starts_with("checks.bindings.");
        for schema in &rule.any_of {
            let mut errors = vec![];
            check(schema, value, at, &mut errors);
            if errors.is_empty() {
                return;
            }
            if !errors
                .iter()
                .any(|e| e.starts_with(&problem("Unrecognized key")))
            {
                branches.push(errors)
            }
        }
        if branches.len() == 1 {
            out.extend(branches.pop().unwrap())
        } else if binding {
            out.push(problem(
                "Expected exactly one of { webhook: { url, ... } } or { rule: <name>, params? }",
            ))
        } else {
            out.push(problem("Invalid input"))
        }
        return;
    }
    let v = value.unwrap_or(&Value::Null);
    if let Some(expected) = &rule.constant {
        if v != expected {
            out.push(if at == "mcp.write" && v == true {
                problem("write tools are not supported yet")
            } else {
                problem(&format!("Invalid input: expected {expected}"))
            })
        }
        return;
    }
    if let Some(set) = &rule.choices {
        if !set.contains(v) {
            out.push(if at == "tracker.type" {
                problem("Expected type snowplow, ga4, amplitude, segment, generic, gtm, firebase, posthog or mixpanel")
            } else {
                problem(&choices(set))
            })
        }
        return;
    }
    if let Some(ty) = rule.ty.as_ref() {
        if ty.is_array() {
            if !crate::model::strings(ty).any(|t| matches_type(t, v)) {
                out.push(problem("Invalid input"))
            }
            return;
        }
        let name = text(ty);
        if !matches_type(name, v) {
            let mut received = value.map(kind).unwrap_or("undefined");
            let mut expected = name;
            if name == "integer" {
                if v.is_number() {
                    expected = "int";
                    received = "number"
                } else {
                    expected = "number"
                }
            }
            if rule.property_names.is_some() {
                expected = "record"
            }
            out.push(problem(&format!(
                "Invalid input: expected {expected}, received {received}"
            )));
            return;
        }
    }
    if let Some(n) = v.as_f64() {
        if rule.exclusive_minimum.is_some_and(|min| n <= min) {
            out.push(problem("Too small: expected number to be >0"))
        }
        if rule.minimum.is_some_and(|min| n < min) {
            out.push(problem("Too small: expected number to be >=0"))
        }
        if rule.maximum.is_some_and(|max| n > max) {
            out.push(problem("Too big: expected int to be <=9007199254740991"))
        }
    }
    if v == "" && rule.min_length.is_some() {
        out.push(problem("Too small: expected string to have >=1 characters"))
    }
    if at.starts_with("generate.run[") && at.ends_with(']') && v["generator"] == "site" {
        for key in ["file", "pretty", "full"] {
            if v.get(key).is_some() {
                out.push(problem(&format!("site does not accept {key}")));
            }
        }
    }
    if at.starts_with("generate.run[")
        && at.ends_with(']')
        && let Some(package) = v.get("package").and_then(Value::as_str)
    {
        if v["generator"] != "kotlin" {
            out.push(problem("package requires the kotlin generator"));
        } else if let Err(e) = crate::config::settings::kotlin_package(package) {
            out.push(problem(&e));
        }
    }
    if at == "opentp" && !valid_version(text(v)) {
        out.push(problem("Expected an OpenTrackPlan version YYYY-MM"))
    }
    if let Some(items) = &rule.items {
        for (i, item) in crate::model::array(v).iter().enumerate() {
            check(items, Some(item), &format!("{at}[{i}]"), out)
        }
        if let Some(min) = rule.min_items
            && v.as_array().is_some_and(|a| a.len() < min)
        {
            if min > 1 {
                out.push(problem(&format!("Expected at least {min} path segments")));
                return;
            }
            out.push(problem(if at=="mcp.tools"{"List at least one tool group (describe, search, validate, generate), or leave out mcp.tools to serve all"}else{"Too small: expected array to have >=1 items"}))
        }
    }
    if !v.is_object() {
        return;
    }
    if let Some(min) = rule.min_properties
        && v.as_object().is_some_and(|obj| obj.len() < min)
    {
        out.push(problem(&format!("Expected at least {min} mapping entry")));
    }
    for (name, def) in &rule.properties {
        if v.get(name).is_some() || rule.required.contains(name) {
            check(def, v.get(name), &path(at, name), out)
        }
    }
    let mut extra = vec![];
    for (name, child) in entries(v) {
        if rule.properties.contains_key(name) {
            continue;
        }
        let at_child = path(at, name);
        if at == "coverage" && matches!(name.as_str(), "source" | "sources") {
            out.push(format!("{at_child}: Pass the JSONL file on the command line or pipe processed hits to 'opentp coverage -'. Only target routing belongs in coverage settings."));
            continue;
        }
        if name == "plugins" && matches!(at, "checks" | "keygen" | "generate") {
            out.push(format!(
                "{at_child}: {}",
                crate::config::settings::REMOVED_PLUGINS
            ));
            continue;
        }
        if let Some(keys) = &rule.property_names {
            if keys.pattern.is_some() && !valid_id(name) {
                out.push(format!("{at_child}: Invalid check id: it must start with a letter and contain only letters, digits, '_', '.' or '-'"));
                continue;
            }
            if let Some(set) = &keys.choices
                && !set.contains(&Value::String(name.clone()))
            {
                extra.push(format!("\"{name}\""));
                continue;
            }
        }
        match &rule.additional_properties {
            Some(Additional::Rule(def)) => check(def, Some(child), &at_child, out),
            Some(Additional::Allowed(false)) if rule.pattern_properties.contains_key("^x-") => {
                if matches!(name.as_str(), "serve" | "search") {
                    out.push(format!("{name}: '{name}' is not supported yet"))
                } else if !name.starts_with("x-") {
                    out.push(format!(
                        "{name}: Unknown key '{name}' (extensions start with 'x-')"
                    ))
                }
            }
            Some(Additional::Allowed(false)) => extra.push(format!("\"{name}\"")),
            _ => (),
        }
    }
    if !extra.is_empty() {
        let noun = if extra.len() == 1 { "key" } else { "keys" };
        out.push(problem(&format!(
            "Unrecognized {noun}: {}",
            extra.join(", ")
        )))
    }
}
