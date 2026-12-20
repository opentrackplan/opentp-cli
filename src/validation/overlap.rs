//! Event predicates and the inverted index shared by validation and draft queries.
use crate::{
    diagnostics::Issue,
    model::{Dictionaries, Event, array, display, natural_compare},
    resolver::{Bases, effective, layers::allowed},
    validation::fields::{deprecated, presence},
};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const ABSENT: &str = "\0absent";
pub const PAIR_LIMIT: usize = 20;
pub fn value_token(value: &Value) -> String {
    match value {
        Value::Null => ABSENT.into(),
        Value::String(s) => format!("s:{s}"),
        Value::Number(_) => format!("n:{}", display(value)),
        Value::Bool(v) => format!("b:{v}"),
        _ => format!("j:{}", crate::model::numbers::literal(value)),
    }
}
pub fn field_term(field: &Value, exempt: bool, dicts: &Dictionaries) -> Option<IndexSet<String>> {
    if let Some(v) = field.get("value") {
        return Some([value_token(v)].into_iter().collect());
    }
    if field["type"] == "array" {
        return None;
    }
    let mut result: IndexSet<_> = allowed(field, dicts)?.0.iter().map(value_token).collect();
    if field["required"] != true && presence(field, !exempt).is_none() {
        result.insert(ABSENT.into());
    }
    Some(result)
}

type Terms = Arc<IndexSet<String>>;
type Domains = HashMap<(String, bool), Terms>;

// A named domain can be used in thousands of versions. Presence changes
// whether the absent token is admitted. Local subsets and constants have
// their own terms even when their declaration has a shared base.
fn shared_term(
    field: &Value,
    exempt: bool,
    dicts: &Dictionaries,
    domains: &mut Domains,
) -> Option<Terms> {
    if field.get("value").is_none()
        && field["type"] != "array"
        && let Some((_, Some(id))) = allowed(field, dicts)
    {
        let absent = field["required"] != true && presence(field, !exempt).is_none();
        return Some(Arc::clone(
            domains.entry((id.to_owned(), absent)).or_insert_with(|| {
                Arc::new(field_term(field, exempt, dicts).expect("known finite domain"))
            }),
        ));
    }
    field_term(field, exempt, dicts).map(Arc::new)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Predicate {
    pub constrained: IndexMap<String, Terms>,
    pub fields: IndexSet<String>,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Identical,
    First,
    Second,
    Overlaps,
}
impl Serialize for Kind {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = s.serialize_map(None)?;
        map.serialize_entry(
            "kind",
            match self {
                Self::Identical => "identical",
                Self::Overlaps => "overlaps",
                _ => "contains",
            },
        )?;
        if matches!(self, Self::First | Self::Second) {
            map.serialize_entry(
                "broader",
                if *self == Self::First {
                    "first"
                } else {
                    "second"
                },
            )?
        }
        map.end()
    }
}
impl Predicate {
    pub fn new<'a>(
        fields: impl IntoIterator<Item = (&'a str, &'a Value)>,
        exempt: bool,
        dicts: &Dictionaries,
    ) -> Self {
        Self::cached(fields, exempt, dicts, &mut Domains::new())
    }
    fn cached<'a>(
        fields: impl IntoIterator<Item = (&'a str, &'a Value)>,
        exempt: bool,
        dicts: &Dictionaries,
        domains: &mut Domains,
    ) -> Self {
        let mut result = Self::default();
        for (k, v) in fields {
            result.fields.insert(k.to_owned());
            if let Some(term) = shared_term(v, exempt, dicts, domains) {
                result.constrained.insert(k.to_owned(), term);
            }
        }
        result
    }
    pub fn mismatch<'a>(&'a self, tokens: &HashMap<&str, String>) -> Option<&'a str> {
        self.constrained
            .iter()
            .find(|(key, allowed)| {
                !allowed.contains(tokens.get(key.as_str()).map_or(ABSENT, String::as_str))
            })
            .map(|(key, _)| key.as_str())
    }
    pub fn compare(&self, other: &Predicate) -> Option<Kind> {
        let mut within = true;
        let mut contains = true;
        let mut shared = 0;
        for (name, a) in &self.constrained {
            let Some(b) = other.constrained.get(name) else {
                contains = false;
                continue;
            };
            shared += 1;
            if Arc::ptr_eq(a, b) && !a.is_empty() {
                continue;
            }
            let (small, large) = if a.len() < b.len() { (a, b) } else { (b, a) };
            let common = small.iter().filter(|v| large.contains(*v)).count();
            if common == 0 {
                return None;
            }
            within &= common == a.len();
            contains &= common == b.len();
        }
        within &= shared == other.constrained.len();
        Some(match (within, contains) {
            (true, true) => Kind::Identical,
            (true, false) => Kind::Second,
            (false, true) => Kind::First,
            _ => Kind::Overlaps,
        })
    }
}

