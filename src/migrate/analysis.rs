//! Infer a catalog from written definitions, counting each declaration once.
//! Policy decisions instead count effective, non-deprecated versions per target.
use super::{
    report::Findings,
    scan::{File, inside},
};
use crate::{
    model::{array, entries, natural_compare, strings, text},
    parser::Node,
    resolver::{
        self,
        layers::{CATALOG, target_ids},
    },
    validation::fields::deprecated,
};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub const COMMON: &str = "spec.targets.all.schema";
pub fn moved(path: &str) -> String {
    match path.strip_prefix(CATALOG) {
        Some(s) if s.starts_with('.') => format!("{COMMON}{s}"),
        _ => path.to_owned(),
    }
}
fn definitions(value: &Value) -> Value {
    Value::Object(
        entries(value)
            .filter(|(_, v)| v.is_object())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

pub struct View {
    pub targets: Vec<String>,
    pub catalog: Value,
    all: Value,
    per: Value,
}
impl View {
    pub fn from_config(config: &Value) -> Self {
        let spec = &config["spec"];
        let mut per = json!({});
        for (t, v) in entries(&spec["targets"]).filter(|(k, _)| *k != "all") {
            per[t] = definitions(&v["schema"])
        }
        Self {
            targets: target_ids(config).into_iter().map(str::to_owned).collect(),
            catalog: definitions(&spec["events"]["payload"]["schema"]),
            all: definitions(&spec["targets"]["all"]["schema"]),
            per,
        }
    }
    fn common(&self, name: &str, id: &str) -> bool {
        self.all.get(name).is_some() || self.per[id].get(name).is_some()
    }
    fn bases(&self, field: &str) -> Vec<&Value> {
        self.all
            .get(field)
            .into_iter()
            .chain(entries(&self.per).filter_map(|(_, m)| m.get(field)))
            .collect()
    }
    pub fn base_type(&self, name: &str, id: &str) -> Option<FieldType> {
        let layers = [&self.catalog[name], &self.all[name], &self.per[id][name]];
        let ty = layers.iter().find_map(|v| v["type"].as_str())?;
        let items = layers.iter().find_map(|v| v["items"]["type"].as_str());
        Some(FieldType {
            ty: ty.into(),
            items: items.map(str::to_owned),
        })
    }
    pub fn effective_type(
        &self,
        def: &Value,
        name: &str,
        selector: Option<&str>,
        config: &Value,
    ) -> FieldType {
        let group = &config["spec"]["events"]["payload"]["targets"];
        let targets: Vec<&str> = match selector {
            None => self.targets.iter().map(String::as_str).collect(),
            Some(s) if group[s].is_array() => strings(&group[s])
                .filter(|t| self.targets.iter().any(|id| t == id))
                .collect(),
            Some(s) if self.targets.iter().any(|t| t == s) => vec![s],
            _ => vec![],
        };
        let mut kind = FieldType {
            ty: text(&def["type"]).into(),
            items: def["items"]["type"].as_str().map(str::to_owned),
        };
        let base = if targets.is_empty() {
            self.base_type(name, "all")
        } else {
            targets.iter().find_map(|id| self.base_type(name, id))
        };
        if let Some(base) = base {
            if kind.ty.is_empty() {
                kind.ty = base.ty
            }
            kind.items = kind.items.or(base.items);
        }
        kind
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldType {
    pub ty: String,
    pub items: Option<String>,
}
impl FieldType {
    pub fn definition(&self) -> Value {
        let mut def = json!({"type":self.ty});
        if let Some(ty) = &self.items {
            def["items"] = json!({"type":ty})
        }
        def
    }
}
pub struct Written<'a> {
    pub name: &'a str,
    pub def: &'a Value,
    pub selector: Option<&'a str>,
    pub path: String,
    pub pair: Option<&'a crate::parser::Pair>,
}
pub fn written<'a>(file: &'a File) -> Vec<Written<'a>> {
    let value = &file.data()["event"]["payload"];
    let node = file.root().get("event").and_then(|e| e.get("payload"));
    let mut list = vec![];
    let mut version = |sel: Option<&'a str>, map: &'a Value, at: &str, n: Option<&'a Node>| {
        for (name, def) in entries(&map["schema"]).filter(|(_, v)| v.is_object()) {
            list.push(Written {
                name,
                def,
                selector: sel,
                path: format!("{at}.schema.{name}"),
                pair: n.and_then(|m| m.get("schema")).and_then(|m| m.pair(name)),
            })
        }
    };
    let mut target = |sel: Option<&'a str>, v: &'a Value, at: &str, n: Option<&'a Node>| {
        if v["schema"].is_object() {
            version(sel, v, at, n)
        } else {
            for (k, map) in entries(v).filter(|(k, v)| *k != "current" && v.is_object()) {
                version(sel, map, &format!("{at}.{k}"), n.and_then(|p| p.get(k)))
            }
        }
    };
    if value["schema"].is_object() || value["current"].is_string() {
        target(None, value, "payload", node)
    } else {
        for (k, v) in entries(value) {
            target(
                Some(k.as_str()),
                v,
                &format!("payload.{k}"),
                node.and_then(|p| p.get(k)),
            )
        }
    }
    list
}
fn kind(v: &Value) -> Option<&'static str> {
    match v {
        Value::String(_) => Some("string"),
        Value::Bool(_) => Some("boolean"),
        Value::Number(n) => Some(if n.as_f64()?.fract() == 0.0 {
            "integer"
        } else {
            "number"
        }),
        Value::Array(_) => Some("array"),
        _ => None,
    }
}
fn atomic(v: &Value) -> Option<&'static str> {
    kind(v).filter(|&t| t != "array")
}
fn majority<'a>(v: impl IntoIterator<Item = &'a str>, numbers: bool) -> Option<String> {
    let mut votes: IndexMap<&str, usize> = IndexMap::new();
    for ty in v {
        *votes.entry(ty).or_default() += 1
    }
    if numbers && votes.contains_key("number") && votes.contains_key("integer") {
        let n = votes["integer"] + votes["number"];
        if votes.get_index_of("integer") < votes.get_index_of("number") {
            votes.shift_remove("number");
            votes["integer"] = n
        } else {
            votes.shift_remove("integer");
            votes["number"] = n
        }
        return votes
            .iter()
            .rev()
            .max_by_key(|(_, n)| *n)
            .map(|(&s, _)| if s == "integer" { "number" } else { s }.to_owned());
    }
    votes
        .iter()
        .rev()
        .max_by_key(|(_, n)| *n)
        .map(|(&s, _)| s.into())
}
#[derive(Default)]
struct Stats<'a> {
    declared: Vec<(&'a str, &'a str)>,
    items: Vec<&'a str>,
    values: Vec<&'static str>,
    members: Vec<&'static str>,
    from_values: Vec<&'static str>,
    from_members: Vec<&'static str>,
    dicts: Vec<(bool, &'a str)>,
}
impl<'a> Stats<'a> {
    fn add(&mut self, def: &'a Value, file: &'a str) {
        if let Some(ty) = def["type"].as_str() {
            self.declared.push((ty, file))
        }
        if let Some(item) = def["items"]["type"].as_str() {
            self.items.push(item)
        }
        self.values.extend(kind(&def["value"]));
        self.from_values
            .extend(array(&def["value"]).iter().filter_map(atomic));
        for v in array(&def["enum"]) {
            self.members.extend(kind(v));
            self.from_members.extend(array(v).iter().filter_map(atomic))
        }
        for item in array(&def["items"]["enum"]) {
            self.members.push("array");
            self.from_members.extend(atomic(item))
        }
        for (array, field) in [(false, def), (true, &def["items"])] {
            if let Some(d) = field["dict"].as_str() {
                self.dicts.push((array, d))
            }
        }
    }
}
pub fn dictionary_type(doc: &Value) -> Option<String> {
    let dict = &doc["dict"];
    dict["type"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| majority(array(&dict["values"]).iter().filter_map(atomic), true))
}

