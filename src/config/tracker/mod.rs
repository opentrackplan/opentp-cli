//! Resolve global and target maps before considering per-event placements.
pub(crate) mod members;
pub mod paths;
use crate::{
    config::plan::Plan,
    diagnostics::Issue,
    model::{Event, array, entries, natural_compare, strings, suggestion, text},
    resolver::{
        UNVERSIONED,
        layers::{Base, target_ids},
    },
};
use indexmap::{IndexMap, IndexSet};
use paths::{Shape, analyze};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Default, Serialize, Debug)]
pub struct Problem {
    pub path: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}
impl Problem {
    pub fn issue(&self) -> Issue {
        Issue::new(&self.path, &self.message).at(self.file.as_deref().unwrap_or("opentp.cli.yaml"))
    }
}
#[derive(Default)]
struct Problems(IndexSet<(String, String)>);
impl Problems {
    fn add(&mut self, at: impl Into<String>, msg: impl Into<String>) {
        self.0.insert((at.into(), msg.into()));
    }
    fn finish(self, origin: &Value) -> Vec<Problem> {
        fn collect(v: &Value, at: &str, out: &mut HashSet<String>) {
            out.insert(at.to_owned());
            for (name, node) in entries(v) {
                collect(node, &format!("{at}.{name}"), out)
            }
            for (i, node) in array(v).iter().enumerate() {
                collect(node, &format!("{at}[{i}]"), out)
            }
        }
        let mut owned = HashSet::new();
        if let Some(app) = origin.get("app") {
            collect(app, "tracker", &mut owned)
        }
        self.0
            .into_iter()
            .map(|(path, message)| {
                let file = origin["planLabel"]
                    .as_str()
                    .filter(|_| !owned.contains(&path))
                    .map(str::to_owned);
                Problem {
                    path,
                    message,
                    file,
                }
            })
            .collect()
    }
}
#[derive(Default)]
struct ByTarget(IndexMap<(String, String), IndexSet<String>>);
impl ByTarget {
    fn add(&mut self, at: &str, msg: String, t: &str) {
        self.0
            .entry((at.to_owned(), msg))
            .or_default()
            .insert(t.to_owned());
    }
    fn report(self, out: &mut Problems) {
        for ((at, msg), targets) in self.0 {
            let noun = if targets.len() == 1 {
                "target"
            } else {
                "targets"
            };
            out.add(
                at,
                format!(
                    "{msg} ({noun}: {})",
                    targets.into_iter().collect::<Vec<_>>().join(", ")
                ),
            )
        }
    }
}

fn check_uri(s: &str, at: &str, out: &mut Problems) {
    if !paths::iglu(s) {
        out.add(at,format!("Invalid Iglu URI '{s}': expected iglu:<vendor>/<name>/jsonschema/<model>-<revision>-<addition>"))
    }
}
fn contexts(section: &Value, at: &str, out: &mut Problems) {
    for (name, v) in entries(section) {
        let at = format!("{at}.{name}");
        if !paths::valid_segment(name, false) {
            out.add(
                &at,
                format!(
                    "Invalid context alias '{name}': it must match {}",
                    paths::SEGMENT
                ),
            )
        }
        check_uri(text(v), &at, out);
    }
}
fn check_field(
    key: &str,
    at: &str,
    names: &[String],
    target: Option<&str>,
    out: &mut Problems,
) -> Vec<String> {
    let selected: Vec<_> = names
        .iter()
        .filter(|v| paths::matches(key, v))
        .cloned()
        .collect();
    if selected.is_empty() {
        let scope=target.map_or_else(||"a catalog field (spec.events.payload.schema) or a common field (spec.targets)".to_owned(),|t|format!("a catalog field or a common field of target '{t}' (spec.targets.all/{t}.schema)"));
        if key.contains('*') {
            out.add(
                at,
                format!("'{key}' matches no field: expected it to match {scope}"),
            )
        } else {
            out.add(
                at,
                format!(
                    "Unknown field '{key}': expected {scope}{}",
                    suggestion(key, names.iter().map(String::as_str))
                ),
            )
        }
    }
    selected
}