#[derive(Default, Serialize)]
pub struct Ignores {
    pub all: bool,
    pub keys: IndexSet<String>,
}
pub fn ignores(ignore: &Value) -> Ignores {
    let mut result = Ignores::default();
    for path in array(ignore).iter().filter_map(|e| e["path"].as_str()) {
        if path == "overlap" {
            result.all = true
        }
        if let Some(key) = path.strip_prefix("overlap.") {
            result.keys.insert(key.to_owned());
        }
    }
    result
}

#[derive(Debug, Serialize)]
pub struct VersionPredicate {
    pub version: String,
    pub index: usize,
    pub predicate: Predicate,
}
pub fn predicates(
    event: &Event,
    config: &Value,
    bases: &Bases,
    dicts: &Dictionaries,
) -> IndexMap<String, Vec<VersionPredicate>> {
    cached_predicates(event, config, bases, dicts, &mut Domains::new())
}
fn cached_predicates(
    event: &Event,
    config: &Value,
    bases: &Bases,
    dicts: &Dictionaries,
    domains: &mut Domains,
) -> IndexMap<String, Vec<VersionPredicate>> {
    let mut out = IndexMap::new();
    for (name, target) in &event.resolved(config, dicts).targets {
        let mut versions = vec![];
        for (index, (key, v)) in target.versions.iter().enumerate() {
            let fields = effective(v, &bases[name], dicts);
            let exempt = v.meta.as_ref().is_some_and(deprecated);
            let predicate = Predicate::cached(
                fields.iter().map(|(&k, e)| (k, e.field.as_ref())),
                exempt,
                dicts,
                domains,
            );
            if predicate.constrained.values().all(|term| !term.is_empty()) {
                versions.push(VersionPredicate {
                    version: key.clone(),
                    index,
                    predicate,
                })
            }
        }
        if !versions.is_empty() {
            out.insert(name.clone(), versions);
        }
    }
    out
}

#[derive(Debug)]
struct Participant {
    path: String,
    key: Option<String>,
    ignored: HashSet<String>,
    hidden: bool,
    targets: Vec<Vec<VersionPredicate>>,
}
impl Participant {
    fn new(
        event: &Event,
        config: &Value,
        bases: &Bases,
        dicts: &Dictionaries,
        inspect: bool,
        domains: &mut Domains,
    ) -> Option<Self> {
        let raw = event.raw();
        let ignores = ignores(&raw["ignore"]);
        if ignores.all && !inspect {
            return None;
        }
        let mut ignored: HashSet<_> = ignores.keys.into_iter().collect();
        if crate::Spec::of(config) == crate::Spec::September {
            if let Some(k) = raw["lifecycle"]["replacedBy"].as_str() {
                ignored.insert(k.into());
            }
            ignored.extend(
                array(&raw["aliases"])
                    .iter()
                    .filter_map(|a| a["key"].as_str().map(str::to_owned)),
            );
        }
        let mut by_target = cached_predicates(event, config, bases, dicts, domains);
        let targets = bases
            .keys()
            .map(|name| by_target.swap_remove(name).unwrap_or_default())
            .collect();
        Some(Self {
            path: event.path.clone(),
            key: raw["key"].as_str().map(str::to_owned),
            ignored,
            hidden: ignores.all,
            targets,
        })
    }
    fn skips(&self, other: &Self) -> bool {
        self.hidden
            || other.hidden
            || other.key.as_ref().is_some_and(|k| self.ignored.contains(k))
            || self.key.as_ref().is_some_and(|k| other.ignored.contains(k))
    }
    fn key(&self) -> &str {
        self.key.as_deref().unwrap_or_default()
    }
    fn label(&self) -> String {
        format!("'{}' ({})", self.key(), self.path)
    }
}

