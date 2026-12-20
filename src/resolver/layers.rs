//! Merging between versions is an override. Merging across the catalog, common
//! fields and event is narrowing and records why a conflicting value was rejected.
use crate::{
    diagnostics::Issue,
    model::{Dictionaries, Object, array, display, entries, numbers::literal, strings, text},
};
use indexmap::{IndexMap, IndexSet};
use serde::Serialize;
use serde_json::Value;

pub const CATALOG: &str = "spec.events.payload.schema";
pub const POLICIES: &[&str] = &["specified", "restricted", "fixed"];
const RESTRICTIONS: [&str; 3] = ["value", "enum", "dict"];
pub fn policy(v: &Value) -> Option<usize> {
    POLICIES.iter().position(|k| v == *k)
}
pub fn target_ids(config: &Value) -> IndexSet<&str> {
    strings(&config["spec"]["events"]["payload"]["targets"]["all"]).collect()
}
pub fn list<'a>(values: impl IntoIterator<Item = &'a Value>) -> String {
    format!(
        "[{}]",
        values
            .into_iter()
            .map(display)
            .collect::<Vec<_>>()
            .join(", ")
    )
}
pub fn fields(schema: &Value) -> Value {
    Value::Object(
        entries(schema)
            .filter(|(_, v)| v.is_object())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}
pub fn allowed<'a>(
    field: &'a Value,
    dicts: &'a Dictionaries,
) -> Option<(&'a [Value], Option<&'a str>)> {
    let members = array(&field["enum"]);
    if !members.is_empty() {
        return Some((members, None));
    }
    let name = field["dict"].as_str()?;
    dicts
        .get(name)
        .map(|values| (values.as_slice(), Some(name)))
}
fn permits(field: &Value, example: &Value, dicts: &Dictionaries) -> bool {
    if let Some(value) = field.get("value") {
        return value == example;
    }
    allowed(field, dicts).is_none_or(|(set, _)| set.contains(example))
}
pub fn example_allowed(field: &Value, example: &Value, dicts: &Dictionaries) -> bool {
    permits(field, example, dicts)
        && (field.get("value").is_some()
            || !field["items"].is_object()
            || array(example)
                .iter()
                .all(|v| permits(&field["items"], v, dicts)))
}
fn remove(v: &mut Value, key: &str) {
    if let Some(obj) = v.as_object_mut() {
        obj.shift_remove(key);
    }
}
fn combine(earlier: &Value, later: &Value) -> Value {
    if let (Some(a), Some(b)) = (earlier.as_object(), later.as_object()) {
        let mut result = a.clone();
        result.extend(b.clone());
        Value::Object(result)
    } else {
        later.clone()
    }
}
pub fn restriction(written: &Value) -> Option<&'static str> {
    RESTRICTIONS.into_iter().find(|k| written.get(*k).is_some())
}
fn keep_restriction(merged: &mut Value, written: &Value) {
    if let Some(key) = restriction(written) {
        for k in RESTRICTIONS {
            if k != key {
                remove(merged, k)
            }
        }
    }
}
pub fn ref_merge(
    base: &Value,
    next: &Value,
    at: &str,
    dicts: &Dictionaries,
    issues: &mut Vec<Issue>,
) -> Value {
    let mut result = fields(base);
    for (name, field) in entries(next) {
        if let Some(old) = base.get(name) {
            if old["type"].is_string() && field["type"].is_string() && old["type"] != field["type"]
            {
                issues.push(Issue::new(
                    format!("{at}.schema.{name}"),
                    format!(
                        "Field type conflict: base '{}' vs override '{}'",
                        display(&old["type"]),
                        display(&field["type"])
                    ),
                ));
            }
            if old["required"] == true && field["required"] == false {
                issues.push(Issue::new(
                    format!("{at}.schema.{name}"),
                    "Cannot weaken required field (base required=true, override required=false)",
                ))
            }
            let mut merged = combine(old, field);
            for k in ["checks", "pii"] {
                if let Some(new) = field.get(k) {
                    merged[k] = combine(&old[k], new)
                }
            }
            if field.get("properties").is_some() && old["properties"].is_object() {
                merged["properties"] = ref_merge(
                    &old["properties"],
                    &field["properties"],
                    &format!("{at}.schema.{name}.properties"),
                    dicts,
                    issues,
                );
            }
            if field["items"]["properties"].is_object() && old["items"].is_object() {
                let mut item = combine(&old["items"], &field["items"]);
                item["properties"] = ref_merge(
                    &old["items"]["properties"],
                    &field["items"]["properties"],
                    &format!("{at}.schema.{name}.items.properties"),
                    dicts,
                    issues,
                );
                merged["items"] = item;
            }
            let mut problems = vec![];
            invariants(old, field, &mut merged, &mut problems);
            for p in problems {
                issues.push(
                    Issue::new(format!("{at}.schema.{name}.{}", p.keyword), p.message)
                        .with_rule(p.rule),
                )
            }
            keep_restriction(&mut merged, field);
            if (restriction(field).is_some() || field.get("items").is_some())
                && field.get("example").is_none()
                && let Some(example) = merged.get("example")
                && !example_allowed(&merged, example, dicts)
            {
                remove(&mut merged, "example")
            }
            result[name] = merged;
        } else {
            result[name] = field.clone()
        }
    }
    result
}