struct Entry {
    key: String,
    at: String,
    path: String,
    global: bool,
    capture: bool,
    shape: Option<Shape>,
}
impl Entry {
    fn path(&self, name: &str) -> String {
        if self.capture
            && let Some((prefix, suffix)) = self.key.split_once('*')
        {
            return self
                .path
                .replace('*', &name[prefix.len()..name.len() - suffix.len()]);
        }
        self.path.clone()
    }
    fn alias(&self) -> Option<&str> {
        self.shape.as_ref()?.alias.as_deref()
    }
}
fn capture_error(ty: &str, key: &str, path: &str) -> Option<String> {
    if key.matches('*').count() != 1 {
        return Some(format!(
            "The path '{path}' has '*', so the key must have exactly one '*' (the text it matches replaces every '*' of the path)"
        ));
    }
    let mut parts = path.split('.');
    let root = parts.next().unwrap_or_default();
    if root.contains('*') {
        return Some(format!(
            "Invalid path '{path}': the root cannot contain '*'"
        ));
    }
    if ty == "snowplow" && root == "contexts" && parts.next().is_some_and(|p| p.contains('*')) {
        return Some(format!(
            "Invalid path '{path}': the context alias cannot contain '*'"
        ));
    }
    None
}
fn mappings(
    map: &Value,
    base: &str,
    ty: &str,
    names: &[String],
    target: Option<&str>,
    out: &mut Problems,
) -> Vec<Entry> {
    entries(map)
        .map(|(key, v)| {
            let at = format!("{base}.{key}");
            check_field(key, &at, names, target, out);
            let path = text(v);
            let capture = path.contains('*');
            let error = if capture {
                capture_error(ty, key, path)
            } else {
                None
            };
            let shape = if let Some(e) = &error {
                out.add(&at, e);
                None
            } else {
                analyze(ty, &path.replace('*', "a"))
                    .map_err(|e| out.add(&at, e))
                    .ok()
            };
            Entry {
                key: key.clone(),
                at,
                path: path.to_owned(),
                global: target.is_none(),
                capture: capture && error.is_none(),
                shape,
            }
        })
        .collect()
}
fn find<'a>(
    field: &str,
    local: &'a [Entry],
    global: &'a [Entry],
    target: &str,
    out: &mut Problems,
) -> Option<&'a Entry> {
    for list in [local, global] {
        if let Some(e) = list.iter().find(|e| !e.key.contains('*') && e.key == field) {
            return Some(e);
        }
    }
    for (list, at) in [
        (local, format!("tracker.targets.{target}.map")),
        (global, "tracker.map".into()),
    ] {
        let mut hits = list
            .iter()
            .filter(|e| e.key.contains('*') && paths::matches(&e.key, field));
        let Some(first) = hits.next() else { continue };
        let path = first.path(field);
        for other in hits {
            let next = other.path(field);
            if path != next {
                out.add(&at,format!("Field '{field}' matches the globs '{}' ({path}) and '{}' ({next}): add an exact entry for it or make the globs disjoint",first.key,other.key))
            }
        }
        return Some(first);
    }
    None
}