/// Both postings are sorted by canonical participant order. Merge without
/// allocating or visiting an event twice when its versions disagree.
#[derive(Default)]
struct ProbeIds<'a> {
    allowed: &'a [usize],
    free: &'a [usize],
}
impl Iterator for ProbeIds<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let next = match (self.allowed.first(), self.free.first()) {
            (Some(a), Some(b)) => *a.min(b),
            (Some(a), None) | (None, Some(a)) => *a,
            _ => return None,
        };
        // One event can occur on both sides through two different versions.
        if self.allowed.first() == Some(&next) {
            self.allowed = &self.allowed[1..];
        }
        if self.free.first() == Some(&next) {
            self.free = &self.free[1..];
        }
        Some(next)
    }
}

#[derive(Default)]
struct Posting {
    values: HashMap<String, Vec<usize>>,
    free: Vec<usize>,
    defined: usize,
}
#[derive(Default)]
struct TargetIndex {
    identity: HashSet<String>,
    probes: Vec<String>,
    participants: Vec<usize>,
    by_field: HashMap<String, Posting>,
}
// A wide term remains in the exact predicate. Index it as a wildcard
// to avoid once per member per event postings for shared vocabularies.
const POSTING_LIMIT: usize = 128;
impl TargetIndex {
    fn build(participants: &[Participant], t: usize) -> Self {
        let mut out = Self::default();
        for (id, event) in participants.iter().enumerate() {
            let versions = &event.targets[t];
            if versions.is_empty() {
                continue;
            }
            out.participants.push(id);
            for version in versions {
                for (field, allowed) in &version.predicate.constrained {
                    let post = out.by_field.entry(field.clone()).or_default();
                    if allowed.len() > POSTING_LIMIT {
                        continue;
                    }
                    post.defined += 1;
                    for v in allowed.iter() {
                        let ids = post.values.entry(v.clone()).or_default();
                        if ids.last() != Some(&id) {
                            ids.push(id)
                        }
                    }
                }
            }
        }
        // Index only useful partitions. A field that almost nobody defines
        // would require a large complement list and cannot narrow most queries.
        out.identity = out.by_field.keys().cloned().collect();
        let min = out.participants.len().div_ceil(8);
        out.by_field.retain(|_, post| post.defined >= min);
        for (field, post) in &mut out.by_field {
            for &id in &out.participants {
                if participants[id].targets[t].iter().any(|v| {
                    v.predicate
                        .constrained
                        .get(field)
                        .is_none_or(|a| a.len() > POSTING_LIMIT)
                }) {
                    post.free.push(id);
                }
            }
        }
        // Probe only the most selective fields. A field without a posting
        // still participates in the full predicate check below.
        let mut rank: Vec<_> = out
            .by_field
            .iter()
            .map(|(name, post)| {
                let avg = post
                    .values
                    .values()
                    .map(Vec::len)
                    .sum::<usize>()
                    .div_ceil(post.values.len().max(1));
                (post.free.len() + avg, name)
            })
            .collect();
        rank.sort_unstable();
        out.probes = rank.into_iter().take(4).map(|(_, f)| f.clone()).collect();
        out
    }

