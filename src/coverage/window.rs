//! Rolling coverage is derived from completed ten-second buckets. Expiring
//! a bucket removes both its counts and its evidence of a last observation.
use super::{Timestamp, aggregate::Stats};
use std::collections::VecDeque;

pub(super) const TICK: i64 = 10_000;
const LIMIT: usize = 128 * 1024 * 1024;

struct Bucket {
    at: Timestamp,
    data: Stats,
}
pub struct Window {
    width_ms: i64,
    pub end: Timestamp,
    pub observing_since: Timestamp,
    buckets: VecDeque<Bucket>,
    closed_bytes: usize,
}
impl Window {
    pub fn new(seconds: i64, now: Timestamp) -> Self {
        Self {
            width_ms: seconds * 1000,
            end: now.div_euclid(TICK) * TICK,
            observing_since: now,
            buckets: VecDeque::new(),
            closed_bytes: 0,
        }
    }
    pub fn start(&self) -> Timestamp {
        self.end - self.width_ms
    }
    pub fn tick(&mut self, now: Timestamp) -> Result<(), String> {
        let at = now.div_euclid(TICK) * TICK;
        if at < self.end {
            return Err("Clock moved backwards during coverage window".into());
        }
        let recalculate = at != self.end;
        self.end = at;
        while self.buckets.front().is_some_and(|b| b.at < self.start()) {
            self.buckets.pop_front();
        }
        if recalculate {
            let bytes = self
                .buckets
                .iter()
                .filter(|b| b.at < self.end)
                .map(|b| b.data.estimated_bytes())
                .sum();
            self.closed_bytes = bytes;
        }
        Ok(())
    }
    pub fn apply(&mut self, delta: &Stats, now: Timestamp) -> Result<(), String> {
        self.tick(now)?;
        if self.buckets.back().is_none_or(|b| b.at != self.end) {
            self.buckets.push_back(Bucket {
                at: self.end,
                data: Stats::default(),
            });
        }
        let bucket = self.buckets.back_mut().unwrap();
        bucket.data.merge(delta)?;
        if self.closed_bytes + bucket.data.estimated_bytes() > LIMIT {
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
        w.tick(500_000).unwrap();
        assert_eq!(w.closed().unwrap().traffic.records, 0);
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
        w.closed_bytes = LIMIT;
        assert!(w.apply(&hit(0, w.end), w.end).is_err());
    }
}