#[derive(Serialize, Default)]
pub struct Resolution {
    pub binding: Value,
    pub problems: Vec<Problem>,
}
fn fields_of(config: &Value, t: &str) -> Vec<String> {
    let mut names: Vec<_> = Base::new(config, t, &Default::default())
        .fields
        .into_keys()
        .collect();
    names.sort_by(|a, b| natural_compare(a, b));
    names
}
fn placement(path: Option<&str>, append: bool, name: &str) -> Vec<String> {
    let mut parts: Vec<_> = path
        .into_iter()
        .flat_map(|s| s.split('.'))
        .map(str::to_string)
        .collect();
    if append {
        parts.push(name.to_owned())
    }
    parts
}
fn outside(field: &str, path: &str) -> String {
    format!(
        "Field '{field}' travels in '{path}', but a structured event (tracker.structured) has no event data: map it to atomic.<column> (se_category, se_action, se_label, se_property, se_value, ...) or contexts.<alias>"
    )
}
fn missing(alias: &str) -> String {
    format!(
        "Context alias '{alias}' is not declared in tracker.contexts or tracker.targets.<id>.contexts"
    )
}
pub fn resolve(tracker: &Value, config: &Value, origin: &Value) -> Resolution {
    if tracker.is_null() {
        return Resolution::default();
    }
    let mut out = Problems::default();
    let ty = text(&tracker["type"]);
    let december = crate::Spec::of(config) == crate::Spec::December;
    if !december && matches!(ty, "posthog" | "gtm" | "firebase" | "mixpanel") {
        out.add(
            "tracker.type",
            format!("Tracker '{ty}' requires OpenTrackPlan 2026-12"),
        )
    }
    let snow = ty == "snowplow";
    let structured = snow && tracker["structured"] == true;
    let targets = target_ids(config);
    let per_target: IndexMap<_, _> = targets.iter().map(|&t| (t, fields_of(config, t))).collect();
    let mut names = fields_of(config, "all");
    names.extend(per_target.values().flatten().cloned());
    names.sort_by(|a, b| natural_compare(a, b));
    names.dedup();
    if snow {
        if let Some(uri) = tracker["event"].as_str() {
            check_uri(uri, "tracker.event", &mut out);
            if structured {
                out.add("tracker.structured","A structured event has no event schema: remove tracker.event or tracker.structured")
            }
        }
        contexts(&tracker["contexts"], "tracker.contexts", &mut out)
    } else {
        for key in ["event", "structured", "contexts"] {
            if tracker.get(key).is_some() {
                out.add(
                    format!("tracker.{key}"),
                    format!("'{key}' is only allowed for tracker type snowplow"),
                )
            }
        }
    }
    let global_contexts = if snow {
        &tracker["contexts"]
    } else {
        &Value::Null
    };
    let mut who = HashMap::new();
    for side in ["app", "tracker"] {
        let mut selected = vec![];
        for (i, key) in strings(&tracker["setBy"][side]).enumerate() {
            selected.extend(check_field(
                key,
                &format!("tracker.setBy.{side}[{i}]"),
                &names,
                None,
                &mut out,
            ));
        }
        selected.sort_by(|a, b| natural_compare(a, b));
        selected.dedup();
        for field in selected {
            match who.entry(field) {
                std::collections::hash_map::Entry::Occupied(known) => out.add(
                    "tracker.setBy",
                    format!(
                        "Field '{}' is in both setBy.app and setBy.tracker",
                        known.key()
                    ),
                ),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(side);
                }
            }
        }
    }
    let global = mappings(&tracker["map"], "tracker.map", ty, &names, None, &mut out);
    let mut overrides = HashMap::new();
    for (t, section) in entries(&tracker["targets"]) {
        let base = format!("tracker.targets.{t}");
        if !snow && section.get("contexts").is_some() {
            out.add(
                format!("{base}.contexts"),
                "'contexts' is only allowed for tracker type snowplow",
            )
        }
        let Some(fields) = per_target.get(t.as_str()) else {
            let expected = if targets.is_empty() {
                "spec.events.payload.targets.all lists no targets".into()
            } else {
                format!(
                    "expected one of {} (spec.events.payload.targets.all)",
                    targets.iter().copied().collect::<Vec<_>>().join(", ")
                )
            };
            out.add(base, format!("Unknown target '{t}': {expected}"));
            continue;
        };
        let local = &section["contexts"];
        if snow {
            contexts(local, &format!("{base}.contexts"), &mut out)
        }
        let list = mappings(
            &section["map"],
            &format!("{base}.map"),
            ty,
            fields,
            Some(t),
            &mut out,
        );
        for entry in &list {
            if let Some(alias) = entry.alias()
                && global_contexts.get(alias).is_none()
                && local.get(alias).is_none()
            {
                out.add(&entry.at,format!("Context alias '{alias}' is not declared in tracker.contexts or {base}.contexts"))
            }
        }
        overrides.insert(t.as_str(), list);
    }
    let mut binding = json!({});
    let mut missing_aliases = ByTarget::default();
    let mut shared = ByTarget::default();
    let mut captured = ByTarget::default();
    let mut no_event = ByTarget::default();
    let mut used = HashSet::new();
    for (&t, names) in &per_target {
        let local = overrides.get(t).map(Vec::as_slice).unwrap_or_default();
        let mut contexts = json!({});
        if snow {
            for (name, uri) in
                entries(global_contexts).chain(entries(&tracker["targets"][t]["contexts"]))
            {
                contexts[name] = uri.clone()
            }
        }
        let mut fields = json!({});
        let mut placements: IndexMap<Vec<String>, Vec<(&str, &str)>> = IndexMap::new();
        for name in names {
            let (at, segments) = if let Some(entry) = find(name, local, &global, t, &mut out) {
                let Some(shape) = &entry.shape else { continue };
                if entry.global
                    && let Some(alias) = entry.alias()
                {
                    used.insert(&entry.key);
                    if contexts.get(alias).is_none() {
                        missing_aliases.add(&entry.at, missing(alias), t)
                    }
                }
                let path = entry.path(name);
                let container = if entry.capture {
                    match analyze(ty, &path) {
                        Ok(s) => s.container,
                        Err(err) => {
                            captured.add(&entry.at, format!("Field '{name}': {err}"), t);
                            continue;
                        }
                    }
                } else {
                    shape.container
                };
                (entry.at.as_str(), placement(Some(&path), container, name))
            } else {
                (
                    "tracker",
                    placement(paths::default_container(ty), true, name),
                )
            };
            let path = segments.join(".");
            if structured && segments[0] == "event" {
                no_event.add(at, outside(name, &path), t)
            }
            fields[name] = json!({"path":path,"segments":segments});
            if let Some(side) = who.get(name) {
                fields[name]["setBy"] = (*side).into()
            }
            placements.entry(segments).or_default().push((name, at));
        }
        let base = Base::new(config, t, &Default::default());
        let common = |name: &str| base.fields.get(name).is_some_and(|b| b.common);
        for (parts, placed) in &placements {
            let (first, at) = placed[0];
            let path = parts.join(".");
            if placed.len() > 1 && placed.iter().any(|(f, _)| common(f)) {
                let names: Vec<_> = placed.iter().map(|(f, _)| format!("'{f}'")).collect();
                let at = placed[1..]
                    .iter()
                    .chain(placed.first())
                    .find(|(_, p)| *p != "tracker")
                    .map_or("tracker", |(_, p)| p);
                shared.add(
                    at,
                    format!(
                        "Fields {} map to the same path '{path}'",
                        paths::conjunction(&names, "and")
                    ),
                    t,
                )
            }
            for len in 1..parts.len() {
                if let Some(outer) = placements.get(&parts[..len]) {
                    let parent = outer[0].0;
                    if common(parent) || common(first) {
                        shared.add(at,format!("Field '{first}' maps to '{path}', inside the path '{}' of field '{parent}'",parts[..len].join(".")),t)
                    }
                }
            }
        }
        let mut value = json!({"type":ty});
        if snow && tracker.get("event").is_some() {
            value["event"] = tracker["event"].clone()
        }
        if structured {
            value["structured"] = true.into()
        }
        value["contexts"] = contexts;
        value["fields"] = fields;
        binding[t] = value;
    }
    let mut placed = json!({});
    for (key, section) in entries(&tracker["events"]) {
        for rule in ["wireName", "members"] {
            if let Some(value) = section.get(rule) {
                let at = format!("tracker.events.{key}.{rule}");
                if !december || matches!(ty, "generic" | "snowplow") {
                    out.add(
                        at,
                        format!("{rule} requires a named event provider and OpenTrackPlan 2026-12"),
                    );
                } else if rule == "wireName" && text(value).trim().is_empty() {
                    out.add(at, "wireName cannot be blank");
                } else {
                    for target in binding.as_object_mut().unwrap().values_mut() {
                        target["routes"][key][rule] = value.clone();
                    }
                }
            }
        }
        for (name, v) in entries(&section["map"]) {
            let path = text(v);
            let at = format!("tracker.events.{key}.map.{name}");
            if name.contains('*') || path.contains('*') {
                out.add(
                    at,
                    "A per-event map names fields exactly: globs and '*' in paths are not allowed",
                );
                continue;
            }
            if check_field(name, &at, &names, None, &mut out).is_empty() {
                continue;
            }
            if let Some(side) = who.get(name) {
                let label = if *side == "app" {
                    "application"
                } else {
                    "tracker"
                };
                out.add(at,format!("Field '{name}' is set by the {label} (setBy): it has one path for every event"));
                continue;
            }
            let shape = match analyze(ty, path) {
                Ok(s) => s,
                Err(err) => {
                    out.add(at, err);
                    continue;
                }
            };
            if let Some(alias) = &shape.alias
                && global_contexts.get(alias).is_none()
                && targets
                    .iter()
                    .any(|t| tracker["targets"][*t]["contexts"].get(alias).is_none())
            {
                out.add(at, missing(alias));
                continue;
            }
            let segments = placement(Some(path), shape.container, name);
            let path = segments.join(".");
            if structured && segments[0] == "event" {
                out.add(at, outside(name, &path));
                continue;
            }
            placed[key][name] = json!({"path":path,"segments":segments});
        }
    }
    if entries(&placed).next().is_some() {
        for value in binding.as_object_mut().unwrap().values_mut() {
            value["events"] = placed.clone()
        }
    }
    for e in &global {
        if let Some(alias) = e.alias()
            && !used.contains(&e.key)
            && global_contexts.get(alias).is_none()
            && !targets
                .iter()
                .any(|&t| tracker["targets"][t]["contexts"].get(alias).is_some())
        {
            out.add(
                &e.at,
                format!("Context alias '{alias}' is not declared in tracker.contexts"),
            )
        }
    }
    for group in [missing_aliases, captured, shared, no_event] {
        group.report(&mut out)
    }
    Resolution {
        binding,
        problems: out.finish(origin),
    }
}