    fn lookup(&self, tokens: &HashMap<&str, String>, exhaustive: bool) -> ProbeIds<'_> {
        let mut ids = ProbeIds {
            allowed: &self.participants,
            free: &[],
        };
        if exhaustive {
            return ids;
        }
        let mut size = ids.allowed.len();
        for field in &self.probes {
            let post = &self.by_field[field];
            let token = tokens.get(field.as_str()).map_or(ABSENT, String::as_str);
            let bucket = post.values.get(token).map_or(&[][..], Vec::as_slice);
            // Any recognizing version either accepts this typed token or
            // leaves the field free. Each union is a safe superset.
            let bound = bucket.len() + post.free.len();
            if bound < size {
                ids = ProbeIds {
                    allowed: bucket,
                    free: &post.free,
                };
                size = bound;
                if bound == 0 {
                    break;
                }
            }
        }
        ids
    }

    fn candidates(&self, p: &Predicate, start: usize, out: &mut Vec<usize>) {
        let mut best = None;
        let mut size = self.participants.len();
        for (field, terms) in &p.constrained {
            if terms.len() > POSTING_LIMIT {
                continue;
            }
            let Some(post) = self.by_field.get(field) else {
                continue;
            };
            let n = post.free.len()
                + terms
                    .iter()
                    .filter_map(|v| post.values.get(v))
                    .map(Vec::len)
                    .sum::<usize>();
            if n < size {
                size = n;
                best = Some((post, terms))
            }
        }
        let mut add =
            |ids: &[usize]| out.extend_from_slice(&ids[ids.partition_point(|&id| id < start)..]);
        if let Some((post, terms)) = best {
            add(&post.free);
            for term in terms.iter() {
                if let Some(ids) = post.values.get(term) {
                    add(ids)
                }
            }
        } else {
            add(&self.participants)
        }
    }
}
#[derive(Default)]
struct Match {
    records: Option<Vec<(usize, usize, usize, Kind)>>,
    kind: Option<Kind>,
    targets: Vec<usize>,
    free: Vec<String>,
}
impl Match {
    fn compare(&mut self, a: &Participant, b: &Participant, comparisons: &mut usize) {
        self.kind = None;
        if let Some(rows) = &mut self.records {
            rows.clear();
        }
        self.targets.clear();
        self.free.clear();
        for (t, (left, right)) in a.targets.iter().zip(&b.targets).enumerate() {
            for (i, p) in left.iter().enumerate() {
                for (j, q) in right.iter().enumerate() {
                    *comparisons += 1;
                    let first = &p.predicate;
                    let second = &q.predicate;
                    let Some(kind) = first.compare(second) else {
                        continue;
                    };
                    if let Some(rows) = &mut self.records {
                        rows.push((t, i, j, kind));
                    }
                    if self.targets.last() != Some(&t) {
                        self.targets.push(t)
                    }
                    // Prefer identical over containment over partial. For two
                    // containments the first in target and source order wins.
                    if kind == Kind::Identical {
                        self.kind = Some(kind);
                        if first.fields != second.fields {
                            for name in first.fields.symmetric_difference(&second.fields) {
                                if !self.free.contains(name) {
                                    self.free.push(name.clone())
                                }
                            }
                        }
                    } else if matches!(self.kind, None | Some(Kind::Overlaps)) {
                        self.kind = Some(kind)
                    }
                }
            }
        }
        self.free.sort_by(|a, b| natural_compare(a, b));
    }
}
fn names(indices: impl Iterator<Item = usize>, targets: &[String]) -> String {
    indices
        .map(|t| targets[t].as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Default)]
struct Attached {
    counts: [usize; 4],
    targets: Vec<bool>,
    examples: Vec<String>,
    details: Vec<String>,
}
impl Attached {
    fn add(
        &mut self,
        m: &Match,
        other: &Participant,
        own: &Participant,
        targets: &[String],
        reversed: bool,
    ) {
        let Some(kind) = m.kind else { return };
        let group = match kind {
            Kind::Identical => 0,
            Kind::Overlaps => 3,
            Kind::First | Kind::Second if (kind == Kind::Second) == reversed => 1,
            _ => 2,
        };
        self.counts[group] += 1;
        if self.targets.is_empty() {
            self.targets.resize(targets.len(), false)
        }
        for &t in &m.targets {
            self.targets[t] = true
        }
        if self.examples.len() < 3 {
            self.examples.push(other.label())
        }
        // Traversal order already sorts the other paths for each owner.
        if self.counts.iter().sum::<usize>() > PAIR_LIMIT {
            return;
        }
        self.details
            .push(pair_message(m, other, own, targets, group));
    }
    fn finish(self, event: &Participant, targets: &[String], error: bool) -> Vec<Issue> {
        let count: usize = self.counts.iter().sum();
        let make = |message: String| {
            let issue = Issue::new("payload", message)
                .for_event(&event.path)
                .with_rule("overlap");
            if error { issue } else { issue.warning() }
        };
        if count <= PAIR_LIMIT {
            return self.details.into_iter().map(make).collect();
        }
        let labels = [
            "identical",
            "contained in this event",
            "containing this event",
            "partial",
        ];
        let counts = self
            .counts
            .into_iter()
            .zip(labels)
            .filter(|(n, _)| *n > 0)
            .map(|(n, label)| format!("{n} {label}"))
            .collect::<Vec<_>>()
            .join(", ");
        let list = names((0..targets.len()).filter(|&t| self.targets[t]), targets);
        vec![make(format!(
            "Overlaps with {count} other events on {list} ({counts}); for example {}",
            self.examples.join(", ")
        ))]
    }
}
fn pair_message(
    m: &Match,
    other: &Participant,
    own: &Participant,
    targets: &[String],
    group: usize,
) -> String {
    let reason = match group {
        0 => {
            let mut s = "identical: no constrained field tells them apart".to_owned();
            if !m.free.is_empty() {
                s.push_str("; they differ only in free fields: ");
                s.push_str(&m.free.join(", "));
            }
            s
        }
        1 | 2 => {
            let (narrow, broad) = if group == 1 {
                (other, own)
            } else {
                (own, other)
            };
            format!(
                "every hit of '{}' also matches '{}'",
                narrow.key(),
                broad.key()
            )
        }
        _ => "some hits match both".to_owned(),
    };
    format!(
        "Overlaps with event {} on {}: {reason}",
        other.label(),
        names(m.targets.iter().copied(), targets)
    )
}
pub fn weight(message: &str) -> usize {
    message
        .strip_prefix("Overlaps with ")
        .and_then(|s| s.split_once(" other events on "))
        .and_then(|(n, _)| n.parse().ok())
        .unwrap_or(1)
}

