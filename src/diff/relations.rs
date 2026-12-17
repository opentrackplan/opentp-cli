use crate::{inspection::Intersection, snapshot::Snapshot, validation::overlap::Relation};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialOrd, Ord, PartialEq, Eq)]
struct Id {
    keys: [String; 2],
    target: String,
    versions: [Option<String>; 2],
}
pub(super) struct Delta {
    pub new: Vec<Value>,
    pub changed: Vec<Value>,
    pub new_keys: usize,
    pub comparisons: usize,
}

fn id(s: &Snapshot, r: Relation<'_>, map: &BTreeMap<String, String>) -> Id {
    let mut keys = r
        .keys
        .map(|k| map.get(k).cloned().unwrap_or_else(|| k.into()));
    let mut versions = r.versions(s).map(|name| name.map(str::to_owned));
    if keys[0] > keys[1] {
        keys.swap(0, 1);
        versions.swap(0, 1);
    }
    Id {
        keys,
        target: r.target.into(),
        versions,
    }
}
fn within(a: &Intersection, b: &Intersection) -> bool {
    b.iter()
        .all(|(k, allowed)| a.get(k).is_some_and(|set| set.is_subset(allowed)))
}

pub(super) fn delta(
    base: &Snapshot,
    head: &Snapshot,
    map: &BTreeMap<String, String>,
) -> Result<Delta, String> {
    let mut prior = BTreeMap::new();
    let mut existing = BTreeSet::new();
    let left = base.overlap().relations(|r| {
        let key = id(base, r, map);
        existing.insert(key.keys.clone());
        prior.insert(key, (r.current(base) == [true, true], r));
        Ok(())
    })?;
    let mut new = BTreeMap::new();
    let mut changed = BTreeMap::new();
    let mut new_keys = BTreeSet::new();
    let empty = BTreeMap::new();
    let right = head.overlap().relations(|r| {
        let key = id(head, r, &empty);
        let reason = match prior.get(&key) {
            None => "newRelation",
            Some((false, _)) if r.current(head) == [true, true] => "newlyCurrent",
            Some((_, old)) => {
                let before = old.intersection();
                let after = r.intersection();
                if before != after {
                    let kind = if within(&before, &after) {
                        "wider"
                    } else if within(&after, &before) {
                        "narrower"
                    } else {
                        "different"
                    };
                    changed.insert(
                        key,
                        json!({"keys":r.keys,"reason":kind,"relation":r.evidence(head)?}),
                    );
                }
                return Ok(());
            }
        };
        if !existing.contains(&key.keys) {
            new_keys.insert(key.keys.clone());
        }
        new.insert(
            key,
            json!({"keys":r.keys,"reason":reason,"relation":r.evidence(head)?}),
        );
        Ok(())
    })?;
    Ok(Delta {
        new: new.into_values().collect(),
        changed: changed.into_values().collect(),
        new_keys: new_keys.len(),
        comparisons: left + right,
    })
}
