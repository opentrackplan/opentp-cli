//! Public projections are allowlisted. Never expose application settings,
//! webhook bindings, absolute filenames, or errors containing hit values.
use super::{
    bundle,
    http::{Query, Result},
};
use crate::{
    config::plan::Plan,
    inspection::{inspect, protected},
    matching,
    model::{Event, array, entries, numbers, text},
    resolver::{
        EventView,
        origin::{self, Source},
    },
    snapshot::{Snapshot, Store},
};
use serde_json::{Value, json};

fn select(v: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|k| v.get(*k).map(|value| ((*k).to_owned(), value.clone())))
            .collect(),
    )
}
fn summary(p: &Plan, view: EventView) -> Value {
    let e = view.event;
    let targets = view.targets().map(|t| t.id()).collect::<Vec<_>>();
    let aliases = array(&e.raw()["aliases"])
        .iter()
        .filter_map(|v| v["key"].as_str())
        .collect::<Vec<_>>();
    json!({"key":e.key,"taxonomy":e.taxonomy,"file":Source::event(p,e,&[]).file,"path":e.path,
        "lifecycle":select(&e.raw()["lifecycle"],&["status","replacedBy","since","until","reason"]),
        "targets":targets,"aliases":aliases})
}
fn plan(s: &Snapshot) -> Value {
    let p = &s.plan;
    let mut dicts: Vec<_> = p
        .dicts
        .iter()
        .filter(|_| p.profile() != crate::Spec::December)
        .map(|(name, values)| json!({"name":name,"type":p.dict_types[name],"count":values.len()}))
        .collect();
    dicts.sort_by(|a, b| text(&a["name"]).cmp(text(&b["name"])));
    let warnings = s
        .warnings
        .iter()
        .map(|w| json!({"file":w.event,"path":w.path,"rule":w.rule}))
        .collect::<Vec<_>>();
    let mut plan = json!({
        "info":select(&p.config["info"],&["title","description","version"]),
        "opentp":p.config["opentp"],"cli":crate::VERSION,"targets":p.bases.keys().collect::<Vec<_>>(),
        "taxonomy":entries(p.defs()).map(|(k,f)|json!({"name":k,"title":f["title"]})).collect::<Vec<_>>(),
        "warnings":warnings,"events":p.view().events().map(|e|summary(p,e)).collect::<Vec<_>>(),
        "dictionaries":dicts
    });
    if p.profile() == crate::Spec::December {
        let mut types = p
            .view()
            .types()
            .map(|(id, d)| crate::type_info::summary(s, id, d))
            .collect::<Vec<_>>();
        types.sort_by(|a, b| text(&a["id"]).cmp(text(&b["id"])));
        plan["types"] = Value::Array(types);
        for field in plan["taxonomy"].as_array_mut().unwrap() {
            let f = &p.defs()[text(&field["name"])];
            if let Some(id) = f.get("typeId") {
                field["typeId"] = id.clone();
            }
            if field["title"].is_null() {
                field["title"] = field["name"].clone();
            }
        }
    }
    plan
}
fn sample(f: &Value) -> Option<Value> {
    if let Some(value) = f.get("value").or_else(|| f.get("example")) {
        return Some(value.clone());
    }
    if f["required"] != true {
        return None;
    }
    if let Some(value) = array(&f["enum"]).first() {
        return Some(value.clone());
    }
    Some(match text(&f["type"]) {
        "array" => json!([]),
        "boolean" => true.into(),
        "number" | "integer" => f.get("minimum").cloned().unwrap_or_else(|| json!(1)),
        _ => json!("example"),
    })
}
fn example_text(example: &Value) -> String {
    // Whitespace alone must never push a replayable example over the input limit.
    let pretty = numbers::encode(example, true);
    if pretty.len() <= matching::input::MAX_BYTES {
        pretty
    } else {
        numbers::literal(example)
    }
}
fn event(p: &Plan, e: &Event) -> Value {
    let view = p.view().event(e);
    let mut out = summary(p, view);
    let mut payload = vec![];
    let december =
        (p.profile() == crate::Spec::December).then(|| super::december::Project::new(p, e));
    for target in view.targets() {
        let t = target.target;
        let name = target.id();
        let mut versions = vec![];
        for shape in target.versions() {
            let v = shape.version;
            let mut fields = vec![];
            let mut example = json!({});
            let mut withheld = false;
            for (&key, item) in &shape.fields {
                let def = &item.field;
                if let Some(december) = &december {
                    if protected(def) {
                        withheld = true;
                    } else if shape.required(def) || def.get("example").is_some() {
                        if let Some(v) = december.sample(def) {
                            example[key] = v;
                        } else if shape.required(def) {
                            withheld = true;
                        }
                    }
                    let mut row = december.field(&shape, key, def);
                    row["layers"] = json!(item.layers());
                    fields.push(row);
                    continue;
                }
                let sensitive = protected(def);
                let mut projected = shape.projected(def, p);
                let dict = def["dict"]
                    .as_str()
                    .or_else(|| def["items"]["dict"].as_str());
                if sensitive {
                    withheld = true;
                    projected = select(&projected, &["type", "required", "title", "description"]);
                } else if let Some(value) = sample(&projected) {
                    example[key] = value;
                }
                let mut origins = json!({});
                let mut constraints = json!({});
                for (keyword, value) in entries(&projected) {
                    if keyword.starts_with("x-") {
                        continue;
                    }
                    if keyword != "required" || value == true {
                        origins[keyword] = json!(if keyword == "enum" && def["dict"].is_string() {
                            Source::dictionary(p, text(&def["dict"]))
                        } else {
                            origin::field(p, e, &shape, key, keyword)
                        });
                    }
                    if !matches!(
                        keyword.as_str(),
                        "type" | "title" | "required" | "description" | "example" | "pii"
                    ) {
                        constraints[keyword] = if keyword == "checks" {
                            json!(
                                entries(value)
                                    .filter_map(|(id, v)| (v != false).then_some(id))
                                    .collect::<Vec<_>>()
                            )
                        } else {
                            value.clone()
                        };
                    }
                }
                fields.push(json!({"name":key,"type":projected["type"],"title":projected["title"],
                    "description":projected["description"],"required":projected["required"],"protected":sensitive,
                    "layers":item.layers(),"origins":origins,"constraints":constraints,"example":projected["example"],
                    "dictionary":dict.filter(|_|!sensitive)}));
            }
            versions.push(json!({"id":shape.id(),"current":shape.current(),"deprecated":shape.deprecated,"fields":fields,
                "changes":v.meta.as_ref().and_then(|v|v.get("changes")),"example":example_text(&example),
                "withheld":withheld,"aliases":t.aliases.iter().filter(|(_,name)|*name==&v.key).map(|(a,_)|a).collect::<Vec<_>>()}));
        }
        payload.push(json!({"target":name,"versions":versions}));
    }
    out["payload"] = Value::Array(payload);
    out
}
pub(super) fn request(
    store: &mut Store,
    path: &str,
    q: &Query,
    body: &[u8],
    monitor: Option<&super::coverage::Monitor>,
) -> Result<(u16, Value)> {
    let is_coverage = matches!(path, "/api/coverage" | "/api/coverage/events") && monitor.is_some();
    if !is_coverage
        && !matches!(
            path,
            "/api/status"
                | "/api/plan"
                | "/api/event"
                | "/api/snippet"
                | "/api/dictionary"
                | "/api/type"
                | "/api/search"
                | "/api/overlap"
                | "/api/match"
        )
    {
        return Err((404, "Unknown endpoint"));
    }
    let snapshot = store.current();
    if let Some(m) = monitor {
        m.check(snapshot.as_ref().ok().map(|s| s.generation));
    }
    let Ok(s) = snapshot else {
        return Ok((
            422,
            json!({"error":"Cannot load opentp.yaml, types or the CLI configuration. Run opentp validate for details, then save your changes."}),
        ));
    };
    if !s.problems.is_empty() {
        if path == "/api/snippet" {
            return Err((422, "Fix the plan before requesting tracking code"));
        }
        let issues = s
            .problems
            .iter()
            .take(30)
            .map(|i| json!({"file":i.event,"path":i.path,"rule":i.rule}))
            .collect::<Vec<_>>();
        return Ok((
            422,
            json!({"error":"Fix these plan errors and save to reload.","issues":issues}),
        ));
    }
    let get = |name: &str| q.get(name).map(String::as_str);
    let current_only = || match get("currentOnly") {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err((400, "Invalid currentOnly flag")),
    };
    let generation = s.generation;
    if (matches!(path, "/api/match" | "/api/snippet") || get("generation").is_some())
        && get("generation").and_then(|n| n.parse::<u64>().ok()) != Some(generation)
    {
        return Err((409, "Plan changed. Refresh and submit again."));
    }
    let mut data = match path {
        "/api/status" => json!({"bundle":bundle::DIGEST}),
        "/api/plan" => {
            let mut out = plan(s);
            if monitor.is_some() {
                out["coverageEnabled"] = json!(true);
            }
            out
        }
        "/api/coverage" | "/api/coverage/events" => monitor.unwrap().request(s, path, q)?,
        "/api/snippet" => super::snippet::snippet(s, q)?,
        "/api/event" => {
            let (e, _) = get("key")
                .and_then(|key| s.find(key))
                .ok_or((404, "Unknown event"))?;
            event(&s.plan, e)
        }
        "/api/search" => crate::search::reference(
            s,
            get("q")
                .filter(|q| !q.trim().is_empty() && q.len() <= 1024)
                .ok_or((400, "Invalid search query"))?,
        ),
        "/api/type" => super::december::detail(s, q)?,
        "/api/dictionary" => {
            if s.plan.profile() == crate::Spec::December {
                return Err((404, "This plan uses named types"));
            }
            let name = get("name").ok_or((400, "Specify a dictionary"))?;
            let values = s.plan.dicts.get(name).ok_or((404, "Unknown dictionary"))?;
            json!({"name":name,"type":s.plan.dict_types.get(name),"source":Source::dictionary(&s.plan,name),"values":values})
        }
        "/api/overlap" => {
            let key = get("event").ok_or((400, "Specify an event"))?;
            let mut result = inspect(s, Some(key), get("target"), current_only()?)
                .map_err(|_| (400, "Unknown event or target"))?;
            for pair in result["pairs"].as_array_mut().unwrap() {
                for row in pair["relations"].as_array_mut().unwrap() {
                    if row["replayable"] == true {
                        row["exampleText"] = example_text(&row["example"]).into();
                    }
                }
            }
            result
        }
        "/api/match" => {
            let target = get("target").ok_or((400, "Specify a target"))?;
            s.check_target(target)
                .map_err(|_| (400, "Unknown target"))?;
            let current = current_only()?;
            let hit = match matching::input::parse(body) {
                Ok(hit) => hit,
                Err(e) => return Ok((400, json!({"error":e}))),
            };
            json!(matching::evaluate(s, target, &hit, current, None))
        }
        _ => unreachable!(),
    };
    data["generation"] = json!(generation);
    Ok((200, data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use matching::input::{MAX_BYTES, parse};

    #[test]
    fn pretty_examples_stay_within_the_hit_budget() {
        let short = json!({"method":"card"});
        assert!(example_text(&short).contains('\n'));
        let room = MAX_BYTES - numbers::literal(&json!({"key":""})).len();
        let boundary = json!({"key":"x".repeat(room)});
        assert!(numbers::encode(&boundary, true).len() > MAX_BYTES);
        let text = example_text(&boundary);
        assert_eq!(text.len(), MAX_BYTES);
        assert_eq!(parse(text.as_bytes()).unwrap(), boundary);
    }
}