struct Inferred {
    field: FieldType,
    warning: Option<String>,
    defaulted: bool,
}
fn infer(name: &str, base: &[&Value], stats: &Stats, dicts: &HashMap<String, String>) -> Inferred {
    let typed = base.iter().find(|d| d["type"].is_string());
    let dictionary = |items: bool| {
        let ids = stats
            .dicts
            .iter()
            .filter_map(|&(item, id)| (items == item).then_some(id))
            .chain(base.iter().filter_map(|b| {
                if items {
                    b["items"]["dict"].as_str()
                } else {
                    b["dict"].as_str()
                }
            }));
        majority(ids.filter_map(|k| dicts.get(k).map(String::as_str)), true)
    };
    let mut warning = None;
    let mut defaulted = false;
    let mut ty = typed.map(|def| text(&def["type"]).to_owned());
    if ty.is_none() && !stats.declared.is_empty() {
        let mut counts = IndexMap::<&str, usize>::new();
        for &(name, _) in &stats.declared {
            *counts.entry(name).or_default() += 1
        }
        counts.sort_by(|_, a, _, b| b.cmp(a));
        let chosen = *counts.first().unwrap().0;
        if counts.len() > 1 {
            let others: IndexSet<_> = stats
                .declared
                .iter()
                .filter(|(v, _)| *v != chosen)
                .map(|(_, file)| *file)
                .collect();
            let files = others
                .iter()
                .copied()
                .take(5)
                .collect::<Vec<_>>()
                .join(", ");
            let more = if others.len() > 5 {
                format!(" and {} more", others.len() - 5)
            } else {
                String::new()
            };
            let list = counts
                .iter()
                .map(|(t, n)| format!("{t} ({n})"))
                .collect::<Vec<_>>()
                .join(", ");
            warning = Some(format!(
                "Field '{name}' is declared with different types in events: {list}; the catalog uses {chosen}. Files with another type: {files}{more}"
            ))
        }
        ty = Some(chosen.into());
    }
    let ty=ty.or_else(||majority(base.iter().filter_map(|v|kind(&v["value"])),true))
        .or_else(||majority(stats.values.iter().copied(),true))
        .or_else(||majority(base.iter().flat_map(|v|array(&v["enum"])).filter_map(kind).chain(stats.members.iter().copied()),true))
        .or_else(||dictionary(false))
        .unwrap_or_else(||{
            defaulted=true;
            warning=Some(format!("The type of '{name}' could not be inferred (nothing declares one, and it has no value or enum): string was written; check it"));
            "string".into()
        });
    let items = (ty == "array").then(|| {
        typed
            .and_then(|v| v["items"]["type"].as_str().map(str::to_owned))
            .or_else(|| majority(stats.items.iter().copied(), false))
            .or_else(|| {
                majority(
                    base.iter()
                        .flat_map(|v| array(&v["value"]))
                        .filter_map(atomic)
                        .chain(stats.from_values.iter().chain(&stats.from_members).copied()),
                    true,
                )
            })
            .or_else(|| dictionary(true))
            .unwrap_or_else(|| "string".into())
    });
    Inferred {
        field: FieldType { ty, items },
        warning,
        defaulted,
    }
}

