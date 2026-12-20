use super::{
    constraints::{PORTABLE, portable},
    schema::{field_keywords, matches_type},
};
use crate::{
    model::{Dictionaries, array, display, entries, kind, numbers::literal, suggestion, text},
    resolver::layers::{Base, allowed, list, policy, target_ids},
};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    #[serde(skip)]
    pub code: &'static str,
    pub suffix: String,
    pub message: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dictionary: bool,
}
impl Problem {
    fn new(at: impl Into<String>, msg: impl Into<String>) -> Self {
        Self {
            code: "type",
            suffix: at.into(),
            message: msg.into(),
            dictionary: false,
        }
    }
    fn code(mut self, code: &'static str) -> Self {
        self.code = code;
        self
    }
    fn dictionary(mut self) -> Self {
        self.code = "dict";
        self.dictionary = true;
        self
    }
}

pub fn code_name<'a>(name: &'a str, field: &'a Value) -> &'a str {
    field["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
}
pub fn code_conflict(code: &str, first: &str, second: &str) -> String {
    format!("Code-facing name '{code}' is used by both '{first}' and '{second}'")
}
pub fn unknown_field<'a>(
    name: &str,
    target: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> String {
    format!(
        "Unknown field '{name}': add it to the catalog (spec.events.payload.schema) or to spec.targets.all/{target}.schema{}",
        suggestion(name, candidates)
    )
}
pub fn deprecated(meta: &Value) -> bool {
    !meta["deprecated"].is_null() && meta["deprecated"] != false
}
pub fn presence(field: &Value, policy_applies: bool) -> Option<&'static str> {
    if field.get("value").is_some() {
        return Some("it has a fixed value");
    }
    if !policy_applies {
        return None;
    }
    match text(&field["policy"]) {
        "restricted" => Some("its policy is 'restricted'"),
        "fixed" => Some("its policy is 'fixed'"),
        _ => None,
    }
}
pub fn always(name: &str, reason: &str) -> String {
    format!("Field '{name}' is always present ({reason}); remove required: false")
}
fn check_item(
    value: &Value,
    items: &Value,
    at: &str,
    dicts: &Dictionaries,
    out: &mut Vec<Problem>,
) {
    let ty = text(&items["type"]);
    if matches!(ty, "string" | "boolean" | "number" | "integer") {
        if !matches_type(ty, value) {
            out.push(Problem::new(
                at,
                format!("Expected {ty} item, got {}", kind(value)),
            ));
            return;
        }
        out.extend(
            super::constraints::failures(value, items)
                .into_iter()
                .map(|(code, message)| Problem::new(at, message).code(code)),
        )
    }
    let members = array(&items["enum"]);
    if !members.is_empty() && !members.contains(value) {
        out.push(
            Problem::new(
                at,
                format!("Item value '{}' is not in allowed enum", display(value)),
            )
            .code("enum"),
        )
    }
    if let Some(name) = items["dict"].as_str()
        && dicts
            .get(name)
            .is_some_and(|values| !values.contains(value))
    {
        out.push(
            Problem::new(
                at,
                format!(
                    "Item value '{}' is not in dictionary '{name}'",
                    display(value)
                ),
            )
            .dictionary(),
        )
    }
}
pub fn value_problems(value: &Value, field: &Value, dicts: &Dictionaries) -> Vec<Problem> {
    bounded_problems(value, field, dicts, usize::MAX)
}

