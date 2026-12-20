use super::{Changes, Impact, details};
use crate::{
    config::{plan::Plan, tracker::binding_at},
    generators::typescript::{export_name, param_name},
    inspection::protected,
    model::{Event, array, entries, text},
    resolver::{
        Shape, Target,
        origin::{self, Source},
    },
    snapshot::Snapshot,
    validation::overlap::value_token,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn names<'a>(a: &'a Value, b: &'a Value) -> BTreeSet<&'a str> {
    entries(a)
        .chain(entries(b))
        .map(|(k, _)| k.as_str())
        .collect()
}
fn aliases(e: &Event) -> BTreeSet<&str> {
    array(&e.raw()["aliases"])
        .iter()
        .filter_map(|a| a["key"].as_str())
        .collect()
}
fn join(base: &Snapshot, head: &Snapshot) -> Result<BTreeMap<String, String>, String> {
    let mut keys = BTreeMap::new();
    for new in &head.plan.events {
        if base.by_key(&new.key).is_some() {
            continue;
        }
        for alias in aliases(new) {
            if let Some(old) = base.by_key(alias)
                && head.by_key(alias).is_none()
            {
                if let Some(other) = keys.insert(alias.to_owned(), new.key.clone()) {
                    return Err(format!(
                        "Ambiguous rename of '{alias}' in {} and {}",
                        head.by_key(&other).unwrap().path,
                        new.path
                    ));
                }
                if keys.values().filter(|v| *v == &new.key).count() > 1 {
                    return Err(format!(
                        "Multiple previous keys (including '{}' in {}) map to '{}' in {}",
                        alias, old.path, new.key, new.path
                    ));
                }
            }
        }
    }
    Ok(keys)
}

pub(super) fn plans(
    base: &Snapshot,
    head: &Snapshot,
    out: &mut Changes,
) -> Result<BTreeMap<String, String>, String> {
    let map = join(base, head)?;
    let (a, b) = (&base.plan, &head.plan);
    super::records::declarations(out, [a, b]);
    for (name, category) in [("opentp", "review"), ("info", "documentation")] {
        if a.config[name] != b.config[name] {
            out.add(
                name,
                category,
                &["plan"],
                details(&a.config[name], &b.config[name]),
                [a, b].map(|p| Some(Source::root(p, &[name]))),
                None,
            );
        }
    }
    let old_tax = a.defs();
    let new_tax = b.defs();
    if old_tax != new_tax {
        out.add(
            "taxonomyDefinition",
            "documentation",
            &["taxonomy"],
            json!({}),
            [a, b].map(|p| Some(Source::root(p, &["spec", "events", "taxonomy"]))),
            None,
        );
    }
    let mut used = BTreeSet::new();
    for p in [a, b] {
        for e in &p.events {
            for target in e.resolved(&p.config, &p.dicts).targets.values() {
                for v in target.versions.values() {
                    used.extend(entries(&v.schema).map(|(k, _)| k.as_str()));
                }
                used.extend(
                    p.bases[&target.target]
                        .fields
                        .iter()
                        .filter(|(_, v)| v.common)
                        .map(|(k, _)| k.as_str()),
                );
            }
        }
    }
    let catalogs = [a, b].map(|p| &p.spec()["events"]["payload"]["schema"]);
    for name in names(catalogs[0], catalogs[1]) {
        if !used.contains(name) && normalized(&catalogs[0][name]) != normalized(&catalogs[1][name])
        {
            out.add(
                "unusedCatalogField",
                "declaration",
                &[],
                json!({"field":name}),
                [a, b].map(|p| {
                    p.spec()["events"]["payload"]["schema"]
                        .get(name)
                        .map(|_| Source::root(p, &["spec", "events", "payload", "schema", name]))
                }),
                None,
            );
        }
    }
    let added: BTreeSet<_> = map.values().collect();
    for old in &a.events {
        let key = map.get(&old.key).unwrap_or(&old.key);
        if let Some(new) = head.by_key(key) {
            events(out, [base, head], [old, new]);
        } else {
            whole_event(out, a, old, false);
        }
    }
    for new in &b.events {
        if base.by_key(&new.key).is_none() && !added.contains(&new.key) {
            whole_event(out, b, new, true);
        }
    }
    Ok(map)
}
fn side(src: Source, added: bool) -> [Option<Source>; 2] {
    if added {
        [None, Some(src)]
    } else {
        [Some(src), None]
    }
}
fn whole_event(out: &mut Changes, p: &Plan, e: &Event, added: bool) {
    let source = Source::event(p, e, &["event", "key"]);
    let mut add = |impact: &Impact| {
        out.add(
            if added { "eventAdded" } else { "eventRemoved" },
            if added { "compatible" } else { "breaking" },
            &["producer", "recognition", "generatedApi"],
            json!({"key":e.key}),
            side(source.clone(), added),
            Some(impact),
        )
    };
    let targets = &e.resolved(&p.config, &p.dicts).targets;
    if targets.is_empty() {
        add(&Impact::event(&e.key));
    }
    for t in targets.values() {
        for v in t.versions.values() {
            add(&Impact::shape(&e.key, &Shape::new(p, t, v)));
        }
    }
}

fn events(out: &mut Changes, s: [&Snapshot; 2], events: [&Event; 2]) {
    let [old, new] = events;
    let [a, b] = s.map(|s| &s.plan);
    let at = |keyword: &str| {
        [
            Some(Source::event(a, old, &["event", keyword])),
            Some(Source::event(b, new, &["event", keyword])),
        ]
    };
    let impact = Impact::event(&new.key);
    if old.key != new.key {
        let api = export_name(&old.key) != export_name(&new.key);
        out.add(
            "renamed",
            if api { "breaking" } else { "review" },
            if api {
                &["aliases", "generatedApi"]
            } else {
                &["aliases"]
            },
            json!({"before":old.key,"after":new.key,"aliasPreserved":true}),
            at("key"),
            Some(&impact),
        );
    }
    for key in ["lifecycle", "aliases", "taxonomy"] {
        let [left, right] = events.map(|event| match key {
            "taxonomy" => event.taxonomy.clone(),
            "aliases" => json!(aliases(event)),
            _ => event.raw()[key].clone(),
        });
        if left != right {
            let category = match key {
                "taxonomy" => "documentation",
                "aliases"
                    if aliases(old)
                        .iter()
                        .any(|k| *k != new.key && !aliases(new).contains(k)) =>
                {
                    "breaking"
                }
                _ => "review",
            };
            out.add(
                key,
                category,
                &[key],
                details(&left, &right),
                at(key),
                Some(&impact),
            );
        }
    }
    let first = &old.resolved(&a.config, &a.dicts).targets;
    let second = &new.resolved(&b.config, &b.dicts).targets;
    for name in first.keys().chain(second.keys()).collect::<BTreeSet<_>>() {
        match (first.get(name), second.get(name)) {
            (Some(l), Some(r)) => targets(out, s, events, [l, r]),
            (left, right) => {
                let added = right.is_some();
                let (plan, t) = if let Some(t) = right {
                    (b, t)
                } else {
                    (a, left.unwrap())
                };
                let declared = a.bases.contains_key(name) != b.bases.contains_key(name);
                let src = if declared {
                    Source::root(plan, &["spec", "events", "payload", "targets", "all"])
                } else {
                    Source::event(plan, if added { new } else { old }, &["event", "payload"])
                };
                for v in t.versions.values() {
                    out.add(
                        if added {
                            "targetAdded"
                        } else {
                            "targetRemoved"
                        },
                        if added { "compatible" } else { "breaking" },
                        &["routing", "producer"],
                        json!({"target":name}),
                        side(src.clone(), added),
                        Some(&Impact::shape(&new.key, &Shape::new(plan, t, v))),
                    );
                }
            }
        }
    }
}
fn targets(out: &mut Changes, s: [&Snapshot; 2], events: [&Event; 2], targets: [&Target; 2]) {
    let [old, new] = events;
    let [a, b] = s.map(|s| &s.plan);
    let [left, right] = targets;
    let name = &right.target;
    let at = Impact::target(&new.key, name);
    let sources = |keyword: &str| {
        std::array::from_fn(|i| {
            let v = &targets[i].versions[&targets[i].current];
            let mut src = Source::event(&s[i].plan, events[i], &["event", "payload"]);
            if let Some(sel) = &v.selector {
                src.segments.push(sel.clone());
            }
            if !keyword.is_empty() {
                src.segments.push(keyword.into());
            }
            Some(src)
        })
    };
    let current = targets.map(|t| t.versioned.then_some(&t.current));
    if current[0] != current[1] {
        out.add(
            "current",
            "review",
            &["producer", "routing"],
            json!({"before":current[0],"after":current[1]}),
            sources("current"),
            Some(&at),
        );
    }
    if left.aliases != right.aliases {
        out.add(
            "versionAliases",
            "review",
            &["routing"],
            json!({"before":left.aliases,"after":right.aliases}),
            sources(""),
            Some(&at),
        );
    }
    let versions = |t: &Target| {
        t.versions
            .keys()
            .map(|k| t.versioned.then_some(k.clone()))
            .collect::<BTreeSet<_>>()
    };
    let l = versions(left);
    let r = versions(right);
    for key in l.union(&r) {
        let id = key.as_deref().unwrap_or(crate::resolver::UNVERSIONED);
        if l.contains(key) && r.contains(key) {
            let shapes = [
                Shape::new(a, left, &left.versions[id]),
                Shape::new(b, right, &right.versions[id]),
            ];
            fields(out, s, events, &shapes);
        } else {
            let added = r.contains(key);
            let (plan, e, t) = if added {
                (b, new, right)
            } else {
                (a, old, left)
            };
            let shape = Shape::new(plan, t, &t.versions[id]);
            out.add(
                if added {
                    "versionAdded"
                } else {
                    "versionRemoved"
                },
                if added { "compatible" } else { "breaking" },
                &["producer", "history", "recognition"],
                json!({"version":key}),
                side(origin::version(plan, e, t, shape.version), added),
                Some(&Impact::shape(&new.key, &shape)),
            );
        }
    }
}
fn normalized(field: &Value) -> Value {
    let mut out = field.clone();
    if let Some(values) = out.get_mut("enum").and_then(Value::as_array_mut) {
        values.sort_by_cached_key(value_token);
        values.dedup();
    }
    if out["items"].is_object() {
        out["items"] = normalized(&out["items"]);
    }
    for k in ["properties", "fragments"] {
        for (name, child) in entries(&field[k]) {
            out[k][name] = normalized(child)
        }
    }
    out
}
fn domain(field: &Value) -> Option<BTreeSet<String>> {
    if let Some(v) = field.get("value") {
        return Some([value_token(v)].into_iter().collect());
    }
    field["enum"]
        .as_array()
        .map(|values| values.iter().map(value_token).collect())
}
fn widening(old: &Value, new: &Value) -> bool {
    match (domain(old), domain(new)) {
        (_, None) => true,
        (Some(a), Some(b)) => a.is_subset(&b),
        _ => false,
    }
}

fn placement(s: &Snapshot, e: &Event, t: &str, name: &str) -> Value {
    let target = &s.tracker.binding[t];
    let Some(binding) = binding_at(target, &e.key, name) else {
        return Value::Null;
    };
    let path = &binding["segments"];
    let context = if path[0] == "contexts" {
        &target["contexts"][text(&path[1])]
    } else {
        &Value::Null
    };
    let mut placed = json!({"segments":path,"setBy":binding["setBy"],"type":target["type"],"structured":target["structured"],
        "event":target["event"],"context":context});
    let route = &target["routes"][&e.key];
    if array(path).len() == 1
        && matches!(text(&path[0]), "name" | "event" | "event_type")
        && let Some(wire) = route.get("wireName")
    {
        placed["wireName"] = wire.clone()
    }
    if let Some(list) = route.get("members")
        && let Ok(tree) = crate::config::tracker::members::compile(list)
        && let Some(rule) = tree.get(name)
    {
        placed["members"] = rule.clone()
    }
    placed
}
fn fields(out: &mut Changes, s: [&Snapshot; 2], events: [&Event; 2], shapes: &[Shape<'_>; 2]) {
    let [old, new] = shapes;
    let impact = Impact::shape(&events[1].key, new);
    let at = Some(&impact);
    let source =
        |i: usize, name: &str, k: &str| origin::field(&s[i].plan, events[i], &shapes[i], name, k);
    if old.version.meta != new.version.meta {
        let retired = old.deprecated != new.deprecated;
        out.add(
            if retired {
                "deprecation"
            } else {
                "versionMetadata"
            },
            if retired { "review" } else { "documentation" },
            &["history"],
            json!({"before":old.version.meta,"after":new.version.meta}),
            std::array::from_fn(|i| {
                Some(
                    origin::version(&s[i].plan, events[i], shapes[i].target, shapes[i].version)
                        .append(&["meta"]),
                )
            }),
            at,
        );
    }
    for &name in old
        .fields
        .keys()
        .chain(new.fields.keys())
        .collect::<BTreeSet<_>>()
    {
        let (Some(a), Some(b)) = (old.fields.get(name), new.fields.get(name)) else {
            let added = new.fields.contains_key(name);
            let i = usize::from(added);
            let shape = &shapes[i];
            let f = &shape.fields[name].field;
            let required = shape.required(f);
            let mut data = json!({"field":name,"required":required,"type":f["type"]});
            if !protected(f) {
                data[if added { "after" } else { "before" }] =
                    normalized(&shape.projected(f, &s[i].plan));
            }
            let affects_identity = domain(f).is_some() || f["dict"].is_string();
            let effects: &[&str] = if affects_identity {
                &["producer", "recognition"]
            } else {
                &["producer"]
            };
            out.add(
                if added { "fieldAdded" } else { "fieldRemoved" },
                if !added || required {
                    "breaking"
                } else if affects_identity {
                    "review"
                } else {
                    "compatible"
                },
                effects,
                data,
                side(source(i, name, ""), added),
                at,
            );
            continue;
        };
        let raw = [a.field.as_ref(), b.field.as_ref()];
        let placements: [Value; 2] = std::array::from_fn(|i| {
            placement(s[i], events[i], shapes[i].target.target.as_str(), name)
        });
        if placements[0] != placements[1] {
            out.add(
                "trackerPlacement",
                if placements[0].is_null() {
                    "review"
                } else {
                    "breaking"
                },
                &["destination", "generatedApi"],
                json!({"field":name,"before":placements[0],"after":placements[1]}),
                s.map(|s| Some(Source::settings(&s.plan, &["tracker"]))),
                at,
            );
        }
        let sensitive = raw.iter().any(|f| protected(f));
        let effective: [Value; 2] =
            std::array::from_fn(|i| normalized(&shapes[i].projected(raw[i], &s[i].plan)));
        let [left, right] = &effective;
        let december = s
            .iter()
            .any(|side| side.plan.profile() == crate::Spec::December);
        if december {
            super::records::Nested {
                snapshots: s,
                events,
                shapes,
                field: name,
                sensitive,
                impact: &impact,
            }
            .compare(out, left, right, &mut vec![]);
        }
        let sources = |k: &str| std::array::from_fn(|i| Some(source(i, name, k)));
        let values = |k: &str| {
            if sensitive {
                json!({"field":name,"keyword":k,"redacted":true})
            } else {
                json!({"field":name,"keyword":k,"before":left[k],"after":right[k]})
            }
        };
        if domain(left) != domain(right)
            || left.get("value").is_some() != right.get("value").is_some()
        {
            let wider = widening(left, right);
            let api = old.current()
                && new.current()
                && left.get("value").is_some() != right.get("value").is_some();
            let mut effects = vec!["recognition", "history"];
            if december
                && old.current()
                && new.current()
                && !api
                && (left["typeId"].is_string() || right["typeId"].is_string())
            {
                effects.push("generatedApi");
            }
            if !wider {
                effects.push("producer");
            }
            if api {
                effects.push("generatedApi");
            }
            let src = std::array::from_fn(|i| {
                if let Some(id) = raw[i]["dict"].as_str()
                    && raw[1 - i]["dict"] == id
                {
                    Some(Source::dictionary(&s[i].plan, id))
                } else {
                    Some(source(
                        i,
                        name,
                        ["value", "enum", "dict"]
                            .into_iter()
                            .find(|k| raw[i].get(*k).is_some())
                            .unwrap_or(""),
                    ))
                }
            });
            let slots = effective
                .each_ref()
                .map(|f| f.get("value").or_else(|| f.get("enum")));
            let data = if sensitive {
                json!({"field":name,"redacted":true})
            } else {
                json!({"field":name,"before":slots[0],"after":slots[1]})
            };
            out.add(
                if domain(left) == domain(right) {
                    "fixedValueMode"
                } else if wider {
                    "allowedValuesWidened"
                } else {
                    "allowedValuesRestricted"
                },
                if wider && !api { "review" } else { "breaking" },
                &effects,
                data,
                src,
                at,
            );
        }
        for k in names(left, right) {
            if left[k] == right[k]
                || matches!(k, "dict" | "enum" | "value")
                || december && matches!(k, "items" | "properties" | "fragments")
            {
                continue;
            }
            let mut src = sources(k);
            let (category, effects): (&str, &[&str]) = match k {
                "type" => ("breaking", &["producer", "generatedApi"]),
                "typeId" if new.current() && !right["value"].is_null() => ("declaration", &[]),
                "typeId"
                    if new.current() && (right["type"] == "object" || right["enum"].is_array()) =>
                {
                    ("breaking", &["generatedApi"])
                }
                "typeId" => ("declaration", &[]),
                "required" => {
                    let identity = domain(left).is_some() || domain(right).is_some();
                    (
                        if right[k] == true {
                            "breaking"
                        } else {
                            "compatible"
                        },
                        if identity {
                            &["producer", "recognition"]
                        } else {
                            &["producer"]
                        },
                    )
                }
                "name"
                    if new.current()
                        && left.get("value").is_none()
                        && param_name(name, left) != param_name(name, right) =>
                {
                    ("breaking", &["generatedApi"])
                }
                "title" | "description" | "example" | "name" => {
                    ("documentation", &["documentation"])
                }
                "pii" => ("review", &["privacy"]),
                "items" => {
                    if let Some(dict) = raw[0]["items"]["dict"].as_str()
                        && raw[1]["items"]["dict"] == dict
                    {
                        src = s.map(|s| Some(Source::dictionary(&s.plan, dict)));
                    }
                    (
                        if left[k]["type"] != right[k]["type"] || !widening(&left[k], &right[k]) {
                            "breaking"
                        } else {
                            "review"
                        },
                        &["producer"],
                    )
                }
                "minItems" | "maxItems" | "uniqueItems" | "minimum" | "maximum" | "minLength"
                | "maxLength" | "exclusiveMinimum" | "exclusiveMaximum" => {
                    let tighter = if k == "uniqueItems" {
                        right[k] == true
                    } else if let Some(b) = right[k].as_f64() {
                        left[k].as_f64().is_none_or(|a| {
                            if k.to_lowercase().contains("max") {
                                b < a
                            } else {
                                b > a
                            }
                        })
                    } else {
                        false
                    };
                    (
                        if !tighter {
                            "compatible"
                        } else if domain(left).is_none() {
                            "breaking"
                        } else {
                            "review"
                        },
                        &["producer"],
                    )
                }
                _ => ("review", &["validation"]),
            };
            out.add("fieldChanged", category, effects, values(k), src, at);
        }
        for item in [false, true] {
            let checks = raw.map(|v| {
                if item {
                    &v["items"]["checks"]
                } else {
                    &v["checks"]
                }
            });
            for id in names(checks[0], checks[1]) {
                if checks.iter().all(|c| c.get(id).is_none_or(|v| v == false)) {
                    continue;
                }
                let portable = s.map(|s| &s.plan.spec()["checks"][id]);
                let bindings = s.map(|s| &s.plan.settings["checks"]["bindings"][id]);
                if portable[0] != portable[1]
                    || (portable[0].is_null() && bindings[0] != bindings[1])
                {
                    out.add(
                        "checkDefinition",
                        "review",
                        &["validation"],
                        json!({"check":id}),
                        s.map(|s| {
                            Some(if portable[0] != portable[1] {
                                Source::root(&s.plan, &["spec", "checks", id])
                            } else {
                                Source::settings(&s.plan, &["checks", "bindings", id])
                            })
                        }),
                        at,
                    );
                }
            }
        }
    }
}