fn complete_families(fields: &mut IndexMap<String, FieldType>, view: &View) -> Vec<String> {
    let mut families: IndexMap<String, Vec<usize>> = IndexMap::new();
    for name in fields.keys() {
        if let Some((prefix, number)) = name.rsplit_once('_')
            && !prefix.is_empty()
            && !number.starts_with('0')
            && number.bytes().all(|b| b.is_ascii_digit())
            && let Ok(n) = number.parse::<usize>()
        {
            families.entry(prefix.to_owned()).or_default().push(n)
        }
    }
    let mut added = vec![];
    for (prefix, ids) in families {
        let highest = *ids.iter().max().unwrap();
        if ids.len() < 2 || ids.len() * 2 < highest {
            continue;
        }
        let field = fields[&format!("{prefix}_{}", ids[0])].clone();
        if ids
            .iter()
            .any(|n| fields[&format!("{prefix}_{n}")] != field)
        {
            continue;
        }
        for n in 1..=highest {
            let name = format!("{prefix}_{n}");
            if fields.contains_key(&name) || !view.bases(&name).is_empty() {
                continue;
            }
            fields.insert(name.clone(), field.clone());
            added.push(name);
        }
    }
    added.sort_by(|a, b| natural_compare(a, b));
    added
}
pub struct Analysis {
    pub view: View,
    pub fields: IndexMap<String, FieldType>,
    pub slots: Vec<String>,
    pub types: HashMap<String, Vec<String>>,
    pub fixed: HashMap<String, bool>,
}
#[derive(Default)]
struct Pins {
    total: usize,
    fields: HashMap<String, usize>,
}

