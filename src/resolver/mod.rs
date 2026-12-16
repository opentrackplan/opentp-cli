//! Resolve selectors once per event. Keep version inheritance separate from
//! field narrowing so diagnostics can point to the definition that was written.
pub mod layers;
use crate::{
    diagnostics::Issue,
    model::{Dictionaries, entries, strings},
};
use indexmap::IndexMap;
use layers::{Base, BaseField, Problem, fields, layer_merge, ref_merge, target_ids};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub const UNVERSIONED: &str = "__unversioned__";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub key: String,
    #[serde(rename = "$ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    pub schema: Arc<Value>,
    pub own_schema: Arc<Value>,
    pub written_path: String,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub target: String,
    pub current: String,
    pub aliases: IndexMap<String, String>,
    pub versions: Arc<IndexMap<String, Version>>,
    pub version_order: Vec<String>,
}
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    pub targets: IndexMap<String, Target>,
    pub issues: Vec<Issue>,
    pub covered: Vec<String>,
}

struct Scope<'a> {
    current: &'a str,
    aliases: IndexMap<&'a str, &'a str>,
    versions: IndexMap<&'a str, &'a Value>,
}
impl<'a> Scope<'a> {
    fn parse(value: &'a Value, at: &str, issues: &mut Vec<Issue>) -> Self {
        let mut scope = Scope {
            current: UNVERSIONED,
            aliases: IndexMap::new(),
            versions: IndexMap::new(),
        };
        if value["schema"].is_object() {
            scope.versions.insert(UNVERSIONED, value);
        } else if let Some(current) = value["current"].as_str() {
            scope.current = current;
            for (key, def) in entries(value) {
                if key == "current" {
                    continue;
                }
                if let Some(alias) = def.as_str() {
                    scope.aliases.insert(key, alias);
                } else if def["schema"].is_object() {
                    scope.versions.insert(key, def);
                } else {
                    issues.push(Issue::new(
                        format!("{at}.{key}"),
                        "Invalid version entry: expected string alias or {schema,...}",
                    ))
                }
            }
        } else {
            issues.push(Issue::new(
                at,
                "Invalid target payload: expected {schema,...} or {current,...}",
            ))
        }
        scope
    }
    fn local(&self, name: &'a str) -> Result<&'a str, String> {
        let mut seen = HashSet::new();
        let mut key = name;
        while !self.versions.contains_key(key) {
            if !seen.insert(key) {
                return Err(format!("Alias cycle detected at '{key}'"));
            }
            key = *self
                .aliases
                .get(key)
                .ok_or_else(|| format!("Reference '{name}' does not resolve to a version key"))?;
        }
        Ok(key)
    }
}

type Id<'a> = (&'a str, &'a str);
struct References<'a> {
    scopes: IndexMap<&'a str, Scope<'a>>,
    dicts: &'a Dictionaries,
    issues: Vec<Issue>,
    external: HashMap<Id<'a>, Arc<Value>>,
}

fn split<'a>(selector: &'a str, name: &'a str) -> Option<Id<'a>> {
    if let Some((s, k)) = name.split_once("::") {
        let (s, k) = (s.trim(), k.trim());
        return (!s.is_empty() && !k.is_empty()).then_some((s, k));
    }
    Some((selector, name))
}

