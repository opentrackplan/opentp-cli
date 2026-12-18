//! Payload-free, mergeable counters. A worker owns one sparse delta at a time.
//! All IDs are local to the same validated plan generation.
use super::{
    Timestamp,
    config::{MAX_COUNT, Routing},
};
use crate::matching::{
    Verdict, input,
    prepared::{Facts, Prepared},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAX_KEYS: usize = 32;
const MAX_PAIRS: usize = 1000;

macro_rules! counters {
    ($name:ident { $($field:ident),+ $(,)? }) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all="camelCase", deny_unknown_fields)]
        pub struct $name { $(pub $field:u64),+ }
        impl $name {
            fn merge(&mut self, other:&Self) -> Result<(),String> {
                $(self.$field = add(self.$field, other.$field)?;)+
                Ok(())
            }
        }
    };
}

fn add(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b)
        .filter(|n| *n <= MAX_COUNT)
        .ok_or_else(|| "Coverage count exceeds the supported range".into())
}

counters!(Traffic {
    records,
    malformed,
    unrouted,
    evaluated,
    matched,
    invalid,
    incomplete,
    ambiguous,
    unmatched,
    matched_current,
    matched_historical_only,
    eligible_current
});
counters!(Evidence {
    recognized_hits,
    current_hits,
    historical_only_hits,
    ambiguous_hits,
    invalid_hits,
    incomplete_hits,
    unconstrained_hits
});
counters!(Versions {
    recognized,
    valid,
    invalid,
    incomplete
});
counters!(Diagnostics {
    blank_lines,
    filtered_by_time,
    unconstrained_hits,
    large_collision_hits,
    omitted_pair_observations
});

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairStats {
    pub hits: Evidence,
    pub versions: BTreeMap<usize, Versions>,
    pub last_seen: Option<Timestamp>,
    pub last_covered: Option<Timestamp>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Stats {
    pub traffic: Traffic,
    pub targets: BTreeMap<usize, Traffic>,
    pub pairs: BTreeMap<usize, PairStats>,
    pub collisions: BTreeMap<usize, BTreeMap<usize, u64>>,
    pub collision_count: usize,
    pub reasons: BTreeMap<String, u64>,
    pub diagnostics: Diagnostics,
}

pub enum Record<'a> {
    Bytes(&'a [u8]),
    Projected(&'a [u8]),
    Oversize,
    Tombstone,
}

impl Traffic {
    fn observe(&mut self, facts: &Facts, eligible: bool) {
        self.records += 1;
        self.evaluated += 1;
        match facts.outcome {
            "matched" => {
                self.matched += 1;
                if facts.historical_only {
                    self.matched_historical_only += 1;
                } else {
                    self.matched_current += 1;
                    if eligible {
                        self.eligible_current += 1;
                    }
                }
            }
            "ambiguous" => self.ambiguous += 1,
            "invalid" => self.invalid += 1,
            "incomplete" => self.incomplete += 1,
            "unmatched" => self.unmatched += 1,
            _ => unreachable!("unknown matcher outcome"),
        }
    }
}

impl Stats {
    pub fn estimated_bytes(&self) -> usize {
        1024 + self.targets.len() * 256
            + self.pairs.len() * 384
            + self.collision_count * 160
            + self
                .pairs
                .values()
                .map(|r| r.versions.len() * 160)
                .sum::<usize>()
    }
    /// Check every index before a restored file can address the new plan.
    /// The file checksum detects torn writes but cannot authorize its content.
    pub fn validate(&self, plan: &Prepared<'_>, targets: usize) -> Result<(), String> {
        const INVALID: &str = "Inconsistent checkpoint aggregates";
        let t = &self.traffic;
        let mut sum = Traffic::default();
        for (&idx, part) in &self.targets {
            if idx >= targets
                || part.records != part.evaluated
                || part.malformed != 0
                || part.unrouted != 0
            {
                return Err(INVALID.into());
            }
            sum.merge(part)?;
        }
        sum.malformed = t.malformed;
        sum.unrouted = t.unrouted;
        sum.records = add(sum.records, add(t.malformed, t.unrouted)?)?;
        if &sum != t
            || t.matched != add(t.matched_current, t.matched_historical_only)?
            || t.eligible_current > t.matched_current
            || t.evaluated
                != [t.matched, t.invalid, t.incomplete, t.ambiguous, t.unmatched]
                    .into_iter()
                    .try_fold(0, add)?
        {
            return Err(INVALID.into());
        }
        if self.reasons.iter().any(|(reason, &count)| {
            count > t.records
                || !matches!(
                    reason.as_str(),
                    "tombstone"
                        | "oversize"
                        | "invalidJson"
                        | "missingTarget"
                        | "nullTarget"
                        | "unmappedTarget"
                        | "invalidTargetType"
                )
        }) || self.reasons.values().copied().try_fold(0, add)? != add(t.malformed, t.unrouted)?
        {
            return Err(INVALID.into());
        }
        for (&id, stats) in &self.pairs {
            let pair = plan.pairs.get(id).ok_or(INVALID)?;
            let h = &stats.hits;
            let evidence = [
                h.current_hits,
                h.historical_only_hits,
                h.ambiguous_hits,
                h.invalid_hits,
                h.incomplete_hits,
            ];
            if h.recognized_hits > t.evaluated
                || h.unconstrained_hits > h.recognized_hits
                || h.recognized_hits != evidence.into_iter().try_fold(0, add)?
                || stats.last_seen.is_none()
                || stats.last_covered > stats.last_seen
                || stats.last_covered.is_some() != (pair.status == "active" && h.current_hits > 0)
            {
                return Err(INVALID.into());
            }
            for (&n, v) in &stats.versions {
                if n >= pair.versions.len()
                    || v.recognized > h.recognized_hits
                    || v.recognized != add(v.valid, add(v.invalid, v.incomplete)?)?
                {
                    return Err(INVALID.into());
                }
            }
        }
        if self.collision_count > MAX_PAIRS
            || self.collision_count != self.collisions.values().map(BTreeMap::len).sum::<usize>()
        {
            return Err(INVALID.into());
        }
        for (&a, pairs) in &self.collisions {
            let left = plan.pairs.get(a).ok_or(INVALID)?;
            if pairs.is_empty()
                || pairs.iter().any(|(&b, &hits)| {
                    b <= a
                        || hits == 0
                        || hits > t.ambiguous
                        || plan
                            .pairs
                            .get(b)
                            .is_none_or(|right| left.target != right.target)
                })
            {
                return Err(INVALID.into());
            }
        }
        Diagnostics::default().merge(&self.diagnostics)
    }
    pub fn record(
        &mut self,
        plan: &Prepared<'_>,
        routing: &Routing,
        facts: &mut Facts,
        record: Record<'_>,
        now: Timestamp,
    ) -> Result<(), String> {
        if self.traffic.records >= MAX_COUNT {
            return Err("Coverage record limit exceeded".into());
        }
        let parsed = match record {
            Record::Projected(data) => Ok(input::parse(data).map_err(
                |_| "ClickHouse returned an invalid logical row. Check column types and projection",
            )?),
            Record::Tombstone => Err("tombstone"),
            Record::Oversize => Err("oversize"),
            Record::Bytes(data) if data.len() > input::MAX_BYTES => Err("oversize"),
            Record::Bytes(data) => input::parse(data).map_err(|_| "invalidJson"),
        };
        let hit = match parsed {
            Ok(hit) => hit,
            Err(reason) => {
                self.traffic.records += 1;
                self.traffic.malformed += 1;
                *self.reasons.entry(reason.into()).or_default() += 1;
                return Ok(());
            }
        };
        let target = match routing.route(&hit) {
            Ok(t) => t,
            Err(reason) => {
                self.traffic.records += 1;
                self.traffic.unrouted += 1;
                *self.reasons.entry(reason.into()).or_default() += 1;
                return Ok(());
            }
        };
        plan.classify(&routing.targets[target], &hit, facts);
        self.observe(plan, target, facts, now)
    }

    fn observe(
        &mut self,
        plan: &Prepared<'_>,
        target: usize,
        facts: &Facts,
        now: Timestamp,
    ) -> Result<(), String> {
        let active = facts
            .versions
            .first()
            .is_some_and(|f| plan.pairs[f.pair].status == "active");
        self.traffic.observe(facts, active);
        self.targets
            .entry(target)
            .or_default()
            .observe(facts, active);

        let mut keys = [0; MAX_KEYS];
        let mut size = 0usize;
        let mut unconstrained = false;
        for group in facts.versions.chunk_by(|a, b| a.pair == b.pair) {
            let pair = group[0].pair;
            if size < MAX_KEYS {
                keys[size] = pair;
            }
            size += 1;
            let evidence = self.pairs.entry(pair).or_default();
            evidence.last_seen = Some(now);
            evidence.hits.recognized_hits += 1;
            if group.iter().any(|f| f.unconstrained) {
                evidence.hits.unconstrained_hits += 1;
                unconstrained = true;
            }
            match facts.outcome {
                "matched" if facts.historical_only => evidence.hits.historical_only_hits += 1,
                "matched" => {
                    evidence.hits.current_hits += 1;
                    if active {
                        evidence.last_covered = Some(now);
                    }
                }
                "invalid" => evidence.hits.invalid_hits += 1,
                "incomplete" => evidence.hits.incomplete_hits += 1,
                "ambiguous" => evidence.hits.ambiguous_hits += 1,
                _ => unreachable!("an unmatched hit has no evidence"),
            }
            for f in group {
                let v = evidence.versions.entry(f.version).or_default();
                v.recognized += 1;
                match f.verdict {
                    Verdict::Valid => v.valid += 1,
                    Verdict::Invalid => v.invalid += 1,
                    Verdict::Incomplete => v.incomplete += 1,
                }
            }
        }
        if unconstrained {
            self.diagnostics.unconstrained_hits += 1;
        }
        if size > MAX_KEYS {
            self.diagnostics.large_collision_hits += 1;
            let n = size as u64;
            let omitted = n.checked_mul(n - 1).ok_or("Too many collision pairs")? / 2;
            self.omit(omitted)?;
        } else if size > 1 {
            keys[..size].sort_unstable();
            for a in 0..size {
                for b in a + 1..size {
                    self.collision(keys[a], keys[b], 1)?;
                }
            }
        }
        Ok(())
    }

    fn omit(&mut self, n: u64) -> Result<(), String> {
        self.diagnostics.omitted_pair_observations =
            add(self.diagnostics.omitted_pair_observations, n)?;
        Ok(())
    }
    fn collision(&mut self, a: usize, b: usize, n: u64) -> Result<(), String> {
        if let Some(hits) = self.collisions.get_mut(&a).and_then(|row| row.get_mut(&b)) {
            *hits = add(*hits, n)?;
            return Ok(());
        }
        // Keep the first pairs in canonical order, independent of worker
        // completion order. If a batch dropped a pair, the combined stream
        // also has at least MAX_PAIRS distinct smaller pairs.
        if self.collision_count == MAX_PAIRS {
            let (&i, last) = self.collisions.last_key_value().unwrap();
            let (&j, &hits) = last.last_key_value().unwrap();
            if (a, b) > (i, j) {
                return self.omit(n);
            }
            self.omit(hits)?;
            let row = self.collisions.get_mut(&i).unwrap();
            row.remove(&j);
            if row.is_empty() {
                self.collisions.remove(&i);
            }
            self.collision_count -= 1;
        }
        self.collisions.entry(a).or_default().insert(b, n);
        self.collision_count += 1;
        Ok(())
    }

    pub fn merge(&mut self, other: &Self) -> Result<(), String> {
        self.traffic.merge(&other.traffic)?;
        self.diagnostics.merge(&other.diagnostics)?;
        for (&idx, t) in &other.targets {
            self.targets.entry(idx).or_default().merge(t)?;
        }
        for (code, &count) in &other.reasons {
            let n = self.reasons.entry(code.clone()).or_default();
            *n = add(*n, count)?;
        }
        for (&id, counts) in &other.pairs {
            let row = self.pairs.entry(id).or_default();
            row.hits.merge(&counts.hits)?;
            row.last_seen = row.last_seen.max(counts.last_seen);
            row.last_covered = row.last_covered.max(counts.last_covered);
            for (&n, v) in &counts.versions {
                row.versions.entry(n).or_default().merge(v)?;
            }
        }
        for (&a, pairs) in &other.collisions {
            for (&b, &hits) in pairs {
                self.collision(a, b, hits)?;
            }
        }
        Ok(())
    }
}

#[test]
fn collision_caps_remain_exact_for_retained_pairs_under_reordering() {
    let (mut reference, mut first, mut second) =
        (Stats::default(), Stats::default(), Stats::default());
    for i in 1..=2100 {
        reference.collision(0, i, 1).unwrap();
        if i % 2 == 0 {
            first.collision(0, i, 1).unwrap();
        } else {
            second.collision(0, i, 1).unwrap();
        }
    }
    for i in (1..=2100).rev() {
        second.collision(0, i, 2).unwrap();
        reference.collision(0, i, 2).unwrap();
    }
    second.merge(&first).unwrap();
    assert_eq!(second.collisions, reference.collisions);
    assert_eq!(second.collision_count, MAX_PAIRS);
    assert_eq!(second.collisions[&0][&1], 3);
    assert_eq!(second.collisions[&0][&MAX_PAIRS], 3);
    assert_eq!(second.diagnostics.omitted_pair_observations, 3300);
    assert_eq!(second.diagnostics, reference.diagnostics);
    assert_eq!(add(MAX_COUNT - 1, 1).unwrap(), MAX_COUNT);
    assert!(add(MAX_COUNT, 1).is_err());
    assert!(add(u64::MAX, 1).is_err());
}
