//! Validate the full key namespace, including the files a draft would replace.
use crate::{
    diagnostics::Issue,
    model::{Event, array},
};
use std::collections::{HashMap, HashSet};

const SUCCESSOR: &str = "event.lifecycle.replacedBy";

pub(crate) fn issues<'a>(
    events: impl Iterator<Item = &'a Event>,
    proposed_keys: bool,
) -> Vec<Issue> {
    let mut files: Vec<_> = events.collect();
    files.sort_by_key(|event| &event.path);
    let mut out = vec![];
    let mut canonical = HashMap::new();
    let mut owners = HashMap::new();
    let mut paths = HashMap::new();
    for &e in &files {
        if let Some((stem, _)) = e.path.rsplit_once('.')
            && let Some(other) = paths.insert(stem, &e.path)
        {
            let message = format!(
                "The same logical event path also exists as '{other}'. Keep a single YAML file."
            );
            out.push(
                Issue::new("", message)
                    .with_rule("eventPath")
                    .for_event(&e.path),
            );
        }
        let key = if proposed_keys {
            e.expected.as_deref().unwrap_or(&e.key)
        } else {
            &e.key
        };
        if let Some(first) = owners.get(key) {
            out.push(
                Issue::new(
                    "event.key",
                    format!("Duplicate event key '{key}' (already used in '{first}')"),
                )
                .with_rule("historyAlias")
                .for_event(&e.path),
            );
        } else {
            owners.insert(key, format!("{} event.key", e.path));
            canonical.insert(key, e);
        }
    }

    let mut next = HashMap::new();
    for &event in &files {
        for (i, alias) in array(&event.raw()["aliases"]).iter().enumerate() {
            let Some(name) = alias["key"].as_str() else {
                continue;
            };
            let at = format!("event.aliases[{i}].key");
            if let Some(owner) = owners.get(name) {
                out.push(
                    Issue::new(&at, format!("Alias '{name}' is already owned by {owner}"))
                        .with_rule("historyAlias")
                        .for_event(&event.path),
                );
            } else {
                owners.insert(name, format!("{} {at}", event.path));
            }
        }
        if let Some(key) = event.raw()["lifecycle"]["replacedBy"].as_str() {
            if let Some(successor) = canonical.get(key) {
                next.insert(event.path.as_str(), *successor);
            } else {
                let message = format!(
                    "No canonical event with key '{key}'. A successor must use its current key."
                );
                out.push(
                    Issue::new(SUCCESSOR, message)
                        .with_rule("replacement")
                        .for_event(&event.path),
                );
            }
        }
    }
    // A vertex has at most one outgoing edge. Mark completed chains once and
    // keep the current path separate so converging chains stay legal.
    let mut done = HashSet::new();
    for mut event in files {
        if done.contains(event.path.as_str()) {
            continue;
        }
        let mut chain = Vec::new();
        let mut indices = HashMap::new();
        while let Some(&successor) = next.get(event.path.as_str()) {
            if done.contains(event.path.as_str()) {
                break;
            }
            if let Some(start) = indices.insert(event.path.as_str(), chain.len()) {
                let cycle = chain[start..].join(" -> ");
                out.push(
                    Issue::new(
                        SUCCESSOR,
                        format!("Replacement cycle: {cycle} -> {}", event.path),
                    )
                    .with_rule("replacement")
                    .for_event(&event.path),
                );
                break;
            }
            chain.push(event.path.as_str());
            event = successor;
        }
        done.extend(chain);
    }
    out
}
