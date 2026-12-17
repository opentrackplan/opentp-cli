//! Ordered JSON-shaped YAML values at the boundary, typed plans and diagnostics inside.
pub(crate) mod numbers;
use serde_json::{Map, Value};

pub type Object = Map<String, Value>;
pub type Dictionaries = indexmap::IndexMap<String, Vec<Value>>;

/// ECMAScript WhiteSpace and LineTerminator, as used in draft-07 patterns.
pub fn js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

pub fn entries(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}
pub fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn strings(v: &Value) -> impl Iterator<Item = &str> {
    array(v).iter().filter_map(Value::as_str)
}
pub fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Object(_) => "object",
        Value::Array(_) => "array",
        Value::String(_) => "string",
        Value::Number(_) => "number",
        Value::Bool(_) => "boolean",
    }
}

/// String conversion used for path variables and messages, distinct from JSON quoting.
pub fn display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(_) => "[object Object]".to_owned(),
        Value::Array(values) => values
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    display(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        _ => numbers::literal(v),
    }
}
pub fn path(base: &str, part: &str) -> String {
    if base.is_empty() {
        part.to_owned()
    } else {
        format!("{base}.{part}")
    }
}
/// ECMAScript enumerates integer indices before other properties at export time.
/// Resolution uses the original source order instead.
pub fn js_order(v: &mut Value) {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<u32> = m
                .keys()
                .filter_map(|s| {
                    s.parse::<u32>()
                        .ok()
                        .filter(|n| *n != u32::MAX && n.to_string() == *s)
                })
                .collect();
            if !keys.is_empty() {
                keys.sort_unstable();
                let mut ordered = Object::with_capacity(m.len());
                for k in keys {
                    let s = k.to_string();
                    if let Some(value) = m.shift_remove(&s) {
                        ordered.insert(s, value);
                    }
                }
                ordered.append(m);
                *m = ordered;
            }
            for child in m.values_mut() {
                js_order(child)
            }
        }
        Value::Array(arr) => arr.iter_mut().for_each(js_order),
        _ => (),
    }
}
use crate::{diagnostics::Issue, validation::document::Walk};
use std::{cmp::Ordering, path::PathBuf};

#[derive(Debug, Clone)]
pub struct Event {
    pub file: PathBuf,
    pub path: String,
    pub doc: Value,
    pub key: String,
    pub expected: Option<String>,
    pub key_error: Option<String>,
    pub taxonomy: Value,
    pub walk: Walk,
    pub structure: Vec<Issue>,
    pub resolved: std::cell::OnceCell<crate::resolver::Resolved>,
}
impl Event {
    pub fn resolved<'a>(
        &'a self,
        config: &Value,
        dicts: &Dictionaries,
    ) -> &'a crate::resolver::Resolved {
        self.resolved
            .get_or_init(|| crate::resolver::resolve(self.payload(), config, dicts))
    }
    pub fn raw(&self) -> &Value {
        &self.doc["event"]
    }
    pub fn payload(&self) -> &Value {
        &self.raw()["payload"]
    }
    pub fn version(&self) -> &str {
        text(&self.doc["opentp"])
    }
    pub fn ignore(&self) -> &[Value] {
        array(&self.raw()["ignore"])
    }
}

pub fn natural_compare(mut a: &str, mut b: &str) -> Ordering {
    fn chunk(s: &str) -> (&str, &str) {
        let first = s.as_bytes()[0].is_ascii_digit();
        s.split_at(
            s.bytes()
                .position(|c| c.is_ascii_digit() != first)
                .unwrap_or(s.len()),
        )
    }
    while !a.is_empty() && !b.is_empty() {
        let (x, rest) = chunk(a);
        a = rest;
        let (y, rest) = chunk(b);
        b = rest;
        if x == y {
            continue;
        }
        return if x.as_bytes()[0].is_ascii_digit() && y.as_bytes()[0].is_ascii_digit() {
            let (l, r) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
            l.len()
                .cmp(&r.len())
                .then_with(|| l.cmp(r))
                .then_with(|| x.len().cmp(&y.len()))
        } else {
            x.encode_utf16().cmp(y.encode_utf16())
        };
    }
    a.len().cmp(&b.len())
}
pub fn distance(a: &str, b: &str) -> usize {
    let b: Vec<_> = b.chars().collect();
    let mut row: Vec<_> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let old = row[j + 1];
            row[j + 1] = (old + 1).min(row[j] + 1).min(diag + usize::from(x != *y));
            diag = old
        }
    }
    row[b.len()]
}
pub fn suggestions<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    // The shipped comparison also accepts a tie at the initial distance
    // (2 + 1), e.g. os_name -> sdk_name in coverage-invalid.
    let mut best = 3;
    let mut matches = Vec::new();
    let lower = name.to_lowercase();
    for candidate in candidates {
        if candidate == name {
            continue;
        }
        let d = if candidate.to_lowercase() == lower {
            0
        } else if name.chars().count().abs_diff(candidate.chars().count()) > best {
            continue;
        } else {
            distance(name, candidate)
        };
        if d < best {
            best = d;
            matches.clear()
        }
        if d == best {
            matches.push(candidate)
        }
    }
    matches.sort_by(|a, b| natural_compare(a, b));
    matches.dedup();
    matches.truncate(3);
    matches
}
pub fn suggestion<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> String {
    did_you_mean(suggestions(name, candidates))
}
pub fn did_you_mean<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut items: Vec<_> = names.into_iter().map(|k| format!("'{k}'")).collect();
    let Some(last) = items.pop() else {
        return String::new();
    };
    if items.is_empty() {
        format!(". Did you mean {last}?")
    } else {
        format!(". Did you mean {} or {last}?", items.join(", "))
    }
}