/// Stop building diagnostic messages once a hit has enough evidence.
/// Plan validation uses the unbounded variant to preserve all diagnostics.
pub(crate) fn bounded_problems(
    value: &Value,
    field: &Value,
    dicts: &Dictionaries,
    limit: usize,
) -> Vec<Problem> {
    let ty = text(&field["type"]);
    let mut out = vec![];
    if let Some(values) = value.as_array() {
        if !ty.is_empty() && ty != "array" {
            return vec![Problem::new("", format!("Expected {ty} value, got array"))];
        }
        if let Some(n) = crate::model::numbers::count(&field["minItems"])
            && (values.len() as u64) < n
        {
            out.push(Problem::new("", format!("Expected minItems {n}")).code("minItems"))
        }
        if let Some(n) = crate::model::numbers::count(&field["maxItems"])
            && (values.len() as u64) > n
        {
            out.push(Problem::new("", format!("Expected maxItems {n}")).code("maxItems"))
        }
        if field["uniqueItems"] == true
            && values.iter().collect::<HashSet<_>>().len() != values.len()
        {
            out.push(Problem::new("", "Expected uniqueItems").code("uniqueItems"))
        }
        for (i, v) in values.iter().enumerate() {
            if out.len() >= limit {
                break;
            }
            let at = format!("[{i}]");
            if v.is_null() {
                out.push(Problem::new(
                    at,
                    "Array items must be scalar (null is not allowed)",
                ))
            } else if v.is_array() || v.is_object() {
                out.push(Problem::new(at, "Array items must be scalar, got object"))
            } else if field["items"].is_object() {
                check_item(v, &field["items"], &at, dicts, &mut out)
            }
        }
        return out;
    }
    if value.is_null() || value.is_object() {
        out.push(Problem::new(
            "",
            format!("Expected scalar value, got {}", kind(value)),
        ))
    } else if ty == "array" {
        out.push(Problem::new("", "Expected array value"))
    } else if matches!(ty, "string" | "boolean" | "number" | "integer") && !matches_type(ty, value)
    {
        out.push(Problem::new(
            "",
            format!("Expected {ty} value, got {}", kind(value)),
        ))
    } else {
        out.extend(
            super::constraints::failures(value, field)
                .into_iter()
                .map(|(code, message)| Problem::new("", message).code(code)),
        )
    }
    out
}
pub fn examples(value: &Value, field: &Value, dicts: &Dictionaries) -> Vec<Problem> {
    let mut out = value_problems(value, field, dicts);
    if let Some(fixed) = field.get("value") {
        if fixed != value {
            out.push(Problem::new(
                "",
                format!(
                    "Example {} is not the fixed value {}",
                    literal(value),
                    literal(fixed)
                ),
            ))
        }
    } else if let Some((members, dictionary)) = allowed(field, dicts)
        && !members.contains(value)
    {
        out.push(if let Some(name) = dictionary {
            Problem::new(
                "",
                format!("Example {} is not in dictionary '{name}'", literal(value)),
            )
            .dictionary()
        } else {
            Problem::new(
                "",
                format!(
                    "Example {} is not in allowed enum: {}",
                    literal(value),
                    list(members)
                ),
            )
        })
    }
    out
}
pub fn typed_keywords(name: &str, written: &Value, effective: &Value) -> Vec<Problem> {
    let mut out = vec![];
    let Some(ty) = effective["type"].as_str() else {
        return out;
    };
    if ty == "array" {
        for k in ["enum", "dict"] {
            if written.get(k).is_some() {
                out.push(Problem::new(
                    format!(".{k}"),
                    format!("{k} is not allowed on an array field: use items.{k}"),
                ))
            }
        }
    }
    for (definition, ty, prefix, unit, label) in [
        (written, ty, "", "fields", "type"),
        (
            &written["items"],
            text(&effective["items"]["type"]),
            ".items",
            "items",
            "item type",
        ),
    ] {
        if ty.is_empty() {
            continue;
        }
        for (keywords, valid, applies) in [
            (&PORTABLE[..4], ty == "string", "string"),
            (
                &PORTABLE[4..],
                matches!(ty, "number" | "integer"),
                "number and integer",
            ),
            (
                &["items", "minItems", "maxItems", "uniqueItems"][..],
                ty == "array" || unit == "items",
                "array",
            ),
        ] {
            if valid {
                continue;
            }
            for k in keywords {
                if definition.get(*k).is_some() {
                    out.push(Problem::new(
                        format!("{prefix}.{k}"),
                        format!(
                            "{k} applies only to {applies} {unit} (the {label} of '{name}' is {ty})"
                        ),
                    ))
                }
            }
        }
        if ty != "array" {
            break;
        }
    }
    out
}
pub fn unknown_keywords(written: &Value) -> Vec<Problem> {
    let mut result = vec![];
    for (definition, prefix) in [(written, ""), (&written["items"], ".items")] {
        for (key, _) in entries(definition) {
            if key.starts_with("x-") || matches!(key.as_str(), "<<" | "valueRequired") {
                continue;
            }
            let item = !prefix.is_empty();
            // The profile-specific raw document has already gone through its
            // schema. These members exist only in the resolved December view.
            if matches!(
                key.as_str(),
                "typeId"
                    | "typeLimits"
                    | "typeParents"
                    | "titleFrom"
                    | "properties"
                    | "template"
                    | "fragments"
                    | "title"
                    | "description"
                    | "example"
            ) {
                continue;
            }
            if !field_keywords(item).any(|k| k == key) {
                result.push(Problem::new(
                    format!("{prefix}.{key}"),
                    format!(
                        "Unknown keyword '{key}'{}",
                        suggestion(key, field_keywords(item))
                    ),
                ))
            }
        }
    }
    result
}
pub fn pii_problems(
    pii: &Value,
    config: &Value,
    required: bool,
    written: Option<&Value>,
    dicts: &Dictionaries,
) -> Vec<Problem> {
    let mut out = vec![];
    if required {
        for name in ["kind", "masker"] {
            if config[name]["required"] == true && !pii[name].is_string() {
                out.push(Problem::new(
                    format!(".pii.{name}"),
                    format!("pii.{name} is required"),
                ))
            }
        }
    }
    for (name, def, reserved) in ["kind", "masker"]
        .into_iter()
        .map(|k| (k, &config[k], true))
        .chain(entries(&config["schema"]).map(|(k, v)| (k.as_str(), v, false)))
    {
        if !def.is_object() {
            continue;
        }
        let at = format!(".pii.{name}");
        let Some(v) = pii.get(name) else {
            if !reserved && required && def["required"] == true {
                out.push(Problem::new(
                    &at,
                    format!("Required pii metadata '{name}' is missing"),
                ))
            }
            continue;
        };
        if written.is_some_and(|w| w.get(name).is_none()) {
            continue;
        }
        let ty = if reserved {
            "string"
        } else {
            text(&def["type"])
        };
        if !matches_type(ty, v) {
            out.push(Problem::new(
                &at,
                if reserved {
                    format!("pii.{name} must be a string")
                } else {
                    format!(
                        "Expected {ty}, got {}",
                        if v.is_array() || v.is_null() {
                            "object"
                        } else {
                            kind(v)
                        }
                    )
                },
            ));
            continue;
        }
        let choices = array(&def["enum"]);
        if !choices.is_empty() && !choices.contains(v) {
            let label = if reserved {
                format!("pii.{name} ")
            } else {
                String::new()
            };
            out.push(Problem::new(
                &at,
                format!("Value '{}' is not in allowed {label}enum", display(v)),
            ))
        }
        if let Some(key) = def["dict"].as_str()
            && dicts.get(key).is_some_and(|vs| !vs.contains(v))
        {
            out.push(
                Problem::new(
                    &at,
                    format!("Value '{}' is not in dictionary '{key}'", display(v)),
                )
                .dictionary(),
            )
        }
        out.extend(
            portable(v, def)
                .into_iter()
                .map(|message| Problem::new(&at, message)),
        )
    }
    out
}

