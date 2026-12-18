use super::{Context, export_name, property_key};
use crate::generators::calls::values;
use crate::model::{Dictionaries, Event, entries, numbers, text};
use indexmap::IndexSet;
use serde_json::Value;

fn scalar_type(def: &Value, dicts: &Dictionaries) -> String {
    if let Some(allowed) = values(def, dicts) {
        return allowed
            .iter()
            .map(numbers::literal)
            .collect::<IndexSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(" | ");
    }
    match text(&def["type"]) {
        "integer" | "number" => "number",
        "boolean" => "boolean",
        "string" => "string",
        _ => "string | number | boolean",
    }
    .to_owned()
}

fn field_type(def: &Value, dicts: &Dictionaries) -> String {
    if def["type"] == "array" {
        let item = scalar_type(&def["items"], dicts);
        if item.contains(" | ") {
            format!("({item})[]")
        } else {
            format!("{item}[]")
        }
    } else {
        scalar_type(def, dicts)
    }
}

pub(crate) fn param_name(field: &str, def: &Value) -> String {
    export_name(text(&def["name"]))
        .or_else(|| export_name(field))
        .unwrap_or_else(|| field.into())
}

fn comment_lines(text: &str) -> Vec<String> {
    text.replace("*/", "*\\/")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n")
        .split('\n')
        .map(|s| s.trim_end().to_owned())
        .collect()
}
fn jsdoc(mut lines: Vec<String>, indent: &str) -> String {
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    match lines.len() {
        0 => return String::new(),
        1 => return format!("{indent}/** {} */\n", lines[0]),
        _ => (),
    }
    let mut result = format!("{indent}/**\n");
    for line in lines {
        result.push_str(indent);
        result.push_str(" *");
        if !line.is_empty() {
            result.push(' ');
            result.push_str(&line)
        }
        result.push('\n')
    }
    result + indent + " */\n"
}
pub(super) fn member(name: &str, def: &Value, required: bool, ctx: &Context) -> String {
    let mut lines = Vec::new();
    for key in ["title", "description", "example"] {
        if key == "example" && crate::inspection::protected(def) {
            continue;
        }
        let paragraph = match (key, def.get(key)) {
            ("example", Some(example)) => format!("@example {}", numbers::literal(example)),
            (_, Some(Value::String(s))) if !s.is_empty() => s.clone(),
            _ => continue,
        };
        if !lines.is_empty() {
            lines.push(String::new())
        }
        lines.extend(comment_lines(&paragraph))
    }
    let doc = jsdoc(lines, "  ");
    let optional = if required { "" } else { "?" };
    let ty = field_type(def, &ctx.plan.dicts);
    format!("{doc}  {}{optional}: {ty};", property_key(name, false))
}

pub(super) fn event_doc(event: &Event, ctx: &Context, indent: &str) -> String {
    let mut lines = vec![format!("`{}`", comment_lines(&event.key).join(" "))];
    let defs = ctx.plan.defs();
    for (name, value) in entries(&event.taxonomy).filter(|(_, v)| !v.is_null() && *v != "") {
        if lines.len() == 1 {
            lines.push(String::new())
        }
        let title = defs[name]["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(name);
        let display = if let Value::String(s) = value {
            s.clone()
        } else {
            numbers::literal(value)
        };
        let mut parts = comment_lines(&display).into_iter();
        let title = comment_lines(title).join(" ");
        lines.push(format!("- {title}: {}", parts.next().unwrap_or_default()));
        lines.extend(parts.map(|s| format!("  {s}")));
    }
    let life = &event.raw()["lifecycle"];
    if life["status"] == "deprecated" {
        let mut parts = vec![];
        if let Some(reason) = life["deprecatedReason"].as_str().filter(|s| !s.is_empty()) {
            parts.push(reason.to_owned())
        }
        if let Some(key) = life["replacedBy"].as_str().filter(|s| !s.is_empty()) {
            parts.push(format!("Use {key}"))
        }
        lines.push(String::new());
        lines.extend(comment_lines(&format!("@deprecated {}", parts.join(". "))));
    }
    jsdoc(lines, indent)
}
