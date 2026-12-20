//! Compare resolved contracts. Keep source edits grouped independently of
//! the number of events, targets and versions that inherit them.
mod compare;
mod git;
mod records;
mod relations;
mod render;

use crate::{
    cli::{Command, Options},
    diagnostics::{Log, report, stdout},
    model::{array, numbers::literal, text},
    resolver::{Shape, origin::Source},
    snapshot::Snapshot,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Impact {
    key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deprecated: Option<bool>,
}
impl Impact {
    fn event(key: &str) -> Self {
        Self {
            key: key.into(),
            target: None,
            version: None,
            current: None,
            deprecated: None,
        }
    }
    fn target(key: &str, target: &str) -> Self {
        Self {
            target: Some(target.into()),
            ..Self::event(key)
        }
    }
    fn shape(key: &str, v: &Shape<'_>) -> Self {
        Self {
            version: Some(v.id().map(str::to_owned)),
            current: Some(v.current()),
            deprecated: Some(v.deprecated),
            ..Self::target(key, &v.target.target)
        }
    }
}

#[derive(Default)]
struct Changes {
    groups: BTreeMap<String, (Value, BTreeSet<Impact>)>,
}
impl Changes {
    fn add(
        &mut self,
        kind: &str,
        category: &str,
        effects: &[&str],
        details: Value,
        sources: [Option<Source>; 2],
        impact: Option<&Impact>,
    ) {
        let mut data = json!({"kind":kind,"category":category,"effects":effects,"details":details,"beforeSource":sources[0],"afterSource":sources[1]});
        data.sort_all_objects();
        let entry = self
            .groups
            .entry(literal(&data))
            .or_insert_with(|| (data, BTreeSet::new()));
        if let Some(i) = impact {
            entry.1.insert(i.clone());
        }
    }
    fn finish(self) -> (Vec<Value>, usize, usize) {
        let mut keys = BTreeSet::new();
        let mut shapes = BTreeSet::new();
        let groups = self
            .groups
            .into_values()
            .map(|(mut group, affected)| {
                for item in &affected {
                    keys.insert(item.key.clone());
                    if let Some(version) = &item.version {
                        shapes.insert((item.key.clone(), item.target.clone(), version.clone()));
                    }
                }
                group["affected"] = json!(affected);
                group["impactCount"] = json!(affected.len());
                group
            })
            .collect();
        (groups, keys.len(), shapes.len())
    }
}

fn details(before: &Value, after: &Value) -> Value {
    json!({"before":before,"after":after})
}
fn compare(base: &Snapshot, head: &Snapshot, commit: Option<String>) -> Result<Value, String> {
    let mut changes = Changes::default();
    let map = compare::plans(base, head, &mut changes)?;
    let delta = relations::delta(base, head, &map)?;
    let (changes, events, shapes) = changes.finish();
    let count = |category: &str| changes.iter().filter(|v| v["category"] == category).count();
    let mut summary = json!({"changes":changes.len(),"breaking":count("breaking"),"review":count("review"),
        "affectedEvents":events,"affectedShapes":shapes,"newKeyPairs":delta.new_keys,"newVersionPairs":delta.new.len(),
        "changedIntersections":delta.changed.len(),"comparisons":delta.comparisons});
    summary["documentation"] = count("documentation").into();
    Ok(json!({
        "base":{"opentp":base.plan.config["opentp"],"commit":commit},
        "head":{"opentp":head.plan.config["opentp"]},
        "summary":summary,"changes":changes,"newOverlaps":delta.new,"changedIntersections":delta.changed
    }))
}
pub(crate) fn run(o: &Options, log: Log) -> Result<u8, String> {
    let local;
    let (root, commit) = if let Some(dir) = &o.base_dir {
        (dir.clone(), None)
    } else {
        let reference = o.base.as_deref().unwrap_or("HEAD");
        let (dir, hash) =
            git::snapshot(&o.root, reference).map_err(|e| format!("Base '{reference}': {e}"))?;
        local = dir;
        (local.path().to_owned(), Some(hash))
    };
    let (base, mut before) = crate::locations::capture(o.locations, || {
        Snapshot::inspect(
            &Options {
                command: Command::Diff,
                root,
                ..Options::default()
            },
            log,
        )
    });
    let base = base.map_err(|e| format!("Base plan: {e}"))?;
    let (head, mut after) = crate::locations::capture(o.locations, || Snapshot::inspect(o, log));
    let head = head.map_err(|e| format!("Working plan: {e}"))?;
    let mut data = compare(&base, &head, commit)?;
    let failed: Vec<_> = o
        .fail_on
        .iter()
        .filter(|key| match key.as_str() {
            "breaking" => array(&data["changes"])
                .iter()
                .any(|c| text(&c["category"]) == "breaking"),
            "new-overlap" => !array(&data["newOverlaps"]).is_empty(),
            _ => false,
        })
        .collect();
    data["failedPolicies"] = json!(failed);
    if o.locations {
        before.changes(&base, &mut data, "before");
        after.changes(&head, &mut data, "after");
        after.pairs(&head, &mut data);
    }
    if o.json {
        report(&data)?;
    } else {
        stdout(&render::render(&data, o.markdown))?;
    }
    Ok(u8::from(!failed.is_empty()))
}
