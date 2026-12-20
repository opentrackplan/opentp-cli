//! The December registry resolves declarations once in dependency order. A
//! use keeps the nominal ID and borrows finite domains by key in the same
//! immutable pool used by the hit index. Document values remain unexpanded.
use super::layers::layer_merge;
use crate::{
    Spec,
    diagnostics::Issue,
    model::{Dictionaries, entries, text},
    validation::schema::{self, File},
};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

pub const MAX_DEPTH: usize = 64;
const MAX_CHAIN: usize = 96;
const MAX_SHAPE: usize = 32_768;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_PLAN: usize = 96 * 1024 * 1024;

#[derive(Default, Debug)]
pub struct Registry {
    pub declarations: IndexMap<String, Definition>,
    pub consumers: BTreeMap<String, BTreeSet<Use>>,
    // Hot checks inside objects, array items and captures can't rely on
    // top-level recognition. Share one lookup across uses of a large enum.
    pub(crate) membership: HashMap<String, HashSet<Value>>,
    pub(crate) templates: crate::validation::structured::Templates,
}
#[derive(Clone, Debug)]
pub struct Definition {
    pub file: String,
    pub source: Value,
    pub field: Value,
    cost: Cost,
}
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
pub struct Use {
    pub file: String,
    pub segments: Vec<String>,
}
pub type Documents = BTreeMap<String, (String, Value)>;

pub fn builtin(s: &str) -> bool {
    matches!(
        s,
        "string" | "number" | "integer" | "boolean" | "array" | "object"
    )
}
pub fn portable_id(id: &str) -> String {
    id.nfc().flat_map(char::to_lowercase).collect()
}
pub fn valid_id(id: &str) -> bool {
    !id.trim().is_empty()
        && !id.contains('\\')
        && !id.contains('\0')
        && !id.split('/').any(|p| matches!(p, "." | ".." | ""))
        && !id.as_bytes().get(1).is_some_and(|b| *b == b':')
        && !builtin(id)
}

#[derive(Copy, Clone, Debug, Default)]
struct Cost {
    nodes: usize,
    bytes: usize,
    depth: usize,
}
impl Cost {
    fn add(&mut self, other: Self, delta: usize) {
        self.nodes = self.nodes.saturating_add(other.nodes);
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.depth = self.depth.max(other.depth + delta);
    }
    fn check(&self, at: &str) -> Result<(), Issue> {
        if self.nodes > MAX_SHAPE || self.bytes > MAX_BYTES || self.depth > MAX_DEPTH {
            return Err(Issue::new(at,format!("Type expansion exceeds limits ({MAX_DEPTH} levels, {MAX_SHAPE} fields, {MAX_BYTES} bytes)")).with_rule("typeLimit"));
        }
        Ok(())
    }
}

fn visit(v: &Value, path: &mut Vec<String>, f: &mut impl FnMut(&str, &[String])) {
    if let Some(id) = v["type"].as_str().filter(|s| !builtin(s)) {
        path.push("type".into());
        f(id, path);
        path.pop();
    }
    for key in ["properties", "fragments"] {
        for (name, def) in entries(&v[key]) {
            path.extend([key.into(), name.clone()]);
            visit(def, path, f);
            path.truncate(path.len() - 2);
        }
    }
    if let Some(item) = v.get("items") {
        path.push("items".into());
        visit(item, path, f);
        path.pop();
    }
}