impl<'a> References<'a> {
    fn external_id(&self, mut id: Id<'a>) -> Result<Id<'a>, String> {
        let mut seen = HashSet::new();
        loop {
            let (selector, name) = id;
            if !seen.insert(id) {
                return Err(format!("Alias cycle detected at '{selector}::{name}'"));
            }
            let scope = self
                .scopes
                .get(selector)
                .ok_or_else(|| format!("Unknown target selector '{selector}'"))?;
            if scope.versions.contains_key(name) {
                return Ok(id);
            }
            let next = scope.aliases.get(name).ok_or_else(|| {
                format!("Reference '{selector}::{name}' does not resolve to a version key")
            })?;
            id = split(selector, next).ok_or_else(|| format!("Invalid reference '{next}'"))?;
        }
    }

    /// Follow the chain iteratively. Large generated histories must not exhaust
    /// the thread stack. External references have a separate cache and scope.
    fn schema(&mut self, start: Id<'a>, local: &mut HashMap<Id<'a>, Arc<Value>>) -> Arc<Value> {
        let mut id = start;
        let mut remote = false;
        let mut stack = vec![];
        let mut seen = HashSet::new();
        let mut chain = Vec::new();
        let mut result = loop {
            let (s, k) = id;
            let cache = if remote { &self.external } else { &*local };
            if let Some(value) = cache.get(&id) {
                break value.clone();
            }
            let scope = &self.scopes[s];
            let def = scope.versions[k];
            let own = Arc::new(fields(&def["schema"]));
            let at = format!("payload.{s}.{k}");
            let path = format!("{at}.$ref");
            if !seen.insert(id) {
                self.issues.push(Issue::new(
                    path,
                    format!("Cycle detected in $ref: {}", stack.join(" -> ")),
                ));
                break own;
            }
            stack.push(if remote {
                format!("{s}::{k}")
            } else {
                k.to_owned()
            });
            chain.push((id, remote, own, at));
            let Some(r) = def.get("$ref") else {
                break Arc::new(Value::Null);
            };
            let Some(r) = r.as_str().filter(|r| !r.is_empty()) else {
                self.issues.push(Issue::new(path, "$ref must be a string"));
                break Arc::new(Value::Null);
            };
            let next = if remote || r.contains("::") {
                let Some(parsed) = split(s, r) else {
                    let suffix = if remote { " or '<versionOrAlias>'" } else { "" };
                    self.issues.push(Issue::new(
                        path,
                        format!(
                            "Invalid $ref '{r}'. Expected '<target>::<versionOrAlias>'{suffix}"
                        ),
                    ));
                    break Arc::new(Value::Null);
                };
                let parsed = match self.external_id(parsed) {
                    Ok(v) => v,
                    Err(e) => {
                        self.issues.push(Issue::new(path, e));
                        break Arc::new(Value::Null);
                    }
                };
                if !remote {
                    remote = true;
                    seen.clear();
                    stack.clear();
                }
                parsed
            } else {
                match scope.local(r) {
                    Ok(name) => (s, name),
                    Err(_) => {
                        self.issues.push(Issue::new(
                            &path,
                            format!("Reference '{r}' does not resolve to a version key"),
                        ));
                        self.issues
                            .push(Issue::new(path, format!("Unknown $ref target '{r}'")));
                        break Arc::new(Value::Null);
                    }
                }
            };
            if id == next && !seen.is_empty() {
                break Arc::new(Value::Null);
            }
            id = next;
        };
        for (id, remote, own, at) in chain.into_iter().rev() {
            if result.is_null() {
                result = own
            } else {
                result = Arc::new(ref_merge(&result, &own, &at, self.dicts, &mut self.issues));
            }
            if remote {
                self.external.insert(id, result.clone());
            } else {
                local.insert(id, result.clone());
            }
        }
        result
    }
    fn target(&mut self, s: &'a str, implicit: bool) -> Option<Target> {
        let scope = &self.scopes[s];
        let mut aliases = IndexMap::new();
        for (name, r) in &scope.aliases {
            match scope.local(r) {
                Ok(k) => {
                    aliases.insert(name.to_string(), k.to_string());
                }
                Err(e) => self
                    .issues
                    .push(Issue::new(format!("payload.{s}.aliases.{name}"), e)),
            }
        }
        let current = match scope.local(scope.current) {
            Ok(k) => k.to_owned(),
            Err(e) => {
                self.issues
                    .push(Issue::new(format!("payload.{s}.current"), e));
                return None;
            }
        };
        let mut versions = IndexMap::new();
        let mut cache = HashMap::new();
        let prefix = if implicit {
            "payload".to_string()
        } else {
            format!("payload.{s}")
        };
        let keys: Vec<_> = scope.versions.keys().copied().collect();
        for k in keys {
            let def = self.scopes[s].versions[k];
            let schema = self.schema((s, k), &mut cache);
            let own_schema = if def.get("$ref").is_some() {
                Arc::new(fields(&def["schema"]))
            } else {
                schema.clone()
            };
            let written_path = if k == UNVERSIONED {
                format!("{prefix}.schema")
            } else {
                format!("{prefix}.{k}.schema")
            };
            versions.insert(
                k.to_owned(),
                Version {
                    key: k.into(),
                    reference: def.get("$ref").cloned(),
                    meta: def.get("meta").cloned(),
                    schema,
                    own_schema,
                    written_path,
                },
            );
        }
        Some(Target {
            target: String::new(),
            current,
            aliases,
            version_order: versions.keys().cloned().collect(),
            versions: Arc::new(versions),
        })
    }
}
pub fn resolve(payload: &Value, config: &Value, dicts: &Dictionaries) -> Resolved {
    let mut refs = References {
        scopes: IndexMap::new(),
        dicts,
        issues: vec![],
        external: HashMap::new(),
    };
    let groups = &config["spec"]["events"]["payload"]["targets"];
    let all = target_ids(config);
    let implicit = payload["schema"].is_object() || payload["current"].is_string();
    let selectors: Vec<_> = if implicit {
        vec![("all", payload)]
    } else {
        entries(payload).map(|(k, v)| (k.as_str(), v)).collect()
    };
    if !payload.is_object() {
        refs.issues
            .push(Issue::new("payload", "Invalid payload: expected object"))
    } else if selectors.is_empty() {
        refs.issues.push(Issue::new(
            "payload",
            "Payload is empty: expected 'schema' or target selectors",
        ))
    }
    let mut mapping = IndexMap::new();
    let mut conflicts = vec![];
    for (s, value) in selectors {
        let at = format!("payload.{s}");
        refs.scopes
            .insert(s, Scope::parse(value, &at, &mut refs.issues));
        let targets: indexmap::IndexSet<_> = if groups[s].is_array() {
            strings(&groups[s]).filter(|t| all.contains(t)).collect()
        } else if all.contains(s) {
            [s].into_iter().collect()
        } else {
            refs.issues.push(Issue::new(at,format!("Unknown target selector '{s}'. Define it in spec.events.payload.targets or include it in targets.all.")));
            continue;
        };
        if targets.is_empty() {
            refs.issues.push(Issue::new(at,format!("Target selector '{s}' does not cover any target listed in spec.events.payload.targets.all")))
        }
        for t in targets {
            if let Some(first) = mapping.get(t) {
                conflicts.push(Issue::new(format!("payload.{t}"),format!("Target '{t}' is covered by both '{first}' and '{s}'. Each target must be covered at most once.")))
            } else {
                mapping.insert(t, s);
            }
        }
    }
    refs.issues.extend(conflicts);
    let mut cache = HashMap::new();
    let mut result = Resolved::default();
    for t in all {
        let Some(&s) = mapping.get(t) else { continue };
        result.covered.push(t.into());
        if let Some(mut target) = cache
            .entry(s)
            .or_insert_with(|| refs.target(s, implicit))
            .clone()
        {
            target.target = t.to_owned();
            result.targets.insert(t.to_owned(), target);
        }
    }
    let mut seen = HashSet::new();
    result.issues = refs
        .issues
        .into_iter()
        .filter(|i| seen.insert((i.path.clone(), i.message.clone())))
        .collect();
    result
}
pub struct Effective<'a> {
    pub field: Cow<'a, Value>,
    pub base: Option<&'a BaseField>,
    pub event: Option<&'a Value>,
    pub problems: Vec<Problem>,
}
impl Effective<'_> {
    pub fn layers(&self) -> Vec<&'static str> {
        let mut names = vec![];
        if let Some(base) = self.base {
            for site in &base.sites {
                names.push(if site.starts_with(layers::CATALOG) {
                    "catalog"
                } else if site.starts_with("spec.targets.all.") {
                    "all"
                } else {
                    "target"
                })
            }
        }
        if self.event.is_some() {
            names.push("event")
        }
        names
    }
}
pub type Fields<'a> = IndexMap<&'a str, Effective<'a>>;
pub fn effective<'a>(schema: &'a Value, base: &'a Base, dicts: &Dictionaries) -> Fields<'a> {
    let mut fields = IndexMap::new();
    for (name, b) in &base.fields {
        if b.common {
            fields.insert(
                name.as_str(),
                Effective {
                    field: Cow::Borrowed(&b.field),
                    base: Some(b),
                    event: None,
                    problems: vec![],
                },
            );
        }
    }
    for (name, v) in entries(schema) {
        let b = base.fields.get(name);
        let (field, problems) = match b {
            Some(b) => {
                let merged = layer_merge(Some(&b.field), v, true, dicts);
                (Cow::Owned(merged.field), merged.problems)
            }
            None => (Cow::Borrowed(v), vec![]),
        };
        fields.insert(
            name,
            Effective {
                field,
                base: b,
                event: Some(v),
                problems,
            },
        );
    }
    fields
}
pub type Bases = IndexMap<String, Base>;
pub fn bases(config: &Value, dicts: &Dictionaries) -> Bases {
    target_ids(config)
        .into_iter()
        .map(|t| (t.to_owned(), Base::new(config, t, dicts)))
        .collect()
}
impl Resolved {
    pub fn export(&self, bases: &Bases, dicts: &Dictionaries) -> Value {
        let mut targets = json!({});
        for (t, target) in &self.targets {
            let mut versions = json!({});
            let mut layers = json!({});
            for (k, v) in target.versions.iter() {
                let fields = effective(&v.schema, &bases[t], dicts);
                versions[k] = json!({});
                layers[k] = json!({});
                for (key, entry) in fields {
                    layers[k][key] = json!(entry.layers());
                    versions[k][key] = entry.field.into_owned();
                }
            }
            targets[t] = json!({"target":t,"current":target.current,"aliases":target.aliases,"versions":versions,"layers":layers});
        }
        targets
    }
}