pub fn analyze(
    config: &File,
    events: &[&File],
    root: Option<&Path>,
    dicts: &HashMap<String, String>,
    findings: &mut Findings,
) -> Analysis {
    let mut view = View::from_config(config.data());
    let old = view.catalog.take();
    for (name, def) in entries(&old) {
        view.all[name] = def.clone()
    }
    view.catalog = json!({});
    let mut candidates = HashSet::new();
    let mut stats = HashMap::<&str, Stats>::new();
    let mut pins: HashMap<String, Pins> = HashMap::new();
    let lookup = Default::default();
    for file in events {
        let payload = &file.data()["event"]["payload"];
        let resolved = resolver::resolve(payload, config.data(), &lookup);
        let mut seen = HashSet::new();
        let skeleton = !inside(root, &file.abs);
        for (target, info) in &resolved.targets {
            let counts = pins.entry(target.clone()).or_default();
            for version in info.versions.values() {
                let active = !skeleton && !version.meta.as_ref().is_some_and(deprecated);
                if active {
                    counts.total += 1
                }
                for (name, def) in entries(&version.schema).filter(|(_, v)| v.is_object()) {
                    seen.insert(name.as_str());
                    if !view.common(name, target) {
                        candidates.insert(name.clone());
                    }
                    if active && def.get("value").is_some() {
                        *counts.fields.entry(name.clone()).or_default() += 1
                    }
                }
            }
        }
        for item in written(file) {
            stats.entry(item.name).or_default().add(item.def, &file.rel);
            if !seen.contains(item.name) && !view.targets.iter().all(|t| view.common(item.name, t))
            {
                candidates.insert(item.name.to_owned());
            }
        }
    }
    let empty = Stats::default();
    let mut fields = IndexMap::new();
    let mut candidates: Vec<_> = candidates.into_iter().collect();
    candidates.sort_by(|a, b| natural_compare(a, b));
    for name in candidates {
        let inferred = infer(
            &name,
            &view.bases(&name),
            stats.get(name.as_str()).unwrap_or(&empty),
            dicts,
        );
        if let Some(message) = inferred.warning {
            findings.warn(&config.rel, &format!("{CATALOG}.{name}"), message)
        }
        fields.insert(name, inferred.field);
    }
    let slots = complete_families(&mut fields, &view);
    fields.sort_by(|a, _, b, _| natural_compare(a, b));
    for (name, ty) in &fields {
        view.catalog[name] = ty.definition()
    }
    let mut types = HashMap::new();
    let names: IndexSet<String> = entries(&old)
        .chain(entries(&view.per).flat_map(|(_, m)| entries(m)))
        .map(|(k, _)| k.clone())
        .collect();
    for name in names {
        if fields.contains_key(&name) {
            continue;
        }
        let targets = if view.targets.is_empty() {
            vec!["all".to_owned()]
        } else {
            view.targets.clone()
        };
        let missing: Vec<_> = targets
            .into_iter()
            .filter(|t| view.base_type(&name, t).is_none())
            .collect();
        if missing.is_empty() {
            continue;
        }
        let base = view.bases(&name);
        let inferred = infer(
            &name,
            &base,
            stats.get(name.as_str()).unwrap_or(&empty),
            dicts,
        );
        let mut pairs = vec![format!("type: {}", inferred.field.ty)];
        if let Some(ty) = &inferred.field.items
            && !base.iter().any(|d| d.get("items").is_some())
        {
            pairs.push(format!("items: {{ type: {ty} }}"))
        }
        let site = format!("{CATALOG}.{name}");
        let places = if old.get(&name).is_some() {
            vec![site.clone()]
        } else {
            entries(&view.per)
                .filter(|(id, m)| {
                    m.get(&name).is_some() && (missing.contains(id) || !view.targets.contains(id))
                })
                .map(|(id, _)| format!("spec.targets.{id}.schema.{name}"))
                .collect()
        };
        if inferred.defaulted
            && let Some(message) = inferred.warning
        {
            findings.warn(
                &config.rel,
                &moved(places.first().unwrap_or(&site)),
                message,
            )
        }
        for at in places {
            types.insert(at, pairs.clone());
        }
        let set = |v: &mut Value| {
            for (k, val) in entries(&inferred.field.definition()) {
                v[k] = val.clone()
            }
        };
        if old.get(&name).is_some() {
            set(&mut view.all[&name])
        } else if let Some(per) = view.per.as_object_mut() {
            for schema in per.values_mut().filter(|s| s.get(&name).is_some()) {
                set(&mut schema[&name])
            }
        }
    }
    let mut fixed = HashMap::new();
    let mut decide = |site: String, field: &str, def: &Value, id: Option<&str>| {
        if def.get("valueRequired").is_none() {
            return;
        }
        fixed.insert(site.clone(), false);
        if def["valueRequired"] != true {
            return;
        }
        let scope: Vec<_> = view
            .targets
            .iter()
            .filter(|t| id.is_none_or(|id| *t == id))
            .map(String::as_str)
            .collect();
        let with_value: Vec<_> = if old[field].get("value").is_some() {
            view.targets.iter().map(String::as_str).collect()
        } else {
            entries(&view.per)
                .filter(|(_, m)| m[field].get("value").is_some())
                .map(|(t, _)| t.as_str())
                .collect()
        };
        if !with_value.is_empty() {
            let without = scope
                .into_iter()
                .filter(|id| !with_value.contains(id))
                .collect::<Vec<_>>();
            if !without.is_empty() {
                findings.warn(&config.rel,&moved(&site),format!("valueRequired removed from '{field}': only {} set a value in opentp.yaml; on {} events no longer have to pin it",with_value.join(", "),without.join(", ")))
            }
            return;
        }
        let required = def["required"] == true || (id.is_some() && old[field]["required"] == true);
        let mut total = 0;
        let mut pinned = 0;
        for t in scope {
            if let Some(counts) = pins.get(t) {
                total += counts.total;
                pinned += counts.fields.get(field).copied().unwrap_or_default()
            }
        }
        if required || (total > 0 && pinned == total) {
            fixed.insert(site, true);
            return;
        }
        let warning = if total == 0 {
            format!(
                "valueRequired removed from '{field}': no event lists it, and 2026-09 has no 'this value if present' rule (set policy: fixed by hand if every event must pin it)"
            )
        } else {
            format!(
                "valueRequired removed from '{field}': {} of {total} event versions do not pin a value, and 2026-09 has no 'this value if present' rule (pin it in every event and set policy: fixed, or leave the field free)",
                total - pinned
            )
        };
        findings.warn(&config.rel, &moved(&site), warning)
    };
    for (name, def) in entries(&old) {
        decide(format!("{CATALOG}.{name}"), name, def, None)
    }
    for (id, m) in entries(&view.per) {
        for (name, def) in entries(m) {
            decide(
                format!("spec.targets.{id}.schema.{name}"),
                name,
                def,
                Some(id),
            )
        }
    }
    Analysis {
        view,
        fields,
        slots,
        types,
        fixed,
    }
}