impl Registry {
    pub fn from_documents(
        docs: Documents,
        domains: &mut Dictionaries,
        issues: &mut Vec<Issue>,
    ) -> Self {
        let mut registry = Self::default();
        let mut names = BTreeMap::new();
        let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, (file, doc)) in &docs {
            if !valid_id(name) || builtin(&portable_id(name)) {
                issues.push(
                    Issue::new("type", format!("Invalid or reserved type ID '{name}'"))
                        .at(file)
                        .with_rule("nameCollision"),
                );
                continue;
            }
            if let Some(other) = names.insert(portable_id(name), file) {
                issues.push(
                    Issue::new("type", format!("Type file collides with {other}"))
                        .at(file)
                        .with_rule("nameCollision"),
                );
                continue;
            }
            let errors = schema::issues_in(Spec::December, File::Type, doc);
            if !errors.is_empty() {
                issues.extend(errors.into_iter().map(|e| e.at(file)));
                continue;
            }
            let deps = graph.entry(name.clone()).or_default();
            visit(doc, &mut vec![], &mut |id, path| {
                if !docs.contains_key(id) {
                    issues.push(missing(id, &path.join(".")).at(file));
                }
                deps.push(id.to_owned());
                registry
                    .consumers
                    .entry(id.to_owned())
                    .or_default()
                    .insert(Use {
                        file: file.clone(),
                        segments: path.to_vec(),
                    });
            });
        }
        let mut ordered = vec![];
        let mut done = BTreeSet::new();
        // Keep the traversal stack on the heap. Malformed graphs may contain
        // thousands of nodes before an edge returns to an earlier definition.
        for start in graph.keys() {
            if done.contains(start) {
                continue;
            }
            let mut work = vec![(start, 0)];
            let mut active = BTreeSet::from([start]);
            while let Some(&(node, n)) = work.last() {
                let Some(dep) = graph[node].get(n) else {
                    active.remove(node);
                    work.pop();
                    if done.insert(node.clone()) {
                        ordered.push(node.clone())
                    }
                    continue;
                };
                work.last_mut().unwrap().1 += 1;
                if done.contains(dep) || !graph.contains_key(dep) {
                    continue;
                }
                if active.contains(dep) || work.len() >= MAX_CHAIN {
                    let chain = work
                        .iter()
                        .map(|(id, _)| id.as_str())
                        .chain([dep.as_str()])
                        .collect::<Vec<_>>()
                        .join(" -> ");
                    let reason = if active.contains(dep) {
                        "Cyclic type reference"
                    } else {
                        "Type chain exceeds 96 references"
                    };
                    let mut at = String::new();
                    visit(&docs[node].1, &mut vec![], &mut |id, path| {
                        if id == dep {
                            at = path.join(".")
                        }
                    });
                    issues.push(
                        Issue::new(at, format!("{reason}: {chain}"))
                            .with_rule(if active.contains(dep) {
                                "typeCycle"
                            } else {
                                "typeLimit"
                            })
                            .at(&docs[node].0),
                    );
                    return registry;
                }
                active.insert(dep);
                work.push((dep, 0));
            }
        }
        let mut docs = docs;
        let mut budget = MAX_PLAN;
        let mut heights = BTreeMap::<String, usize>::new();
        for name in ordered {
            let (file, source) = docs.remove(&name).unwrap();
            let height = graph[&name]
                .iter()
                .filter_map(|dep| heights.get(dep))
                .max()
                .copied()
                .unwrap_or_default()
                + 1;
            heights.insert(name.clone(), height);
            if height > MAX_CHAIN {
                issues.push(
                    Issue::new("type", "Type chain exceeds 96 references")
                        .with_rule("typeLimit")
                        .at(&file),
                );
                break;
            }
            let mut body = source.clone();
            body.as_object_mut().unwrap().shift_remove("opentp");
            let mut field = match registry.resolve(&body, domains, "type", &mut budget) {
                Ok(f) => f,
                Err(e) => {
                    issues.push(e.at(&file));
                    continue;
                }
            };
            let mut parents = field["typeParents"].as_array().cloned().unwrap_or_default();
            if let Some(id) = field.get("typeId") {
                parents.push(id.clone())
            }
            if !parents.is_empty() {
                field["typeParents"] = Value::Array(parents)
            }
            field["typeId"] = json!(name);
            if let Some(values) = field.as_object_mut().unwrap().shift_remove("enum") {
                // Only declarations own the finite values. An alias without a
                // new domain continues to use its parent's pool entry.
                if let Value::Array(values) = values {
                    if values.len() > 32 {
                        registry
                            .membership
                            .insert(name.clone(), values.iter().cloned().collect());
                    }
                    domains.insert(name.clone(), values);
                }
                field["dict"] = json!(name);
            }
            freeze(&mut field);
            let mut cost = Cost::default();
            shape_cost(&field, 1, &mut cost);
            if let Err(e) = cost.check("type") {
                issues.push(e.at(&file));
                break;
            }
            registry.declarations.insert(
                name,
                Definition {
                    source,
                    field,
                    file,
                    cost,
                },
            );
        }
        registry.declarations.sort_keys();
        registry
    }

    fn cost(&self, raw: &Value, depth: usize, cost: &mut Cost, at: &str) -> Result<(), Issue> {
        if depth > MAX_DEPTH {
            return Err(
                Issue::new(at, "Payload structure exceeds 64 levels").with_rule("typeLimit")
            );
        }
        cost.nodes += 1;
        cost.depth = cost.depth.max(depth);
        if let Some(id) = raw["type"].as_str().filter(|id| !builtin(id)) {
            let Some(d) = self.declarations.get(id) else {
                return Err(missing(id, &format!("{at}.type")));
            };
            cost.add(d.cost, depth - 1);
        }
        cost.check(at)?;
        for k in ["properties", "fragments"] {
            for (_, v) in entries(&raw[k]) {
                self.cost(v, depth + 1, cost, at)?
            }
        }
        if let Some(v) = raw.get("items") {
            self.cost(v, depth + 1, cost, at)?
        }
        Ok(())
    }

    fn resolve(
        &self,
        raw: &Value,
        domains: &Dictionaries,
        at: &str,
        budget: &mut usize,
    ) -> Result<Value, Issue> {
        let mut cost = Cost::default();
        self.cost(raw, 1, &mut cost, at)?;
        let bytes = cost.bytes.saturating_add(cost.nodes * 64);
        *budget = budget.checked_sub(bytes).ok_or_else(|| {
            Issue::new(at, "Expanded plan exceeds type budget").with_rule("typeLimit")
        })?;
        self.expand(raw, domains, at)
    }
    fn expand(&self, raw: &Value, domains: &Dictionaries, at: &str) -> Result<Value, Issue> {
        if !raw.is_object() {
            return Ok(raw.clone());
        }
        let mut overlay = raw.clone();
        for key in ["properties", "fragments"] {
            for (name, child) in entries(&raw[key]) {
                overlay[key][name] = self.expand(child, domains, &format!("{at}.{key}.{name}"))?;
            }
        }
        if let Some(item) = raw.get("items") {
            overlay["items"] = self.expand(item, domains, &format!("{at}.items"))?
        }
        let Some(id) = raw["type"].as_str().filter(|s| !builtin(s)) else {
            return Ok(overlay);
        };
        let d = self
            .declarations
            .get(id)
            .ok_or_else(|| missing(id, &format!("{at}.type")))?;
        overlay.as_object_mut().unwrap().shift_remove("type");
        let merged = layer_merge(Some(&d.field), &overlay, false, domains);
        if let Some(issue) = merged.problems.first() {
            return Err(
                Issue::new(at, format!("{id} ({}): {}", d.file, issue.message))
                    .with_rule("typeConflict"),
            );
        }
        let mut field = merged.field;
        if let Some(title) = raw.get("title") {
            field["title"] = title.clone();
            field.as_object_mut().unwrap().shift_remove("titleFrom");
        } else if field.get("title").is_some() && field.get("titleFrom").is_none() {
            field["titleFrom"] = json!(id)
        }
        Ok(field)
    }

    pub fn prepare_config(
        &mut self,
        config: &mut Value,
        domains: &Dictionaries,
        out: &mut Vec<Issue>,
    ) {
        let spec = &mut config["spec"];
        let mut budget = MAX_PLAN;
        let mut apply = |v: &mut Value, path: Vec<String>, kind: &str| {
            let at = path.join(".");
            visit(v, &mut path.clone(), &mut |id, p| {
                self.consumers.entry(id.into()).or_default().insert(Use {
                    file: "opentp.yaml".into(),
                    segments: p.to_vec(),
                });
            });
            match self.resolve(v, domains, &at, &mut budget) {
                Err(e) => out.push(e.at("opentp.yaml")),
                Ok(def) => {
                    let ty = text(&def["type"]);
                    if (kind == "scalar" && matches!(ty, "array" | "object"))
                        || (kind == "string" && !ty.is_empty() && ty != "string")
                    {
                        out.push(
                            Issue::new(&at, format!("Expected {kind} type, got {ty}"))
                                .with_rule("typeConflict")
                                .at("opentp.yaml"),
                        )
                    }
                    *v = def;
                }
            }
        };
        let mut map = |v: &mut Value, mut path: Vec<String>, kind: &str| {
            if let Some(fields) = v.as_object_mut() {
                for (name, f) in fields {
                    path.push(name.clone());
                    apply(f, path.clone(), kind);
                    path.pop();
                }
            }
        };
        let path = |s: &str| s.split('.').map(str::to_owned).collect::<Vec<_>>();
        let ev = &mut spec["events"];
        map(&mut ev["taxonomy"], path("spec.events.taxonomy"), "scalar");
        if let Some(schema) = ev["payload"].get_mut("schema") {
            map(schema, path("spec.events.payload.schema"), "any")
        }
        if let Some(schema) = ev.get_mut("pii").and_then(|v| v.get_mut("schema")) {
            map(schema, path("spec.events.pii.schema"), "scalar")
        }
        if let Some(targets) = spec.get_mut("targets").and_then(Value::as_object_mut) {
            for (name, t) in targets {
                if let Some(schema) = t.get_mut("schema") {
                    map(
                        schema,
                        vec![
                            "spec".into(),
                            "targets".into(),
                            name.clone(),
                            "schema".into(),
                        ],
                        "any",
                    )
                }
            }
        }
        for k in ["kind", "masker"] {
            if let Some(def) = spec["events"].get_mut("pii").and_then(|v| v.get_mut(k)) {
                apply(def, path(&format!("spec.events.pii.{k}")), "string")
            }
        }
    }
    pub fn prepare_payload(
        &self,
        payload: &Value,
        domains: &Dictionaries,
        issues: &mut Vec<Issue>,
    ) -> Value {
        let mut result = payload.clone();
        let mut budget = MAX_PLAN;
        let mut apply = |s: &mut Value, prefix: &str| {
            if let Some(fields) = s.get_mut("schema").and_then(Value::as_object_mut) {
                for (name, f) in fields {
                    match self.resolve(f, domains, &format!("{prefix}.schema.{name}"), &mut budget)
                    {
                        Ok(field) => *f = field,
                        Err(e) => issues.push(e),
                    }
                }
            }
        };
        let mut definition = |def: &mut Value, base: &str| {
            if def["schema"].is_object() {
                apply(def, base)
            } else if let Some(versions) = def.as_object_mut() {
                for (name, v) in versions {
                    apply(v, &format!("{base}.{name}"))
                }
            }
        };
        if result["schema"].is_object() || result["current"].is_string() {
            definition(&mut result, "payload")
        } else if let Some(selectors) = result.as_object_mut() {
            for (key, def) in selectors {
                definition(def, &format!("payload.{key}"))
            }
        }
        result
    }
}
fn missing(name: &str, at: &str) -> Issue {
    Issue::new(
        at,
        format!(
            "Unknown type '{name}'. Define it under spec.paths.types.root or use a built-in type"
        ),
    )
    .with_rule("typeMissing")
}
fn shape_cost(field: &Value, depth: usize, cost: &mut Cost) {
    if depth == 1 {
        cost.bytes = serde_json::to_vec(field).map_or(MAX_BYTES + 1, |b| b.len())
    }
    cost.depth = cost.depth.max(depth);
    cost.nodes += 1;
    for key in ["properties", "fragments"] {
        for (_, v) in entries(&field[key]) {
            shape_cost(v, depth + 1, cost)
        }
    }
    if let Some(v) = field.get("items") {
        shape_cost(v, depth + 1, cost)
    }
}

/// Preserve named bounds separately. A use-site bound may replace an ordinary
/// bound in a later layer but may never relax a constraint of the definition.
fn freeze(field: &mut Value) {
    if !field.is_object() {
        return;
    }
    let mut limits = serde_json::Map::new();
    for key in [
        "minLength",
        "maxLength",
        "minimum",
        "maximum",
        "exclusiveMinimum",
        "exclusiveMaximum",
        "minItems",
        "maxItems",
        "multipleOf",
        "pattern",
        "format",
        "checks",
        "uniqueItems",
    ] {
        if let Some(value) = field.get(key) {
            limits.insert(key.to_owned(), value.clone());
        }
    }
    if !limits.is_empty() {
        field["typeLimits"] = Value::Object(limits)
    }
    if let Some(props) = field.get_mut("properties").and_then(Value::as_object_mut) {
        for (_, v) in props {
            freeze(v)
        }
    }
    if let Some(v) = field.get_mut("items") {
        freeze(v)
    }
}

pub fn label<'a>(key: &'a str, field: &'a Value) -> &'a str {
    field["title"].as_str().unwrap_or(key)
}