#[derive(Serialize, Debug)]
pub struct BaseIssue {
    pub path: String,
    pub message: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dictionary: bool,
}
fn add(out: &mut Vec<BaseIssue>, site: &str, problems: Vec<Problem>) {
    out.extend(problems.into_iter().map(|p| BaseIssue {
        path: format!("{site}{}", p.suffix),
        message: p.message,
        dictionary: p.dictionary,
    }))
}
fn push(out: &mut Vec<BaseIssue>, site: &str, message: String) {
    out.push(BaseIssue {
        path: site.into(),
        message,
        dictionary: false,
    })
}

pub fn analyze_base(config: &Value, dicts: &Dictionaries) -> Vec<BaseIssue> {
    let mut out = vec![];
    let mut checked = HashSet::new();
    let pii = &config["spec"]["events"]["pii"];
    let targets = target_ids(config);
    for target in ["all"]
        .into_iter()
        .chain(targets.iter().copied().filter(|t| *t != "all"))
    {
        let base = Base::new(config, target, dicts);
        for p in base.problems {
            out.push(BaseIssue {
                path: p.path.unwrap_or_default(),
                message: p.message,
                dictionary: p.dictionary,
            })
        }
        for site in base.sites {
            let (at, name, w, m) = (&site.path, &site.name, &site.written, &site.merged);
            add(
                &mut out,
                at,
                typed_keywords(name, w, &base.fields[name].field),
            );
            if !checked.insert(at.clone()) {
                continue;
            }
            add(&mut out, at, unknown_keywords(w));
            if let Some(p) = w.get("policy")
                && policy(p).is_none()
            {
                push(
                    &mut out,
                    &format!("{at}.policy"),
                    format!(
                        "Invalid policy '{}': expected specified, restricted or fixed",
                        display(p)
                    ),
                )
            }
            if w["required"] == false
                && let Some(reason) = presence(w, true)
            {
                push(&mut out, at, always(name, reason))
            }
            if let Some(v) = w.get("value") {
                add(
                    &mut out,
                    &format!("{at}.value"),
                    value_problems(v, m, dicts),
                )
            }
            for (written, effective, prefix) in [(w, m, ""), (&w["items"], &m["items"], ".items")] {
                if effective.is_object() && effective["type"] != "array" {
                    for (i, v) in array(&written["enum"]).iter().enumerate() {
                        add(
                            &mut out,
                            &format!("{at}{prefix}.enum[{i}]"),
                            value_problems(v, effective, dicts),
                        )
                    }
                }
            }
            if let Some(v) = w.get("example") {
                add(&mut out, &format!("{at}.example"), examples(v, m, dicts))
            }
            if pii.is_object() && w["pii"].is_object() && m["pii"].is_object() {
                add(
                    &mut out,
                    at,
                    pii_problems(&m["pii"], pii, true, None, dicts),
                )
            }
        }
        if target == "all" && !targets.is_empty() {
            continue;
        }
        let mut names: HashMap<&str, &str> = HashMap::new();
        for (name, field) in &base.fields {
            let first = &field.sites[0];
            if field.field.get("type").is_none() {
                push(
                    &mut out,
                    first,
                    format!(
                        "Field '{name}' has no type: give it a type in the catalog or in spec.targets"
                    ),
                )
            } else if field.field["type"] == "array" && field.field["items"].get("type").is_none() {
                push(
                    &mut out,
                    &format!("{first}.items"),
                    format!(
                        "Field '{name}' has no items.type: give its items a type in the catalog or in spec.targets"
                    ),
                )
            }
            if field.common {
                let code = code_name(name, &field.field);
                if let Some(prev) = names.get(code) {
                    push(
                        &mut out,
                        field.sites.last().unwrap(),
                        code_conflict(code, prev, name),
                    )
                } else {
                    names.insert(code, name.as_str());
                }
            }
        }
    }
    let mut seen = HashSet::new();
    out.retain(|p| seen.insert((p.path.clone(), p.message.clone())));
    out
}
