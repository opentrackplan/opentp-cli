//! Validator for the fixed, offline draft-07 vocabulary shipped with the CLI.
//! Unknown schema keywords fail during loading. No resolution uses a network URL.
//! The plan documents remain immutable, including their numeric and boolean types.
use super::constraints::matches_format;
use crate::{
    Spec,
    diagnostics::{Issue, supplement},
    model::{display, kind, path},
};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashSet, sync::LazyLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum File {
    Plan,
    Event,
    Dict,
    Type,
    Field,
    Version,
    Settings,
}

#[derive(Deserialize, Debug)]
#[serde(untagged)]
enum Additional {
    Allowed(bool),
    Rule(Box<Schema>),
}

#[derive(Deserialize, Debug, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Schema {
    #[serde(rename = "$schema")]
    _schema: Option<String>,
    #[serde(rename = "$id")]
    _id: Option<String>,
    #[serde(rename = "title")]
    _title: Option<String>,
    #[serde(rename = "description")]
    _description: Option<String>,
    #[serde(rename = "examples")]
    _examples: Option<Value>,
    #[serde(rename = "$ref")]
    reference: Option<String>,
    definitions: IndexMap<String, Self>,
    #[serde(rename = "type")]
    ty: Option<Value>,
    #[serde(rename = "enum")]
    choices: Option<Vec<Value>>,
    #[serde(rename = "const")]
    constant: Option<Value>,
    required: Vec<String>,
    properties: IndexMap<String, Self>,
    property_names: Option<Box<Self>>,
    pattern_properties: IndexMap<String, Self>,
    additional_properties: Option<Additional>,
    items: Option<Box<Self>>,
    unique_items: bool,
    min_items: Option<usize>,
    min_length: Option<usize>,
    min_properties: Option<usize>,
    minimum: Option<f64>,
    maximum: Option<f64>,
    exclusive_minimum: Option<f64>,
    pattern: Option<String>,
    format: Option<String>,
    not: Option<Box<Self>>,
    all_of: Vec<Self>,
    any_of: Vec<Self>,
    one_of: Vec<Self>,
}

#[derive(Clone, Copy)]
struct Bundle {
    file: File,
    spec: Spec,
}
impl Bundle {
    fn root(self) -> &'static Schema {
        macro_rules! read {
            ($rel:literal) => {{
                static ROOT: LazyLock<Schema> = LazyLock::new(|| {
                    serde_json::from_str(include_str!(concat!(
                        "../../schemas/",
                        $rel,
                        ".schema.json"
                    )))
                    .expect("unsupported bundled schema")
                });
                &*ROOT
            }};
        }
        match (self.spec, self.file) {
            (Spec::September, File::Plan) => read!("spec/opentp"),
            (Spec::September, File::Event) => read!("spec/event"),
            (Spec::September, File::Dict) => read!("spec/dict"),
            (Spec::September, File::Field) => read!("spec/field"),
            (Spec::September, File::Version) => read!("spec/version"),
            (Spec::November, File::Plan) => read!("spec-2026-11/opentp"),
            (Spec::November, File::Event) => read!("spec-2026-11/event"),
            (Spec::November, File::Dict) => read!("spec-2026-11/dict"),
            (Spec::November, File::Field) => read!("spec-2026-11/field"),
            (Spec::November, File::Version) => read!("spec-2026-11/version"),
            (Spec::December, File::Plan) => read!("spec-2026-12/opentp"),
            (Spec::December, File::Event) => read!("spec-2026-12/event"),
            (Spec::December, File::Field) => read!("spec-2026-12/field"),
            (Spec::December, File::Version) => read!("spec-2026-12/version"),
            (_, File::Type) | (Spec::December, File::Dict) => read!("spec-2026-12/type"),
            (_, File::Settings) => read!("opentp.cli"),
        }
    }
    fn resolve(self, link: &str) -> (Self, &'static Schema) {
        let (file, fragment) = link.split_once('#').unwrap_or((link, ""));
        let file = match file {
            "" => self.file,
            "version.schema.json" => File::Version,
            "field.schema.json" => File::Field,
            "opentp.schema.json" => File::Plan,
            _ => panic!("unrecognized bundled schema reference {link}"),
        };
        let target = Self { file, ..self };
        let root = target.root();
        (
            target,
            if fragment.is_empty() {
                root
            } else {
                &root.definitions[fragment
                    .strip_prefix("/definitions/")
                    .expect("local schema reference")]
            },
        )
    }
}

pub fn valid_id(key: &str) -> bool {
    key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}
