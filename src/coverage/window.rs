//! Rolling coverage is derived from completed ten-second buckets. Expiring
//! a bucket removes both its counts and its evidence of a last observation.
mod archive;

use super::{Timestamp, aggregate::Stats};
use serde::{Deserialize, Serialize};
use std::{cell::OnceCell, collections::VecDeque};

const TICK: i64 = 10_000;
const LIMIT: usize = 128 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bucket {
    at: Timestamp,
    data: Stats,
    #[serde(skip)]
    encoded: OnceCell<archive::Encoded>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    width_ms: i64,
    pub end: Timestamp,
    pub observing_since: Timestamp,
    pub gap: bool,
    #[serde(rename = "bucketsZlib", with = "archive")]
    buckets: VecDeque<Bucket>,
    #[serde(skip)]
    closed_bytes: Option<usize>,
}
impl Window {
    pub fn new(seconds: i64, now: Timestamp) -> Self {
        Self {
            width_ms: seconds * 1000,
            end: now.div_euclid(TICK) * TICK,
            observing_since: now,
            gap: false,
            buckets: VecDeque::new(),
            closed_bytes: Some(0),
        }
    }
    pub fn validate(
        &self,
        seconds: i64,
        plan: &crate::matching::prepared::Prepared<'_>,
        targets: usize,
    ) -> Result<(), String> {
        let invalid = "Inconsistent coverage checkpoint window";
        if self.observing_since < 0
            || self.width_ms != seconds * 1000
            || self.end < 0
            || self.end % TICK != 0
            || self.buckets.len() > (self.width_ms / TICK + 1) as usize
        {
            return Err(invalid.into());
        }
        let mut last = self.start() - TICK;
        let mut bytes = 0;
        for bucket in &self.buckets {
            if bucket.at <= last
                || bucket.at > self.end
                || bucket.at % TICK != 0
                || bucket.at < self.start()
            {
                return Err(invalid.into());
            }
            bucket.data.validate(plan, targets)?;
            bytes += bucket.estimated_bytes();
            if bytes > LIMIT {
                return Err(invalid.into());
            }
            last = bucket.at;
        }
        Ok(())
    }
    pub fn start(&self) -> Timestamp {
        self.end - self.width_ms
    }
    pub fn tick(&mut self, now: Timestamp) -> Result<(), String> {
        let at = now.div_euclid(TICK) * TICK;
        if at < self.end {
            return Err("Clock moved backwards during coverage window".into());
        }
        let recalculate = at != self.end || self.closed_bytes.is_none();
        self.end = at;
        while self.buckets.front().is_some_and(|b| b.at < self.start()) {
            self.buckets.pop_front();
        }
        if recalculate {
            let bytes = self
                .buckets
                .iter()
                .filter(|b| b.at < self.end)
                .map(Bucket::estimated_bytes)
                .sum();
            self.closed_bytes = Some(bytes);
        }
        if self.start() >= self.observing_since {
            self.gap = false;
        }
        Ok(())
    }
    pub fn apply(&mut self, delta: &Stats, now: Timestamp) -> Result<(), String> {
        self.tick(now)?;
        if self.buckets.back().is_none_or(|b| b.at != self.end) {
            self.buckets.push_back(Bucket {
                at: self.end,
                data: Stats::default(),
                encoded: OnceCell::new(),
            });
        }
        let bucket = self.buckets.back_mut().unwrap();
        bucket.encoded.take();
        bucket.data.merge(delta)?;
        if self.closed_bytes.unwrap() + bucket.data.estimated_bytes() > LIMIT {
            return Err(
                "Coverage window exceeds its 128 MiB state budget. Try a shorter window".into(),
            );
        }
        Ok(())
    }
    pub fn closed(&self) -> Result<Stats, String> {
        let mut stats = Stats::default();
        for b in self.buckets.iter().filter(|b| b.at < self.end) {
            stats.merge(&b.data)?;
        }
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coverage::aggregate::Versions;

    fn hit(id: usize, at: Timestamp) -> Stats {
        let mut s = Stats::default();
        s.traffic.records = 1;
        s.traffic.evaluated = 1;
        s.traffic.matched = 1;
        s.traffic.matched_current = 1;
        s.traffic.eligible_current = 1;
        s.targets.insert(id, s.traffic.clone());
        let pair = s.pairs.entry(id).or_default();
        pair.last_seen = Some(at);
        pair.last_covered = Some(at);
        pair.hits.current_hits = 1;
        pair.hits.recognized_hits = 1;
        pair.versions.insert(
            0,
            Versions {
                recognized: 1,
                valid: 1,
                ..Default::default()
            },
        );
        s
    }
    #[test]
    fn idle_ticks_expire_evidence_at_half_open_processing_boundaries() {
        let mut w = Window::new(60, 12_000);
        w.apply(&hit(0, 19_999), 19_999).unwrap();
        assert_eq!(w.closed().unwrap().traffic.records, 0);
        w.apply(&hit(1, 20_000), 20_000).unwrap();
        assert_eq!(w.closed().unwrap().traffic.records, 1);
        w.tick(70_000).unwrap();
        assert_eq!(w.closed().unwrap().traffic.records, 2);
        w.tick(80_000).unwrap();
        let data = w.closed().unwrap();
        assert_eq!(data.pairs.len(), 1);
        assert_eq!(data.pairs[&1].last_seen, Some(20_000));
        assert_eq!(data.pairs[&1].versions[&0].valid, 1);
        w.tick(90_000).unwrap();
        assert!(w.closed().unwrap().pairs.is_empty());
        assert!(w.tick(72_000).is_err());
        w.apply(&hit(0, 90_123), 90_123).unwrap();
        w.tick(100_000).unwrap();
        assert_eq!(w.closed().unwrap().pairs[&0].last_covered, Some(90_123));
        let mut restored: Window =
            serde_json::from_slice(&serde_json::to_vec(&w).unwrap()).unwrap();
        restored.gap = true;
        restored.observing_since = 112_000;
        restored.tick(112_000).unwrap();
        assert!(restored.gap);
        assert_eq!(restored.closed().unwrap().traffic.records, 1);
        restored.tick(500_000).unwrap();
        assert!(!restored.gap);
        assert_eq!(restored.closed().unwrap().traffic.records, 0);
    }
    #[test]
    fn archived_buckets_are_stable_compact_and_invalidated_on_new_hits() {
        let mut window = Window::new(60, 10_000);
        let mut batch = Stats::default();
        for n in 0..1000 {
            batch.merge(&hit(n, 12_000)).unwrap();
        }
        window.apply(&batch, 12_000).unwrap();
        let raw_len = serde_json::to_vec(&batch).unwrap().len();
        let saved = serde_json::to_vec(&window).unwrap();
        assert!(saved.len() < raw_len / 5);
        assert!(window.buckets[0].encoded.get().is_some());
        assert_eq!(saved, serde_json::to_vec(&window).unwrap());
        let mut copy: Window = serde_json::from_slice(&saved).unwrap();
        assert_eq!(saved, serde_json::to_vec(&copy).unwrap());
        copy.apply(&hit(0, 15_000), 15_000).unwrap();
        assert!(copy.buckets[0].encoded.get().is_none());
        let mut changed: Window =
            serde_json::from_slice(&serde_json::to_vec(&copy).unwrap()).unwrap();
        changed.tick(20_000).unwrap();
        assert_eq!(changed.closed().unwrap().traffic.records, 1001);
        assert_eq!(changed.closed().unwrap().pairs[&0].hits.current_hits, 2);
        let mut invalid = serde_json::to_value(&window).unwrap();
        invalid["bucketsZlib"][0] = serde_json::json!("AAEC");
        assert!(serde_json::from_value::<Window>(invalid.clone()).is_err());
        invalid["bucketsZlib"] = serde_json::json!(vec![""; 362]);
        assert!(serde_json::from_value::<Window>(invalid).is_err());
    }

    #[test]
    fn every_tick_matches_replay_even_with_sparse_buckets_and_capacity_errors() {
        let mut w = Window::new(60, 0);
        let mut rows = vec![];
        for i in 0..200 {
            let at = i * 7319;
            if i % 7 < 3 {
                let row = hit((i % 3) as usize, at);
                w.apply(&row, at).unwrap();
                rows.push((at, row));
            }
            w.tick(at).unwrap();
            let mut expected = Stats::default();
            for (at, row) in &rows {
                if (w.start()..w.end).contains(at) {
                    expected.merge(row).unwrap();
                }
            }
            assert_eq!(
                serde_json::to_value(w.closed().unwrap()).unwrap(),
                serde_json::to_value(expected).unwrap()
            );
            assert!(w.buckets.len() <= 7);
        }
        w.closed_bytes = Some(LIMIT);
        assert!(w.apply(&hit(0, w.end), w.end).is_err());
    }
}
