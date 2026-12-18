//! Bounded classification with one ordered reducer for files and pipes.
//! Each batch owns its bytes. Workers return only payload-free counters.
use super::{
    Session, State, Timestamp,
    aggregate::{Record, Stats},
    config::Routing,
    window::TICK,
};
use crate::matching::{
    input::MAX_BYTES,
    prepared::{Facts, Prepared},
};
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    thread::{Builder, Scope},
};

const ROWS: usize = 128;
const MAX_BATCH: usize = MAX_BYTES;
const MAX_QUEUED: usize = 16 * 1024 * 1024;
const LOST: &str = "Coverage worker stopped before acknowledging its batch";

#[derive(Default)]
struct Batch {
    at: Timestamp,
    bytes: Vec<u8>,
    // Each end is relative to the contiguous buffer. None marks a drained
    // oversized line, which still counts towards the requested sample.
    ends: Vec<(Option<usize>, Timestamp)>,
    blanks: u64,
}

impl Batch {
    fn empty(&self) -> bool {
        self.ends.is_empty() && self.blanks == 0
    }

    fn evaluate(
        &self,
        plan: &Prepared<'_>,
        routing: &Routing,
        facts: &mut Facts,
    ) -> Result<Stats, String> {
        let mut delta = Stats::default();
        delta.diagnostics.blank_lines = self.blanks;
        let mut start = 0;
        for &(end, admitted) in &self.ends {
            let record = if let Some(end) = end {
                let row = &self.bytes[start..end];
                start = end;
                Record::Bytes(row)
            } else {
                Record::Oversize
            };
            delta.record(plan, routing, facts, record, admitted)?;
        }
        Ok(delta)
    }
}

type Reply = (usize, Timestamp, Result<Stats, String>);
struct Worker {
    input: SyncSender<Batch>,
    output: Receiver<Reply>,
}

#[derive(Default)]
pub(super) struct Workers {
    workers: Vec<Worker>,
    first: usize,
    pending: usize,
    bytes: usize,
    high_water: usize,
    batch: Batch,
    inline: Facts,
}

impl Workers {
    pub fn spawn<'a, 'b>(
        scope: &'a Scope<'a, 'b>,
        plan: &'a Prepared<'_>,
        routing: &'a Routing,
        count: usize,
    ) -> Result<Self, String> {
        let mut pool = Self::default();
        if count == 1 {
            return Ok(pool);
        }
        for i in 0..count {
            let (send, recv) = mpsc::sync_channel::<Batch>(2);
            let (tx, output) = mpsc::sync_channel(2);
            Builder::new()
                .name(format!("opentp-coverage-{i}"))
                .spawn_scoped(scope, move || {
                    let mut facts = Facts::default();
                    for batch in recv {
                        let result = batch.evaluate(plan, routing, &mut facts);
                        if tx.send((batch.bytes.len(), batch.at, result)).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|_| "Cannot start coverage worker. Try --workers 1")?;
            pool.workers.push(Worker {
                input: send,
                output,
            });
        }
        Ok(pool)
    }
    fn receive(&mut self, state: &mut State) -> Result<(), String> {
        let worker = &self.workers[self.first];
        let (bytes, at, result) = worker.output.recv().map_err(|_| LOST)?;
        self.first = (self.first + 1) % self.workers.len();
        self.pending -= 1;
        self.bytes -= bytes;
        state.apply(&result?, at)
    }
    fn send(&mut self, session: &mut Session<'_>) -> Result<(), String> {
        if self.batch.empty() {
            return Ok(());
        }
        if self.workers.is_empty() {
            let delta =
                self.batch
                    .evaluate(&session.plan, &session.request.routing, &mut self.inline)?;
            session.state.apply(&delta, self.batch.at)?;
            self.batch.ends.clear();
            self.batch.bytes.clear();
            self.batch.blanks = 0;
            return Ok(());
        }
        // Round-robin submission and FIFO replies bound the reorder buffer.
        if self.pending == self.workers.len() * 2 {
            self.receive(&mut session.state)?;
        }
        let worker = (self.first + self.pending) % self.workers.len();
        self.bytes += self.batch.bytes.len();
        self.workers[worker]
            .input
            .send(std::mem::take(&mut self.batch))
            .map_err(|_| LOST)?;
        self.pending += 1;
        Ok(())
    }

    pub fn push(
        &mut self,
        session: &mut Session<'_>,
        record: Option<Record<'_>>,
        at: Timestamp,
    ) -> Result<(), String> {
        let size = match record {
            Some(Record::Bytes(row)) => row.len(),
            _ => 0,
        };
        // Flush a partially filled batch at a clock boundary. A quiet
        // stream never moves a previous record into a newer window.
        if self.batch.ends.len() == ROWS
            || self.batch.bytes.len() + size > MAX_BATCH
            || self.batch.at.div_euclid(TICK) != at.div_euclid(TICK)
        {
            self.send(session)?;
        }
        while self.bytes + self.batch.bytes.len() + size > MAX_QUEUED {
            self.receive(&mut session.state)?;
        }
        if record.is_some() || self.batch.empty() {
            self.batch.at = at;
        }
        match record {
            Some(Record::Bytes(row)) => {
                self.batch.bytes.extend_from_slice(row);
                self.batch.ends.push((Some(self.batch.bytes.len()), at));
            }
            Some(Record::Oversize) => self.batch.ends.push((None, at)),
            None => self.batch.blanks += 1,
        }
        self.high_water = self.high_water.max(self.bytes + self.batch.bytes.len());
        Ok(())
    }

    pub fn flush(&mut self, session: &mut Session<'_>) -> Result<(), String> {
        self.send(session)?;
        while self.pending > 0 {
            self.receive(&mut session.state)?;
        }
        session.source_info["peakQueueBytes"] = self.high_water.into();
        Ok(())
    }
}

#[test]
fn out_of_order_replies_cannot_advance_past_a_slow_or_failed_batch() {
    let mut txs = vec![];
    let mut pool = Workers {
        pending: 4,
        bytes: 10,
        high_water: 10,
        ..Default::default()
    };
    for _ in 0..2 {
        let (input, _unused) = mpsc::sync_channel(2);
        let (sender, output) = mpsc::sync_channel(2);
        txs.push(sender);
        pool.workers.push(Worker { input, output });
    }
    let reply = |n| {
        let mut stats = Stats::default();
        stats.traffic.records = n;
        (n as usize, n as Timestamp, Ok(stats))
    };
    txs[1].send(reply(2)).unwrap();
    txs[1].send(reply(4)).unwrap();
    txs[0].send(reply(1)).unwrap();
    txs[0].send((3, 3, Err("fault".into()))).unwrap();
    let mut state = State::default();
    pool.receive(&mut state).unwrap();
    assert_eq!((state.totals.traffic.records, pool.bytes), (1, 9));
    pool.receive(&mut state).unwrap();
    assert_eq!((state.totals.traffic.records, pool.bytes), (3, 7));
    assert_eq!(pool.receive(&mut state).unwrap_err(), "fault");
    assert_eq!(pool.pending, 1);
    assert_eq!(state.last_record, Some(2));
    assert_eq!(state.totals.traffic.records, 3);
}
