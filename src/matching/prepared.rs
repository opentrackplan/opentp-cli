//! Prepare the effective shapes once per observation session. Workers share
//! this immutable table and reuse a small, payload-free result buffer.
use super::{Selection, Verdict, validate::assess, visit};
use crate::{model::text, resolver::Shape, snapshot::Snapshot};
use serde_json::Value;
use std::collections::HashMap;

pub(crate) struct Pair<'s> {
    pub key: &'s str,
    pub target: &'s str,
    pub status: &'s str,
    pub versions: Vec<Shape<'s>>,
}

pub(crate) struct Prepared<'s> {
    snapshot: &'s Snapshot,
    ids: HashMap<&'s str, HashMap<&'s str, usize>>,
    pub pairs: Vec<Pair<'s>>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Fact {
    pub pair: usize,
    pub version: usize,
    pub verdict: Verdict,
    pub unconstrained: bool,
}

#[derive(Default)]
pub(crate) struct Facts {
    pub outcome: &'static str,
    pub historical_only: bool,
    pub versions: Vec<Fact>,
}

impl<'s> Prepared<'s> {
    pub fn new(snapshot: &'s Snapshot, targets: &[String]) -> Self {
        let mut pairs = Vec::new();
        for event in snapshot.plan.view().events() {
            for target in event
                .targets()
                .filter(|t| targets.iter().any(|id| id == t.id()))
            {
                let status = text(&event.event.raw()["lifecycle"]["status"]);
                pairs.push(Pair {
                    key: &event.event.key,
                    target: target.id(),
                    status: if status.is_empty() { "active" } else { status },
                    versions: target.versions().collect(),
                });
            }
        }
        pairs.sort_unstable_by_key(|p| (p.key, p.target));
        let mut ids = HashMap::<_, HashMap<_, _>>::new();
        for (i, pair) in pairs.iter().enumerate() {
            ids.entry(pair.target).or_default().insert(pair.key, i);
        }
        snapshot.overlap();
        Self {
            snapshot,
            ids,
            pairs,
        }
    }

    /// The caller has already routed this object into the selected scope.
    pub fn classify(&self, target: &str, hit: &Value, out: &mut Facts) {
        out.versions.clear();
        let results = visit(
            self.snapshot,
            target,
            hit,
            Selection::default(),
            |key, _, term| {
                let pair = self.ids[target][key];
                let shape = &self.pairs[pair].versions[term.index];
                let verdict = assess(&self.snapshot.plan, shape, hit, None);
                out.versions.push(Fact {
                    pair,
                    version: term.index,
                    verdict,
                    unconstrained: term.predicate.constrained.is_empty(),
                });
                verdict
            },
        );
        out.outcome = results.outcome();
        out.historical_only = results.valid > 0 && !results.current_valid;
    }
}