pub fn valid_version(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && matches!(&b[5..], [b'0', b'1'..=b'9'] | [b'1', b'0'..=b'2'])
}
fn pattern(p: &str, s: &str) -> bool {
    match p {
        r"\S" => s.chars().any(|c| !crate::model::js_space(c)),
        "::" => s.contains("::"),
        "::|:$" => s.contains("::") || s.ends_with(':'),
        "^x-" => s.starts_with("x-"),
        "^[A-Za-z][A-Za-z0-9_.-]*$" => valid_id(s),
        "^[0-9]{4}-(0[1-9]|1[0-2])$" => valid_version(s),
        _ => panic!("unknown schema pattern {p}"),
    }
}
pub fn matches_type(t: &str, v: &Value) -> bool {
    t == kind(v) || (t == "integer" && v.as_f64().is_some_and(|n| n.fract() == 0.))
}

const UNION: &str = "Invalid value or combination of keywords for this schema";

#[derive(Default)]
struct Errors {
    details: Vec<Issue>,
    alternatives: Vec<Issue>,
}
impl Errors {
    fn mark(&self) -> (usize, usize) {
        (self.details.len(), self.alternatives.len())
    }
    fn truncate(&mut self, mark: (usize, usize)) {
        self.details.truncate(mark.0);
        self.alternatives.truncate(mark.1)
    }
    fn push(&mut self, at: &str, msg: impl Into<String>) {
        self.details.push(Issue::new(at, msg))
    }
    fn union(&mut self, at: &str) {
        self.alternatives.push(Issue::new(at, UNION))
    }
}

impl Schema {
    fn validate(&self, file: Bundle, v: &Value, at: &str, errors: &mut Errors) -> bool {
        if let Some(link) = &self.reference {
            let (target, schema) = file.resolve(link);
            return schema.validate(target, v, at, errors);
        }
        let start = errors.mark();
        if let Some(t) = &self.ty
            && !t.as_str().is_some_and(|s| matches_type(s, v))
            && !crate::model::strings(t).any(|s| matches_type(s, v))
        {
            errors.push(at, format!("Expected {}, got {}", display(t), kind(v)));
            return false;
        }
        if let Some(choices) = &self.choices
            && !choices.contains(v)
        {
            errors.push(
                at,
                format!(
                    "Expected one of: {}",
                    choices.iter().map(display).collect::<Vec<_>>().join(", ")
                ),
            )
        }
        if let Some(expected) = &self.constant
            && v != expected
        {
            errors.push(at, format!("Expected {expected}"))
        }
        if let Some(s) = v.as_str() {
            if let Some(n) = self.min_length
                && s.chars().count() < n
            {
                errors.push(at, format!("Value must NOT have fewer than {n} characters"))
            }
            if let Some(p) = &self.pattern
                && !pattern(p, s)
            {
                errors.push(at, format!("Value must match pattern \"{p}\""))
            }
            if let Some(fmt) = &self.format
                && !matches_format(fmt, s)
            {
                errors.push(at, format!("Value must match format \"{fmt}\""))
            }
        }
        if let Some(n) = v.as_f64() {
            if let Some(limit) = self.minimum
                && n < limit
            {
                errors.push(at, format!("Value must be >= {limit}"))
            }
            if let Some(limit) = self.maximum
                && n > limit
            {
                errors.push(at, format!("Value must be <= {limit}"))
            }
            if let Some(limit) = self.exclusive_minimum
                && n <= limit
            {
                errors.push(at, format!("Value must be > {limit}"))
            }
        }
        if let Some(arr) = v.as_array() {
            if let Some(min) = self.min_items
                && arr.len() < min
            {
                errors.push(at, format!("Value must NOT have fewer than {min} items"))
            }
            if self.unique_items {
                let mut seen = HashSet::new();
                for (i, item) in arr.iter().enumerate() {
                    if !seen.insert(item) {
                        let j = arr.iter().position(|other| other == item).unwrap();
                        errors.push(at,format!("Value must NOT have duplicate items (items ## {i} and {j} are identical)"));
                        break;
                    }
                }
            }
            if let Some(items) = &self.items {
                for (i, child) in arr.iter().enumerate() {
                    items.validate(file, child, &format!("{at}[{i}]"), errors);
                }
            }
        }
        if let Some(map) = v.as_object() {
            if let Some(n) = self.min_properties
                && map.len() < n
            {
                errors.push(at, format!("Value must NOT have fewer than {n} properties"))
            }
            for k in &self.required {
                if !map.contains_key(k) {
                    let name = path(at, k);
                    errors.push(&name, format!("Missing required field: {name}"))
                }
            }
            for (k, child) in map {
                if let Some(rule) = &self.property_names {
                    rule.validate(file, &Value::String(k.clone()), &path(at, k), errors);
                }
                let mut known = self.properties.contains_key(k);
                for (p, rule) in &self.pattern_properties {
                    if pattern(p, k) {
                        known = true;
                        rule.validate(file, child, &path(at, k), errors);
                    }
                }
                if !known {
                    match &self.additional_properties {
                        Some(Additional::Allowed(false)) => {
                            errors.push(&path(at, k), format!("Unknown key '{k}'"))
                        }
                        Some(Additional::Rule(r)) => {
                            r.validate(file, child, &path(at, k), errors);
                        }
                        _ => (),
                    }
                }
            }
            for (k, rule) in &self.properties {
                if let Some(child) = map.get(k) {
                    rule.validate(file, child, &path(at, k), errors);
                }
            }
        }
        if let Some(not) = &self.not {
            let matches = if not.properties.is_empty()
                && !not.required.is_empty()
                && v.is_object()
                && not.any_of.is_empty()
            {
                not.required.iter().all(|k| v.get(k).is_some())
            } else {
                let mark = errors.mark();
                let ok = not.validate(file, v, at, errors);
                errors.truncate(mark);
                ok
            };
            if matches {
                errors.union(at)
            }
        }
        for rule in &self.all_of {
            rule.validate(file, v, at, errors);
        }
        if !self.any_of.is_empty() {
            self.union(file, v, at, errors, false)
        }
        if !self.one_of.is_empty() {
            self.union(file, v, at, errors, true)
        }
        errors.mark() == start
    }

