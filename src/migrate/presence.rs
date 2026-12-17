//! January separates a pinned value from presence. A September constant is
//! always present, even when the optional flag came from a different layer.
use super::{
    report::PresenceChange,
    scan::{File, inside},
};
use crate::{PREVIOUS_SPEC_VERSION, model::entries, resolver};
use indexmap::{IndexMap, IndexSet};
use std::path::Path;

pub(super) fn changes(config: &File, events: &[&File], root: Option<&Path>) -> Vec<PresenceChange> {
    let source = config.data();
    let spec = &source["spec"];
    let catalog = &spec["events"]["payload"]["schema"];
    let shared = &spec["targets"]["all"]["schema"];
    let january = config.version() == PREVIOUS_SPEC_VERSION;
    let mut changes = vec![];
    let dicts = Default::default();
    for file in events {
        if !inside(root, &file.abs) || (!january && file.version() != PREVIOUS_SPEC_VERSION) {
            continue;
        }
        let payload = &file.data()["event"]["payload"];
        let resolved = resolver::resolve(payload, source, &dicts);
        let mut affected = IndexMap::<(&str, &str), Vec<String>>::new();
        for (target, plan) in &resolved.targets {
            let platform = &spec["targets"][target]["schema"];
            for version in plan.versions.values() {
                let schema = &version.schema;
                // The old global schema declared common fields. In a September
                // root only a late January event is being converted.
                let mut names: IndexSet<&str> = entries(schema).map(|(k, _)| k.as_str()).collect();
                if january {
                    for base in [catalog, shared, platform] {
                        names.extend(
                            entries(base)
                                .filter(|(_, f)| f.get("value").is_some())
                                .map(|(k, _)| k.as_str()),
                        );
                    }
                }
                for name in names {
                    let layers = [
                        &catalog[name],
                        &shared[name],
                        &platform[name],
                        &schema[name],
                    ];
                    if layers.iter().any(|d| d["required"] == true) {
                        continue;
                    }
                    if !january
                        && layers[..3].iter().any(|d| {
                            d.get("value").is_some()
                                || matches!(d["policy"].as_str(), Some("fixed" | "restricted"))
                        })
                    {
                        continue;
                    }
                    if layers
                        .iter()
                        .any(|d| d.get("value").is_some_and(|v| !v.is_null()))
                    {
                        affected
                            .entry((&version.written_path, name))
                            .or_default()
                            .push(target.clone());
                    }
                }
            }
        }
        changes.extend(
            affected
                .into_iter()
                .map(|((path, field), targets)| PresenceChange {
                    file: file.rel.clone(),
                    path: format!("{path}.{field}"),
                    field: field.to_owned(),
                    targets,
                }),
        );
    }
    changes.sort_by(|a, b| (&a.file, &a.path, &a.field).cmp(&(&b.file, &b.path, &b.field)));
    changes
}