#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    pub keyword: String,
    pub message: String,
    pub rule: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dictionary: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}
impl Problem {
    fn new(keyword: &str, rule: &'static str, message: impl Into<String>) -> Self {
        Self {
            keyword: keyword.to_owned(),
            rule,
            message: message.into(),
            dictionary: false,
            path: None,
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Merged {
    pub field: Value,
    pub problems: Vec<Problem>,
}

fn check_restriction(
    base: &Value,
    written: &Value,
    key: &str,
    at: &str,
    dicts: &Dictionaries,
) -> Option<Problem> {
    let value = &written[key];
    let kw = format!("{at}{key}");
    if let Some(fixed) = base.get("value") {
        let reason = match key {
            "value" if value == fixed => return None,
            "value" => format!(
                "Cannot change the fixed value {} to {}",
                literal(fixed),
                literal(value)
            ),
            "enum" => format!(
                "Cannot replace the fixed value {} with an enum",
                literal(fixed)
            ),
            _ => format!(
                "Cannot replace the fixed value {} with a dictionary",
                literal(fixed)
            ),
        };
        return Some(Problem::new(&kw, "fixed", reason));
    }
    if key == "dict" && &base["dict"] == value {
        return None;
    }
    let (set, source) = allowed(base, dicts)?;
    let message = if key == "value" {
        if set.contains(value) {
            return None;
        }
        if let Some(name) = source {
            format!("Value '{}' is not in dictionary '{name}'", display(value))
        } else {
            format!(
                "Value {} is not in allowed enum: {}",
                literal(value),
                list(set)
            )
        }
    } else {
        let values = if key == "enum" {
            value.as_array()?
        } else {
            dicts.get(value.as_str()?)?
        };
        let extra: Vec<_> = values.iter().filter(|v| !set.contains(v)).collect();
        if extra.is_empty() {
            return None;
        }
        let origin = if let Some(name) = source {
            format!("dictionary '{name}'")
        } else if key == "enum" {
            format!("spec enum: {}", list(set))
        } else {
            format!("base enum {}", list(set))
        };
        if key == "enum" {
            format!("Enum values {} are not in {origin}", list(extra))
        } else {
            format!(
                "Dictionary '{}' has values {} that are not in {origin}",
                display(value),
                list(extra)
            )
        }
    };
    let named = base["typeId"].is_string();
    let message = if named {
        message
            .replace("dictionary '", "type '")
            .replace("Dictionary '", "Type '")
    } else {
        message
    };
    let mut p = Problem::new(
        &kw,
        if named { "typeConflict" } else { "narrowing" },
        message,
    );
    p.dictionary = source.is_some() || key == "dict";
    Some(p)
}

fn invariants(old: &Value, new: &Value, result: &mut Value, problems: &mut Vec<Problem>) {
    if let Some(id) = old["typeId"].as_str() {
        if new["type"].is_string()
            && new["typeId"] != id
            && !strings(&new["typeParents"]).any(|p| p == id)
        {
            problems.push(Problem::new(
                "type",
                "typeConflict",
                format!(
                    "Type '{}' must explicitly refine '{id}'",
                    new["typeId"].as_str().unwrap_or(text(&new["type"]))
                ),
            ));
        }
        if old.get("template").is_some()
            && new.get("template").is_some()
            && (old["template"] != new["template"] || old["fragments"] != new["fragments"])
        {
            problems.push(Problem::new(
                "template",
                "typeConflict",
                format!("Cannot change the template or captures of '{id}'"),
            ));
        }
    }
    if new.get("title").is_some() && new.get("titleFrom").is_none() {
        remove(result, "titleFrom")
    }
    if new["titleFrom"].is_string() && old.get("title").is_some() && old.get("titleFrom").is_none()
    {
        result["title"] = old["title"].clone();
        remove(result, "titleFrom");
    }
    for (key, limit) in entries(&old["typeLimits"]) {
        let Some(value) = new.get(key) else { continue };
        let weaker = match key.as_str() {
            "minLength" | "minimum" | "exclusiveMinimum" | "minItems" => {
                value.as_f64() < limit.as_f64()
            }
            "maxLength" | "maximum" | "exclusiveMaximum" | "maxItems" => {
                value.as_f64() > limit.as_f64()
            }
            "uniqueItems" => limit == true && value != true,
            "checks" => {
                for (id, params) in entries(limit) {
                    if params != false && value.get(id).is_some_and(|p| p != params) {
                        problems.push(Problem::new(
                            &format!("checks.{id}"),
                            "typeConflict",
                            format!("Cannot disable or replace the named check '{id}'"),
                        ));
                    }
                }
                false
            }
            _ => {
                if limit != value {
                    problems.push(Problem::new(
                        key,
                        "typeConflict",
                        format!("Cannot replace named constraint '{key}'"),
                    ));
                }
                false
            }
        };
        if weaker {
            result[key] = limit.clone()
        }
    }
}
fn merge_members(
    old: &Value,
    new: &Value,
    item: bool,
    event: bool,
    dicts: &Dictionaries,
    problems: &mut Vec<Problem>,
) -> (Value, bool) {
    let label = if event { "override" } else { "target" };
    let mut merged = old.clone();
    for (k, v) in entries(new) {
        match k.as_str() {
            "value" | "enum" | "dict" => (),
            "items" | "example" if !item => (),
            "type" if old.get("type").is_some() && &old["type"] != v => {
                let owner = if item { "Item" } else { "Field" };
                problems.push(Problem::new(
                    if item { "items" } else { "" },
                    "type",
                    format!(
                        "{owner} type conflict: base '{}' vs {label} '{}'",
                        display(&old["type"]),
                        display(v)
                    ),
                ))
            }
            "required" if !item && old["required"] == true => {
                if v == false {
                    problems.push(Problem::new("","required",if event{"Cannot weaken required field (base required=true, override required=false)"}else{"Cannot weaken required field in target schema (base required=true, target required=false)"}))
                }
            }
            "policy" if !item => {
                if event || policy(v).is_none() {
                    continue;
                }
                if policy(v) < policy(&old["policy"]) {
                    problems.push(Problem::new(
                        "policy",
                        "policy",
                        format!(
                            "Cannot lower policy '{}' to '{}'",
                            text(&old["policy"]),
                            text(v)
                        ),
                    ))
                } else {
                    merged[k] = v.clone()
                }
            }
            "properties" if old["properties"].is_object() => {
                for (name, child) in entries(v) {
                    let Some(before) = old["properties"].get(name) else {
                        problems.push(Problem::new(
                            &format!("properties.{name}"),
                            "typeConflict",
                            format!("Unknown property '{name}' in field refinement"),
                        ));
                        continue;
                    };
                    let result = layer_merge(Some(before), child, event, dicts);
                    for mut p in result.problems {
                        p.keyword = format!(
                            "properties.{name}{}{}",
                            if p.keyword.is_empty() { "" } else { "." },
                            p.keyword
                        );
                        if p.rule == "narrowing" {
                            p.rule = "typeConflict"
                        }
                        problems.push(p)
                    }
                    merged[k][name] = result.field;
                }
            }
            "checks" | "pii" => merged[k] = combine(&old[k], v),
            _ => merged[k] = v.clone(),
        }
    }
    if old["typeId"].is_string() || old["typeLimits"].is_object() || new["typeId"].is_string() {
        invariants(old, new, &mut merged, problems);
    }
    let narrowed = if let Some(key) = restriction(new) {
        if let Some(problem) =
            check_restriction(old, new, key, if item { "items." } else { "" }, dicts)
        {
            problems.push(problem)
        }
        for name in RESTRICTIONS {
            remove(&mut merged, name)
        }
        merged[key] = new[key].clone();
        true
    } else {
        false
    };
    (merged, narrowed)
}
pub fn layer_merge(old: Option<&Value>, new: &Value, event: bool, dicts: &Dictionaries) -> Merged {
    let mut problems = Vec::new();
    let Some(old) = old.filter(|v| v.is_object()) else {
        let mut field = new.clone();
        if event {
            remove(&mut field, "policy")
        }
        keep_restriction(&mut field, new);
        return Merged { field, problems };
    };
    let (mut field, mut narrowed) = merge_members(old, new, false, event, dicts, &mut problems);
    if let Some(items) = new.get("items") {
        if old["items"].is_object() && items.is_object() {
            let (item, limited) =
                merge_members(&old["items"], items, true, event, dicts, &mut problems);
            field["items"] = item;
            narrowed |= limited;
        } else {
            field["items"] = items.clone()
        }
    }
    if let Some(example) = new.get("example") {
        field["example"] = example.clone()
    } else if narrowed
        && let Some(example) = old.get("example")
        && !example_allowed(&field, example, dicts)
    {
        remove(&mut field, "example")
    }
    Merged { field, problems }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BaseField {
    pub field: Value,
    pub common: bool,
    pub sites: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    pub restricted_after_policy: bool,
    pub fixed_after_policy: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct Site {
    pub path: String,
    pub name: String,
    pub written: Value,
    pub merged: Value,
}
#[derive(Debug, Clone, Serialize, Default)]
pub struct Base {
    #[serde(skip)]
    pub(crate) portable: Option<Value>,
    pub fields: IndexMap<String, BaseField>,
    pub problems: Vec<Problem>,
    pub sites: Vec<Site>,
}
impl Base {
    pub fn new(config: &Value, target: &str, dicts: &Dictionaries) -> Self {
        let spec = &config["spec"];
        let mut base = Self {
            portable: (crate::Spec::of(config) != crate::Spec::September)
                .then(|| spec["checks"].clone()),
            ..Self::default()
        };
        let mut layers = vec![(
            CATALOG.to_owned(),
            &spec["events"]["payload"]["schema"],
            false,
        )];
        for name in ["all"]
            .into_iter()
            .chain((target != "all").then_some(target))
        {
            layers.push((
                format!("spec.targets.{name}.schema"),
                &spec["targets"][name]["schema"],
                true,
            ));
        }
        for (prefix, defs, common) in layers {
            for (name, written) in entries(defs).filter(|(_, v)| v.is_object()) {
                let site = format!("{prefix}.{name}");
                let entry = base.fields.entry(name.clone()).or_default();
                let result = layer_merge(Some(&entry.field), written, false, dicts);
                for mut p in result.problems {
                    p.path = Some(if p.keyword.is_empty() {
                        site.clone()
                    } else {
                        format!("{site}.{}", p.keyword)
                    });
                    base.problems.push(p);
                }
                entry.common |= common;
                entry.sites.push(site.clone());
                entry.field = result.field;
                if let Some(checks) = &base.portable {
                    crate::validation::contract::prune_example(
                        &mut entry.field,
                        written,
                        dicts,
                        checks,
                    );
                }
                if policy(&written["policy"]).is_some()
                    && entry.field["policy"] == written["policy"]
                {
                    entry.policy = Some(text(&written["policy"]).into());
                    entry.fixed_after_policy = false;
                    entry.restricted_after_policy = false;
                } else if entry.policy.is_some() {
                    entry.fixed_after_policy |= written.get("value").is_some();
                    entry.restricted_after_policy |= restriction(written).is_some()
                        && !(written["dict"].is_string()
                            && written["typeId"].is_string()
                            && base
                                .sites
                                .iter()
                                .rev()
                                .find(|s| s.name == *name)
                                .is_some_and(|s| s.merged["typeId"] == written["typeId"]));
                }
                base.sites.push(Site {
                    path: site,
                    name: name.clone(),
                    merged: entry.field.clone(),
                    written: written.clone(),
                });
            }
        }
        base
    }
    pub fn schema(&self) -> Object {
        self.fields
            .iter()
            .map(|(name, entry)| (name.clone(), entry.field.clone()))
            .collect()
    }
}