/// Retained by an MCP snapshot for repeated draft checks. No writable state is
/// borrowed from a plan, so refreshing the snapshot also drops the old index.
pub struct OverlapIndex {
    events: Vec<Participant>,
    targets: Vec<String>,
    indexes: Vec<TargetIndex>,
}
impl OverlapIndex {
    pub fn new<'a>(
        events: impl IntoIterator<Item = &'a Event>,
        config: &Value,
        bases: &Bases,
        dicts: &Dictionaries,
    ) -> Self {
        Self::build(events, config, bases, dicts, false)
    }
    pub fn inspect(plan: &crate::config::plan::Plan) -> Self {
        Self::build(&plan.events, &plan.config, &plan.bases, &plan.dicts, true)
    }
    fn build<'a>(
        events: impl IntoIterator<Item = &'a Event>,
        config: &Value,
        bases: &Bases,
        dicts: &Dictionaries,
        inspect: bool,
    ) -> Self {
        let mut domains = Domains::new();
        let mut events: Vec<_> = events
            .into_iter()
            .filter_map(|e| Participant::new(e, config, bases, dicts, inspect, &mut domains))
            .collect();
        events.sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
        Self {
            indexes: (0..bases.len())
                .map(|t| TargetIndex::build(&events, t))
                .collect(),
            events,
            targets: bases.keys().cloned().collect(),
        }
    }
    pub(crate) fn point<'s, 'h>(
        &'s self,
        target: &str,
        hit: &'h Value,
        exhaustive: bool,
    ) -> (
        HashMap<&'h str, String>,
        impl Iterator<Item = (&'s str, &'s VersionPredicate)> + use<'s>,
    ) {
        let index = self.targets.iter().position(|name| name == target);
        let mut tokens = HashMap::new();
        let mut ids = ProbeIds::default();
        if let Some(t) = index {
            let ix = &self.indexes[t];
            // Avoid formatting unused collector IDs, timestamps and contexts.
            if ix.identity.len() < hit.as_object().map_or(0, |v| v.len()) {
                for name in &ix.identity {
                    if let Some((key, value)) = hit.as_object().and_then(|v| v.get_key_value(name))
                    {
                        tokens.insert(key.as_str(), value_token(value));
                    }
                }
            } else {
                for (key, value) in crate::model::entries(hit) {
                    if ix.identity.contains(key) {
                        tokens.insert(key.as_str(), value_token(value));
                    }
                }
            }
            ids = ix.lookup(&tokens, exhaustive);
        }
        let terms = ids.flat_map(move |id| {
            let event = &self.events[id];
            event.targets[index.expect("participant has a target")]
                .iter()
                .map(move |term| (event.key(), term))
        });
        (tokens, terms)
    }

    fn candidates(&self, event: &Participant, start: usize, out: &mut Vec<usize>) {
        out.clear();
        for (t, index) in self.indexes.iter().enumerate() {
            for v in &event.targets[t] {
                index.candidates(&v.predicate, start, out)
            }
        }
        if !out.is_sorted() {
            out.sort_unstable()
        }
        out.dedup();
    }
    fn visit(&self, mut visit: impl FnMut(usize, usize, &Match)) -> usize {
        let Ok(count) = self.traverse(false, |i, j, m| {
            visit(i, j, m);
            Ok::<_, std::convert::Infallible>(())
        });
        count
    }
    fn traverse<E>(
        &self,
        inspect: bool,
        mut visit: impl FnMut(usize, usize, &Match) -> Result<(), E>,
    ) -> Result<usize, E> {
        let mut ids = Vec::new();
        let mut m = Match {
            records: inspect.then(Vec::new),
            ..Match::default()
        };
        let mut comparisons = 0;
        for (i, first) in self.events.iter().enumerate() {
            self.candidates(first, i + 1, &mut ids);
            for &j in &ids {
                let second = &self.events[j];
                if !inspect && first.skips(second) {
                    continue;
                }
                m.compare(first, second, &mut comparisons);
                if m.kind.is_some() {
                    visit(i, j, &m)?;
                }
            }
        }
        Ok(comparisons)
    }
    pub fn all(&self, error: bool) -> Vec<Issue> {
        let mut attached: Vec<_> = (0..self.events.len())
            .map(|_| Attached::default())
            .collect();
        self.visit(|i, j, m| {
            let reverse = m.kind == Some(Kind::Second);
            let (a, b) = if reverse { (j, i) } else { (i, j) };
            attached[a].add(m, &self.events[b], &self.events[a], &self.targets, reverse)
        });
        attached
            .into_iter()
            .zip(&self.events)
            .flat_map(|(a, e)| a.finish(e, &self.targets, error))
            .collect()
    }
    /// Stream unsummarized pairs, returning the number of version comparisons.
    pub fn pairs(&self, mut emit: impl FnMut(&str, &str, String)) -> usize {
        self.visit(|i, j, m| {
            let (a, b, group) = match m.kind {
                Some(Kind::Second) => (j, i, 1),
                Some(Kind::First) => (i, j, 1),
                Some(Kind::Identical) => (i, j, 0),
                _ => (i, j, 3),
            };
            let (own, other) = (&self.events[a], &self.events[b]);
            emit(
                &own.path,
                &other.path,
                pair_message(m, other, own, &self.targets, group),
            );
        })
    }
    pub fn draft(
        &self,
        event: &Event,
        config: &Value,
        bases: &Bases,
        dicts: &Dictionaries,
        error: bool,
    ) -> Vec<Issue> {
        let Some(draft) = Participant::new(event, config, bases, dicts, false, &mut Domains::new())
        else {
            return vec![];
        };
        let mut attached = Attached::default();
        let mut ids = vec![];
        self.candidates(&draft, 0, &mut ids);
        let mut m = Match::default();
        let mut comparisons = 0;
        for id in ids {
            let other = &self.events[id];
            if other.path == draft.path || draft.skips(other) {
                continue;
            }
            let reversed = draft.path.encode_utf16().gt(other.path.encode_utf16());
            if reversed {
                m.compare(other, &draft, &mut comparisons)
            } else {
                m.compare(&draft, other, &mut comparisons)
            }
            attached.add(&m, other, &draft, &self.targets, reversed);
        }
        attached.finish(&draft, &self.targets, error)
    }
}

