use super::{Groups, Snapshot};
use crate::{
    config::files,
    model::{Object, entries, js_order, text},
    resolver::{self, UNVERSIONED, layers},
    transforms::template,
    validation::draft,
};
use indexmap::IndexMap;
use serde_json::{Value, json};

pub fn describe(s: &Snapshot, groups: Groups) -> Value {
    let p = &s.plan;
    let config = &p.config;
    let info = &config["info"];
    let events = &p.spec()["events"];
    let problems = template::problems(&p.spec()["paths"]["events"]["template"]);
    let mut taxonomy = p.defs().clone();
    if let Some(fields) = taxonomy.as_object_mut() {
        for (name, def) in fields {
            if def.is_object() {
                def["fromPath"] = (problems.is_empty()
                    && p.taxonomy
                        .template
                        .as_ref()
                        .is_some_and(|t| t.variables.contains(name)))
                .into();
            }
        }
    }
    let mut settings = json!({});
    for (id, def) in entries(&p.spec()["targets"]) {
        let extra: Object = entries(def)
            .filter(|(k, _)| *k != "schema")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !extra.is_empty() {
            settings[id] = extra.into()
        }
    }
    let mut common = json!({});
    for (id, b) in &p.bases {
        common[id] = Value::Object(
            b.fields
                .iter()
                .filter(|(_, base)| base.common)
                .map(|(k, base)| (k.clone(), base.field.clone()))
                .collect(),
        );
    }
    let mut result = json!({"title":info["title"],"version":info["version"],"description":info["description"],"opentp":config["opentp"]});
    if let Some(pin) = &p.pinned {
        result["pinnedPlan"] = pin.clone().into()
    }
    result["eventsRoot"] = draft::prefix(p).into();
    result["pathTemplate"] = p.template().into();
    if !problems.is_empty() {
        result["pathTemplateProblems"] = json!(problems)
    }
    result["dictionariesRoot"] = json!(
        s.dicts_dir()
            .map(|dir| files::slash(&files::relative(&p.root, &dir)))
    );
    result["taxonomy"] = taxonomy;
    result["key"] = json!({"constraints":events["key"],"keygen":!p.keygen().is_null(),"keygenTemplate":p.keygen()["template"]});
    result["targets"] = events["payload"]["targets"].clone();
    result["catalog"] = layers::fields(&events["payload"]["schema"]);
    result["commonFields"] = common;
    if settings.as_object().is_some_and(|v| !v.is_empty()) {
        result["targetSettings"] = settings
    }
    result["checks"] = p
        .spec()
        .get("checks")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| json!({}));
    result["tracker"] = s.tracker.binding.clone();
    result["pii"] = events["pii"].clone();
    result["counts"] = json!({"events":p.events.len(),"dictionaries":p.dicts.len(),"loadProblems":s.problems.len()});
    result["howTo"] = json!([
        "Taxonomy fields with fromPath=true come from the event file path (pathTemplate); the others are set in event.taxonomy.",
        "An event payload may use the catalog fields and the common fields of each target it covers; common fields are part of every event on their target. A policy says what every event must write: specified (list the field), restricted (an enum, a dict or a value; an array field only a value), fixed (a value).",
        if groups.search {
            "Find events with search_events, then read one with get_event (effective payload per target)."
        } else {
            "Read an event by its key with get_event (effective payload per target)."
        },
        if groups.validate {
            "To add or change an event: call suggest_event for the file path, key and a skeleton, write the YAML file, then call validate_event_draft (before writing) or validate_plan (after)."
        } else {
            "To add an event: call suggest_event for the file path, key and a skeleton, and write the YAML file."
        }
    ]);
    result
}
pub fn search(s: &Snapshot, args: &Value) -> Value {
    let query = text(&args["query"]);
    let limit = args["limit"].as_u64().unwrap_or(10) as usize;
    let p = &s.plan;
    let hits = s.search().search(query, limit);
    let exact = s.find(query.trim()).map(|(event, _)| event);
    let first = exact.map(|event| (event, hits.first().map_or(0., |h| h.score), true));
    let rest = hits.iter().filter_map(|hit| {
        let e = &p.events[hit.index];
        (!exact.is_some_and(|other| std::ptr::eq(other, e))).then_some((e, hit.score, false))
    });
    let results = first
        .into_iter()
        .chain(rest)
        .take(limit)
        .map(|(e, score, exact)| {
            let score = (score * 1000.).round() / 1000.;
            let score = if score.fract() == 0. {
                json!(score as u64)
            } else {
                json!(score)
            };
            let mut row =
                json!({"key":e.raw()["key"],"file":draft::project_file(p,&e.path),"score":score});
            if exact {
                row["exactKeyMatch"] = true.into()
            }
            row["status"] = e.raw()["lifecycle"]["status"].clone();
            row["taxonomy"] = e.taxonomy.clone();
            row
        })
        .collect::<Vec<_>>();
    json!({"query":query,"eventCount":p.events.len(),"results":results})
}
fn shown(t: &resolver::Target, v: &str) -> Option<String> {
    t.versioned.then(|| v.to_owned())
}
pub fn event(s: &Snapshot, args: &Value) -> Result<Value, String> {
    let p = &s.plan;
    let key = text(&args["key"]);
    if p.profile() == crate::Spec::November
        && s.problems
            .iter()
            .any(|issue| issue.rule.as_deref() == Some("historyAlias"))
    {
        return Err(
            "Ambiguous event keys or aliases. Run validate_plan and resolve ownership first."
                .into(),
        );
    }
    let (e, alias) = s
        .find(key)
        .ok_or_else(|| format!("No event with key '{key}'. Use search_events to find the key."))?;
    let version = args["version"].as_str();
    let no_version = || {
        format!(
            "Event '{}' has no payload version '{}'",
            e.key,
            version.unwrap_or_default()
        )
    };
    if version == Some(UNVERSIONED) && p.profile() != crate::Spec::November {
        return Err(no_version());
    }
    let resolved = e.resolved(&p.config, &p.dicts);
    let filter = args["target"].as_str();
    if let Some(target) = filter
        && !resolved.targets.contains_key(target)
    {
        let ids = resolved
            .targets
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "Event '{}' has no payload for target '{target}'. Targets: {}",
            e.key,
            if ids.is_empty() { "none" } else { &ids }
        ));
    }
    let mut without = vec![];
    let mut groups = IndexMap::<String, Value>::new();
    for (id, t) in &resolved.targets {
        if filter.is_some_and(|k| k != id) {
            continue;
        }
        if version.is_some() && !t.versioned && p.profile() == crate::Spec::November {
            without.push(id);
            continue;
        }
        let mut wanted = version.unwrap_or(&t.current);
        if !t.versions.contains_key(wanted)
            && let Some(alias) = t.aliases.get(wanted)
        {
            wanted = alias
        }
        let Some(v) = t.versions.get(wanted) else {
            without.push(id);
            continue;
        };
        let mut fields = json!({});
        let mut layers = json!({});
        for (name, field) in resolver::effective(v, &p.bases[id], &p.dicts) {
            layers[name] = json!(field.layers());
            fields[name] = field.field.into_owned();
        }
        let mut keys = Value::Object(
            t.versions
                .keys()
                .map(|k| (k.clone(), Value::Null))
                .collect(),
        );
        js_order(&mut keys);
        let versions = entries(&keys)
            .filter_map(|(k, _)| shown(t, k))
            .collect::<Vec<_>>();
        let mut data = json!({"targets":[],"version":shown(t,wanted),"current":shown(t,&t.current),"versions":versions,"aliases":t.aliases,"schema":fields,"layers":layers});
        js_order(&mut data);
        let group = groups
            .entry(crate::model::numbers::literal(&data))
            .or_insert(data);
        group["targets"]
            .as_array_mut()
            .expect("group targets")
            .push(json!(id));
    }
    if version.is_some() && groups.is_empty() {
        return Err(no_version());
    }
    let mut result = json!({"key":e.key});
    if alias {
        result["matchedAlias"] = key.into()
    }
    result["file"] = draft::project_file(p, &e.path).into();
    result["taxonomy"] = e.taxonomy.clone();
    result["lifecycle"] = e.raw()["lifecycle"].clone();
    result["aliases"] = if e.raw()["aliases"].is_null() {
        json!([])
    } else {
        e.raw()["aliases"].clone()
    };
    result["payload"] = Value::Array(groups.into_values().collect());
    if !without.is_empty() {
        result["targetsWithoutThisVersion"] = json!(without)
    }
    if !resolved.issues.is_empty() {
        result["payloadIssues"] = Value::Array(
            resolved
                .issues
                .iter()
                .map(|i| json!({"path":i.path,"message":i.message}))
                .collect(),
        )
    }
    Ok(result)
}
pub fn dictionaries(s: &Snapshot) -> Value {
    let mut pairs = s.plan.dicts.iter().collect::<Vec<_>>();
    pairs.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
    let list = pairs
        .iter()
        .map(|(name, v)| json!({"name":name,"count":v.len()}))
        .collect::<Vec<_>>();
    json!({"dictionaries":list})
}
pub fn dictionary(s: &Snapshot, name: &str) -> Result<Value, String> {
    let Some(values) = s.plan.dicts.get(name) else {
        let mut names = s.plan.dicts.keys().collect::<Vec<_>>();
        names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let list = names
            .into_iter()
            .take(50)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "No dictionary '{name}'. Dictionaries: {}",
            if list.is_empty() { "none" } else { &list }
        ));
    };
    let mut result =
        json!({"name":name,"count":values.len(),"values":&values[..5000.min(values.len())]});
    if values.len() > 5000 {
        result["truncated"] = true.into()
    }
    Ok(result)
}