    /// Retain the diagnostics of the matching field type or event payload form.
    /// Errors from the other alternatives describe documents the user didn't write.
    fn union(&self, file: Bundle, v: &Value, at: &str, errors: &mut Errors, one: bool) {
        let branches = if one { &self.one_of } else { &self.any_of };
        let mark = errors.mark();
        let mut valid = 0;
        for branch in branches {
            let discriminant = branch
                .properties
                .get("type")
                .and_then(|s| s.constant.as_ref());
            if let Some(expected) = discriminant
                && let Some(actual) = v.get("type")
                && expected != actual
            {
                continue;
            }
            let reference = branch.reference.as_deref().unwrap_or_default();
            if reference == "#/definitions/payloadVersion" && v.get("schema").is_none() {
                continue;
            }
            if reference == "#/definitions/versionedTarget"
                && (v.get("schema").is_some() || v.get("current").is_none())
            {
                continue;
            }
            let before = errors.mark();
            if branch.validate(file, v, at, errors) {
                valid += 1;
                if !one || valid == 2 {
                    break;
                }
            } else if (reference.is_empty()
                && discriminant.is_none()
                && file.file != File::Settings)
                || (reference == "#/definitions/payloadTargets"
                    && (v["schema"].is_object() || v["current"].is_string()))
            {
                errors.truncate(before)
            }
        }
        if valid > 0 {
            errors.truncate(mark)
        }
        if valid != 1 {
            errors.union(at)
        }
    }
}

pub fn event_path(at: &str) -> &str {
    at.strip_prefix("event.")
        .filter(|p| matches!(p.split(['.', '[']).next(), Some("payload" | "taxonomy")))
        .unwrap_or(at)
}

pub fn issues(file: File, v: &Value) -> Vec<Issue> {
    issues_in(Spec::September, file, v)
}

pub fn issues_in(spec: Spec, file: File, v: &Value) -> Vec<Issue> {
    let file = Bundle { file, spec };
    let mut errors = Errors::default();
    if file.root().validate(file, v, "", &mut errors) {
        return vec![];
    }
    let mut seen = HashSet::new();
    errors.details.retain(|e| seen.insert(e.path.clone()));
    for e in errors.alternatives {
        supplement(&mut errors.details, vec![e])
    }
    if file.file == File::Event {
        for issue in &mut errors.details {
            issue.path = event_path(&issue.path).to_owned();
            if issue.message.starts_with("Missing required field: ") {
                issue.message = format!("Missing required field: {}", issue.path)
            }
        }
    }
    errors.details
}
pub fn field_keywords(item: bool) -> impl Iterator<Item = &'static str> {
    let root = Bundle {
        file: File::Field,
        spec: Spec::September,
    }
    .root();
    let schema = if item {
        &root.definitions["arrayItems"]
    } else {
        root
    };
    schema
        .properties
        .keys()
        .map(String::as_str)
        .filter(|k| *k != "x-opentp")
}
pub mod settings;