/// A concrete relation before validation suppresses or groups any warnings.
#[derive(Clone, Copy)]
pub struct Relation<'a> {
    pub keys: [&'a str; 2],
    pub target: &'a str,
    pub terms: [&'a VersionPredicate; 2],
    pub kind: Kind,
    pub owner: Option<&'a str>,
}
impl OverlapIndex {
    pub(crate) fn relations<'a>(
        &'a self,
        mut emit: impl FnMut(Relation<'a>) -> Result<(), String>,
    ) -> Result<usize, String> {
        self.traverse(true, |i, j, m| {
            let (left, right) = (&self.events[i], &self.events[j]);
            let owner = (!left.skips(right)).then(|| {
                if m.kind == Some(Kind::Second) {
                    right.key()
                } else {
                    left.key()
                }
            });
            for &(t, a, b, kind) in m.records.as_ref().unwrap() {
                let mut keys = [left.key(), right.key()];
                let mut terms = [&left.targets[t][a], &right.targets[t][b]];
                let mut kind = kind;
                if keys[1] < keys[0] {
                    keys.swap(0, 1);
                    terms.swap(0, 1);
                    kind = match kind {
                        Kind::First => Kind::Second,
                        Kind::Second => Kind::First,
                        other => other,
                    };
                }
                emit(Relation {
                    keys,
                    target: &self.targets[t],
                    terms,
                    kind,
                    owner,
                })?;
            }
            Ok(())
        })
    }
}
