//! Validate the full key namespace, including the files a draft would replace.
use crate::{
    diagnostics::Issue,
    model::{Event, array},
};
use std::collections::{HashMap, HashSet, hash_map::Entry};

const SUCCESSOR: &str = "event.lifecycle.replacedBy";

// Drafts recheck the complete namespace. Keep one borrowed owner per key and
// format the location only when a conflict is actually reported.
enum Owner<'a> {
    Key(&'a Event),
    Alias(&'a Event, usize),
}
impl std::fmt::Display for Owner<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Key(e) => write!(f, "{} event.key", e.path),
            Self::Alias(e, i) => write!(f, "{} event.aliases[{i}].key", e.path),
        }
    }
}

pub(crate) fn issues<'a>(
    events: impl Iterator<Item = &'a Event>,
    proposed_keys: bool,
) -> Vec<Issue> {
    let mut files: Vec<_> = events.collect();
    files.sort_by_key(|event| &event.path);
    let mut out = vec![];
    let mut owners = HashMap::with_capacity(files.len());
    let mut paths = HashMap::with_capacity(files.len());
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
        match owners.entry(key) {
            Entry::Occupied(first) => out.push(
                Issue::new(
                    "event.key",
                    format!(
                        "Duplicate event key '{key}' (already used in '{}')",
                        first.get()
                    ),
                )
                .with_rule("historyAlias")
                .for_event(&e.path),
            ),
            Entry::Vacant(slot) => {
                slot.insert(Owner::Key(e));
            }
        }
    }

    let mut next = HashMap::new();
    for &event in &files {
        for (i, alias) in array(&event.raw()["aliases"]).iter().enumerate() {
            let Some(name) = alias["key"].as_str() else {
                continue;
            };
            match owners.entry(name) {
                Entry::Occupied(owner) => out.push(
                    Issue::new(
                        format!("event.aliases[{i}].key"),
                        format!("Alias '{name}' is already owned by {}", owner.get()),
                    )
                    .with_rule("historyAlias")
                    .for_event(&event.path),
                ),
                Entry::Vacant(slot) => {
                    slot.insert(Owner::Alias(event, i));
                }
            }
        }
        if let Some(key) = event.raw()["lifecycle"]["replacedBy"].as_str() {
            if let Some(Owner::Key(successor)) = owners.get(key) {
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
    if next.is_empty() {
        return out;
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