fn effective_names<'a>(base: &'a Base, schema: &'a Value) -> IndexSet<&'a str> {
    base.fields
        .iter()
        .filter(|(_, b)| b.common)
        .map(|(k, _)| k.as_str())
        .chain(entries(schema).map(|(k, _)| k.as_str()))
        .collect()
}
pub fn event_problems<'a>(
    p: &Plan,
    events: impl IntoIterator<Item = &'a Event>,
    origin: &Value,
) -> Vec<Issue> {
    let overrides = &p.settings["tracker"]["events"];
    if !overrides.is_object() {
        return vec![];
    }
    let lookup: HashMap<_, _> = events.into_iter().map(|e| (&e.key, e)).collect();
    let mut problems = Problems::default();
    for (key, over) in entries(overrides) {
        let Some(event) = lookup.get(key) else {
            problems.add(
                format!("tracker.events.{key}"),
                format!("Unknown event '{key}': no event of the plan has this key"),
            );
            continue;
        };
        let mut names = HashSet::new();
        if let Some(list) = over.get("members")
            && let Err(why) = members::validate(p, event, list)
        {
            problems.add(format!("tracker.events.{key}.members"), why)
        }
        for (t, target) in &event.resolved(&p.config, &p.dicts).targets {
            for v in target.versions.values() {
                names.extend(effective_names(&p.bases[t], &v.schema))
            }
        }
        for (name, _) in entries(&over["map"]) {
            if !names.contains(name.as_str()) {
                problems.add(
                    format!("tracker.events.{key}.map.{name}"),
                    format!("Event '{key}' has no field '{name}' on any target"),
                )
            }
        }
    }
    problems.finish(origin).iter().map(Problem::issue).collect()
}
pub fn binding_at<'a>(target: &'a Value, event_key: &str, name: &str) -> Option<&'a Value> {
    target["events"][event_key]
        .get(name)
        .or_else(|| target["fields"].get(name))
}
pub fn path_conflicts<'a>(
    fields: impl IntoIterator<Item = &'a str>,
    target: &Value,
    event_key: &str,
    common: impl Fn(&str) -> bool,
) -> Vec<(&'a str, &'a str, String)> {
    let placed: Vec<_> = fields
        .into_iter()
        .filter_map(|k| binding_at(target, event_key, k).map(|v| (k, v)))
        .collect();
    let mut result = vec![];
    for (i, &(a, left)) in placed.iter().enumerate() {
        for &(b, right) in &placed[i + 1..] {
            if common(a) && common(b) {
                continue;
            }
            let (l, r) = (array(&left["segments"]), array(&right["segments"]));
            let (lp, rp) = (text(&left["path"]), text(&right["path"]));
            let message = if l == r {
                format!("Fields '{a}' and '{b}' map to the same path '{lp}' of the tracker binding")
            } else if l.starts_with(r) {
                format!(
                    "Field '{a}' maps to '{lp}', inside the path '{rp}' of field '{b}' (tracker binding)"
                )
            } else if r.starts_with(l) {
                format!(
                    "Field '{b}' maps to '{rp}', inside the path '{lp}' of field '{a}' (tracker binding)"
                )
            } else {
                continue;
            };
            result.push((a, b, message))
        }
    }
    result
}
pub fn path_errors(p: &Plan, event: &Event, binding: &Value) -> Vec<Issue> {
    let mut out = vec![];
    for (t, target) in &event.resolved(&p.config, &p.dicts).targets {
        let Some(rule) = binding.get(t) else { continue };
        let base = &p.bases[t];
        for (k, v) in target.versions.iter() {
            let fields = effective_names(base, &v.schema);
            for (_, name, msg) in path_conflicts(fields, rule, &event.key, |s| {
                base.fields.get(s).is_some_and(|b| b.common)
            }) {
                let prefix = if k == UNVERSIONED
                    && !(target.versioned && p.profile() != crate::Spec::September)
                {
                    format!("payload.{t}.schema")
                } else {
                    format!("payload.{t}.{k}.schema")
                };
                out.push(Issue::new(format!("{prefix}.{name}"), msg).for_event(&event.path))
            }
        }
    }
    out
}
