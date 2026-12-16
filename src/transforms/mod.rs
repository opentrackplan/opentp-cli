pub mod template;
use crate::{
    checks::{javascript, plugins::Plugins},
    diagnostics::Issue,
    model::{array, display, entries, text},
};
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::collections::HashSet;

pub const STEPS: &[&str] = &[
    "lower",
    "upper",
    "trim",
    "replace",
    "collapse",
    "keep",
    "to-camel-case",
    "to-kebab",
    "to-snake-case",
    "to-underscore",
    "transliterate",
    "truncate",
];

fn parse_step(v: &Value) -> Result<(&str, &Value), String> {
    if let Some(name) = v.as_str() {
        return Ok((name, &Value::Null));
    }
    if let Some(obj) = v.as_object()
        && obj.len() == 1
        && let Some((name, params)) = obj.iter().next()
    {
        return Ok((name, params));
    }
    Err(format!(
        "Invalid transform step {v}: expected a step name or a single-key mapping {{ <step>: <params> }}"
    ))
}
pub fn check_step<'a>(step: &'a Value, plugins: &Plugins) -> Result<(&'a str, &'a Value), String> {
    let (name, params) = parse_step(step)?;
    if !STEPS.contains(&name) && !plugins.has("factory", name) {
        return Err(format!(
            "Unknown transform step '{name}' (custom steps: keygen.plugins in opentp.cli.yaml, or --external-transforms)"
        ));
    }
    Ok((name, params))
}

pub fn keygen_problems(keygen: &Value, config: &Value, plugins: &Plugins) -> Vec<Issue> {
    if keygen.is_null() {
        return vec![];
    }
    if !keygen.is_object() {
        return vec![Issue::new(
            "keygen",
            "keygen must be a mapping with 'template' and 'transforms'",
        )];
    }
    let mut out = vec![];
    let pipes = &keygen["transforms"];
    if !pipes.is_null() && !pipes.is_object() {
        out.push(Issue::new(
            "keygen.transforms",
            "Expected a mapping of pipeline names to lists of steps",
        ))
    }
    for (name, steps) in entries(pipes) {
        if !steps.is_array() {
            out.push(Issue::new(
                format!("keygen.transforms.{name}"),
                format!("Keygen pipeline '{name}' must be a list of steps"),
            ))
        }
        for (i, v) in array(steps).iter().enumerate() {
            if let Err(e) = check_step(v, plugins) {
                out.push(Issue::new(format!("keygen.transforms.{name}[{i}]"), e))
            }
        }
    }
    let template = text(&keygen["template"]);
    let at = "keygen.template";
    if template.is_empty() {
        out.push(Issue::new(at, "Missing required field: keygen.template"));
        return out;
    }
    let parts = match template::parts(template) {
        Ok(p) => p,
        Err(e) => {
            out.push(Issue::new(at, e));
            return out;
        }
    };
    let mut vars = HashSet::new();
    for (name, field) in entries(&config["spec"]["events"]["taxonomy"]) {
        vars.insert(name);
        vars.extend(entries(&field["fragments"]).map(|(k, _)| k));
    }
    let mut errors = IndexSet::new();
    for part in parts {
        if let template::Part::Variable(name, steps) = part {
            if !vars.contains(&name) {
                errors.insert(format!("Unknown variable '{{{name}}}': keygen variables must be taxonomy fields or fragments declared in spec.events.taxonomy"));
            }
            for step in steps {
                if pipes.get(&step).is_none() {
                    errors.insert(format!(
                        "Unknown keygen pipeline '{step}'. Define it in keygen.transforms."
                    ));
                }
            }
        }
    }
    out.extend(errors.into_iter().map(|message| Issue::new(at, message)));
    out
}

fn separated(s: &str, separator: char, snake: bool) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            if !out.is_empty() && (space || snake && c.is_ascii_uppercase()) {
                out.push(separator)
            }
            out.push(if snake { c.to_ascii_lowercase() } else { c });
            space = false
        } else {
            space = true
        }
    }
    out
}
fn transliterate(s: &str, map: &Value) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        let key = ch.to_lowercase().to_string();
        if let Some(mapped) = map[&key].as_str() {
            let mut chars = mapped.chars();
            if ch.to_string() != key
                && let Some(first) = chars.next()
            {
                out.extend(first.to_uppercase());
                out.push_str(chars.as_str())
            } else {
                out.push_str(mapped)
            }
        } else {
            out.push(ch)
        }
    }
    out
}
pub fn apply(name: &str, params: &Value, s: &str, plugins: &Plugins) -> Result<String, String> {
    if plugins.has("factory", name) {
        return plugins
            .call("factory", name, json!([params, s]))
            .map(|v| display(&v));
    }
    let chars = text(&params["chars"]);
    let result = match name {
        "lower" => s.to_lowercase(),
        "upper" => s.to_uppercase(),
        "trim" if !chars.is_empty() => javascript::remove(&format!("^[{chars}]+|[{chars}]+$"), s)?,
        "trim" => s
            .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .to_owned(),
        "keep" if !chars.is_empty() => javascript::remove(&format!("[^{chars}]"), s)?,
        "keep" => s.to_owned(),
        "replace" => {
            let from = text(&params["from"]);
            if from.is_empty() {
                s.to_owned()
            } else {
                let to = if params["to"].is_null() {
                    String::new()
                } else {
                    display(&params["to"])
                };
                s.replace(from, &to)
            }
        }
        "collapse" => s.chars().filter(char::is_ascii_alphanumeric).collect(),
        "to-kebab" => separated(s, '-', false),
        "to-underscore" => separated(s, '_', false),
        "to-snake-case" => separated(s, '_', true),
        "to-camel-case" => {
            let mut out = String::new();
            let mut cap = false;
            for c in s.to_lowercase().chars() {
                if c.is_whitespace() || matches!(c, '-' | '_' | '\u{feff}') {
                    cap = true
                } else if cap {
                    out.extend(c.to_uppercase());
                    cap = false
                } else {
                    out.push(c)
                }
            }
            out
        }
        "transliterate" => transliterate(s, &params["map"]),
        "truncate" => {
            if let Some(n) = params
                .as_f64()
                .or_else(|| params["maxLen"].as_f64())
                .filter(|n| *n > 0.)
            {
                String::from_utf16_lossy(&s.encode_utf16().take(n as usize).collect::<Vec<_>>())
            } else {
                s.to_owned()
            }
        }
        _ => return Err(format!("Unknown transform step '{name}'")),
    };
    Ok(result)
}
pub fn pipeline(steps: &Value, mut input: String, plugins: &Plugins) -> Result<String, String> {
    for v in array(steps) {
        let (name, params) = check_step(v, plugins)?;
        input = apply(name, params, &input, plugins)?;
    }
    Ok(input)
}
