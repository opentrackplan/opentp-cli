use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::sync::LazyLock;

pub const SEGMENT: &str = "[A-Za-z_][A-Za-z0-9_-]*";
const INNER: &str = "[A-Za-z0-9_][A-Za-z0-9_-]*";
pub fn valid_segment(s: &str, inner: bool) -> bool {
    s.as_bytes()
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_' || (inner && c.is_ascii_digit()))
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}
pub fn iglu(s: &str) -> bool {
    static IGLU: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^iglu:[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/jsonschema/[0-9]+-[0-9]+-[0-9]+$")
            .unwrap()
    });
    IGLU.is_match(s)
}
fn grammar(ty: &str) -> &'static [(&'static str, &'static str)] {
    match ty {
        "snowplow" => &[
            ("atomic", "column"),
            ("event", "path"),
            ("contexts", "alias"),
        ],
        "posthog" | "mixpanel" => &[("event", "exact"), ("properties", "name")],
        "firebase" => &[("name", "exact"), ("params", "name")],
        "ga4" => &[
            ("params", "name"),
            ("user_properties", "name"),
            ("user_id", "exact"),
            ("client_id", "exact"),
            ("name", "exact"),
        ],
        "amplitude" => &[
            ("event_type", "exact"),
            ("event_properties", "name"),
            ("user_properties", "name"),
            ("groups", "name"),
            ("group_properties", "name"),
            ("user_id", "exact"),
            ("device_id", "exact"),
        ],
        "segment" => &[
            ("event", "exact"),
            ("properties", "name"),
            ("traits", "name"),
            ("context", "path"),
            ("userId", "exact"),
            ("anonymousId", "exact"),
        ],
        _ => &[],
    }
}
pub fn default_container(ty: &str) -> Option<&'static str> {
    match ty {
        "snowplow" => Some("event"),
        "ga4" | "firebase" => Some("params"),
        "amplitude" => Some("event_properties"),
        "segment" | "posthog" | "mixpanel" => Some("properties"),
        _ => None,
    }
}
pub fn forms(ty: &str) -> Vec<String> {
    if ty == "gtm" {
        return vec!["a root key".into(), "ecommerce.<key>".into()];
    }
    if ty == "generic" {
        return vec!["any dot path".into()];
    }
    grammar(ty)
        .iter()
        .map(|(root, kind)| match *kind {
            "name" | "path" => format!("{root}[.<{kind}>]"),
            "column" => format!("{root}.<column>"),
            "alias" => format!("{root}.<alias>[.<path>]"),
            _ => root.to_string(),
        })
        .collect()
}
pub fn conjunction(names: &[String], word: &str) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} {word} {last}", rest.join(", ")),
        _ => names.join(""),
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct Shape {
    pub container: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
}
pub fn analyze(ty: &str, path: &str) -> Result<Shape, String> {
    let parts: Vec<_> = path.split('.').collect();
    if !parts
        .iter()
        .enumerate()
        .all(|(i, s)| valid_segment(s, i > 0))
    {
        return Err(format!(
            "Invalid path '{path}': segments are separated by '.'; the first matches {SEGMENT}, the others {INNER}"
        ));
    }
    let mut shape = Shape {
        container: false,
        alias: None,
    };
    if ty == "generic" {
        return Ok(shape);
    }
    if ty == "gtm" {
        return match parts.as_slice() {
            ["ecommerce"] => Ok(Shape {
                container: true,
                alias: None,
            }),
            [_] | ["ecommerce", _] => Ok(shape),
            _ => Err(format!(
                "Invalid GTM path '{path}': expected a root key or ecommerce.<key>"
            )),
        };
    }
    let count = parts.len();
    let kind = grammar(ty)
        .iter()
        .find(|(root, _)| *root == parts[0])
        .map(|e| e.1)
        .unwrap_or_default();
    match kind {
        "exact" if count == 1 => (),
        "name" if count == 1 => shape.container = true,
        "path" => shape.container = count == 1,
        "name" | "column" | "alias" if count == 2 || (kind == "alias" && count >= 2) => {
            if !valid_segment(parts[1], false) {
                return Err(format!(
                    "Invalid path '{path}': the {kind} after the root matches {SEGMENT}"
                ));
            }
            if kind == "alias" {
                shape.alias = Some(parts[1].into());
                shape.container = count == 2
            }
        }
        _ => {
            return Err(format!(
                "Invalid path '{path}' for tracker type {ty}: expected {}",
                conjunction(&forms(ty), "or")
            ));
        }
    }
    Ok(shape)
}
/// Only '*' is special. Advance through the input once without backtracking.
pub fn matches(pattern: &str, name: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let mut parts = rest.split('*');
    let suffix = parts.next_back().unwrap_or_default();
    let Some(mut middle) = name
        .strip_prefix(prefix)
        .and_then(|v| v.strip_suffix(suffix))
    else {
        return false;
    };
    for part in parts.filter(|s| !s.is_empty()) {
        let Some((_, tail)) = middle.split_once(part) else {
            return false;
        };
        middle = tail;
    }
    true
}
pub fn merge(base: &Value, app: &Value) -> Value {
    fn combine(base: &Value, app: &Value) -> Value {
        let (Some(a), Some(b)) = (base.as_object(), app.as_object()) else {
            return app.clone();
        };
        let mut out = a.clone();
        for (k, v) in b {
            out.insert(k.clone(), combine(&base[k], v));
        }
        Value::Object(out)
    }
    if app.is_null() {
        base.clone()
    } else if base["type"] != app["type"] {
        app.clone()
    } else {
        combine(base, app)
    }
}
