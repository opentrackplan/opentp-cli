use super::http::{Query, Result};
use crate::{
    generators::{Context, example, select},
    model::{array, text},
    snapshot::Snapshot,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const LANGUAGES: &[&str] = &["ts", "kotlin", "swift"];

/// Only use explicit code runs. Never read a template, output path or hit.
pub(super) fn snippet(s: &Snapshot, q: &Query) -> Result<Value> {
    if q.keys().any(|name| {
        !matches!(
            name.as_str(),
            "generation" | "key" | "language" | "target" | "run"
        )
    }) {
        return Err((400, "Unknown snippet option"));
    }
    let get = |key: &str| q.get(key).map(String::as_str);
    let key = get("key").ok_or((400, "Specify an event"))?;
    let (e, _) = s.find(key).ok_or((404, "Unknown event"))?;
    let target = get("target").ok_or((400, "Specify a target"))?;
    let p = &s.plan;
    let view = p.view().event(e);
    let t = view
        .target(target)
        .ok_or((400, "Target does not cover this event"))?;
    let current = t
        .current()
        .map_err(|_| (422, "Cannot resolve the current version"))?;
    let matching = array(&p.settings["generate"]["run"])
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            LANGUAGES.contains(&text(&r["generator"]))
                && (r["target"] == target || (r.get("target").is_none() && p.bases.len() == 1))
                && select::matches(r, &e.taxonomy, &view.resolved.covered)
        })
        .collect::<Vec<_>>();
    let preferred = matching
        .iter()
        .map(|(_, r)| text(&r["generator"]))
        .collect::<BTreeSet<_>>();
    let lang = get("language").unwrap_or_else(|| {
        if preferred.len() == 1 {
            preferred.first().copied().unwrap_or("ts")
        } else {
            "ts"
        }
    });
    if !LANGUAGES.contains(&lang) {
        return Err((400, "Invalid snippet language"));
    }
    let choices = matching
        .into_iter()
        .filter(|(_, r)| r["generator"] == lang)
        .collect::<Vec<_>>();
    let ids = choices.iter().map(|(i, _)| *i).collect::<Vec<_>>();
    let mut result = json!({"key":e.key,"target":target,"version":current.id(),"language":lang,"runs":ids,"preferred":preferred.len()==1});
    let selected = if let Some(value) = get("run") {
        let i = value
            .parse::<usize>()
            .map_err(|_| (400, "Invalid run index"))?;
        Some(
            *choices
                .iter()
                .find(|(j, _)| *j == i)
                .ok_or((400, "Run does not match this selection"))?,
        )
    } else if choices.len() > 1
        && choices[1..].iter().any(|(_, v)| {
            v["events"] != choices[0].1["events"] || v["package"] != choices[0].1["package"]
        })
    {
        result["status"] = "chooseRun".into();
        return Ok(result);
    } else {
        choices.first().copied()
    };
    let mut options = json!({"target":target});
    let mut filter = options.clone();
    if let Some((id, r)) = selected {
        result["run"] = json!(id);
        if let Some(pkg) = r.get("package") {
            options["package"] = pkg.clone()
        }
        filter["events"] = r["events"].clone();
    }
    let events = select::select(p, &filter);
    let ctx = Context {
        plan: p,
        tracker: &s.tracker.binding,
        options: &options,
        events: &events,
    };
    match example::render(&ctx, &e.key, lang) {
        Ok(value) => {
            for k in ["status", "imports", "code", "fields"] {
                if let Some(item) = value.get(k) {
                    result[k] = item.clone();
                }
            }
        }
        Err(reason) => result["status"] = reason.into(),
    }
    Ok(result)
}
