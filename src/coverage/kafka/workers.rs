//! One poll in flight. Independent classifiers can share a hot partition.
//! Read replies in submission order and apply only the fully acknowledged
//! poll, so no later batch can move a cursor past its predecessor.
use super::{
    super::{
        Timestamp,
        aggregate::{Record, Stats},
        config::Routing,
    },
    position::Cut,
};
use crate::matching::{
    input::MAX_BYTES,
    prepared::{Facts, Prepared},
};
use krafka::ConsumerRecord;
use std::{
    collections::BTreeMap,
    sync::mpsc::{self, Receiver, SyncSender},
    thread::Scope,
};

const ROWS: usize = 128;
const MAX_BATCH: usize = 1024 * 1024;
const MAX_QUEUED: usize = 16 * 1024 * 1024;
const LOST: &str = "Coverage worker stopped before acknowledging its batch";

enum Payload {
    Value(Vec<u8>),
    Tombstone,
    Oversize,
}
#[derive(Default)]
struct Batch {
    at: Timestamp,
    rows: Vec<Payload>,
    bytes: usize,
}
type Reply = (usize, Result<Stats, String>);

struct Worker {
    input: SyncSender<Batch>,
    output: Receiver<Reply>,
}

pub struct Workers {
    workers: Vec<Worker>,
    first: usize,
    pending: usize,
    bytes: usize,
    high_water: usize,
}

impl Workers {
    pub fn spawn<'a, 'b>(
        scope: &'a Scope<'a, 'b>,
        plan: &'a Prepared<'_>,
        routing: &'a Routing,
        count: usize,
    ) -> Self {
        assert!(count > 0);
        let mut workers = Vec::with_capacity(count);
        for _ in 0..count {
            let (send, recv) = mpsc::sync_channel::<Batch>(2);
            let (tx, output) = mpsc::sync_channel(2);
            workers.push(Worker {
                input: send,
                output,
            });
            scope.spawn(move || {
                let mut facts = Facts::default();
                for batch in recv {
                    let mut delta = Stats::default();
                    let verdict = batch.rows.iter().try_for_each(|row| {
                        let record = match row {
                            Payload::Value(v) => Record::Bytes(v),
                            Payload::Tombstone => Record::Tombstone,
                            Payload::Oversize => Record::Oversize,
                        };
                        delta.record(plan, routing, &mut facts, record, batch.at)
                    });
                    if tx.send((batch.bytes, verdict.map(|_| delta))).is_err() {
                        break;
                    }
                }
            });
        }
        Self {
            workers,
            first: 0,
            pending: 0,
            bytes: 0,
            high_water: 0,
        }
    }
    fn receive(&mut self, total: &mut Stats) -> Result<(), String> {
        let worker = &self.workers[self.first];
        let (bytes, result) = worker.output.recv().map_err(|_| LOST)?;
        self.first = (self.first + 1) % self.workers.len();
        self.pending -= 1;
        self.bytes -= bytes;
        total.merge(&result?)
    }
    fn send(&mut self, batch: Batch, total: &mut Stats) -> Result<(), String> {
        // Round-robin submission and a FIFO reply queue per worker form a
        // bounded reorder buffer, with at most two replies per worker.
        if self.pending == self.workers.len() * 2 {
            self.receive(total)?;
        }
        let worker = (self.first + self.pending) % self.workers.len();
        self.bytes += batch.bytes;
        self.workers[worker].input.send(batch).map_err(|_| LOST)?;
        self.pending += 1;
        Ok(())
    }
    pub fn peak_bytes(&self) -> usize {
        self.high_water
    }

    pub fn process(
        &mut self,
        records: Vec<ConsumerRecord>,
        cut: &Cut,
        remaining: u64,
        at: Timestamp,
    ) -> Result<Poll, String> {
        let mut next = BTreeMap::new();
        let rows = records.len().div_ceil(self.workers.len()).clamp(16, ROWS);
        let mut batch = Batch::default();
        let mut delta = Stats::default();
        let mut admitted = 0;
        for record in records {
            if admitted >= remaining {
                break;
            }
            let id = record.partition;
            let position = cut
                .partitions
                .get(&id)
                .ok_or("Unexpected Kafka partition")?;
            let cursor = next.entry(id).or_insert(position.next);
            if position.end == Some(*cursor) {
                continue;
            }
            if record.offset < *cursor {
                return Err("Kafka rewound a partition during the scan".into());
            }
            if let Some(end) = position.end
                && record.offset >= end
            {
                *cursor = end;
                continue;
            }
            *cursor = record
                .offset
                .checked_add(1)
                .ok_or("Kafka offset overflow")?;
            if !cut.selected_time(record.timestamp)? {
                delta.diagnostics.filtered_by_time += 1;
                continue;
            }
            admitted += 1;
            let size = record.value.as_ref().map_or(0, |v| v.len()).min(MAX_BYTES);
            // Account for staged values before allocating them. No input
            // queue grows with the number or distribution of partitions.
            if batch.rows.len() == rows || batch.bytes + size > MAX_BATCH {
                self.send(std::mem::take(&mut batch), &mut delta)?;
            }
            while self.bytes + batch.bytes + size > MAX_QUEUED {
                self.receive(&mut delta)?;
            }
            // Copy only the value. Drop the fetch buffer, headers and key.
            let row = match record.value {
                None => Payload::Tombstone,
                Some(v) if v.len() > MAX_BYTES => Payload::Oversize,
                Some(v) => Payload::Value(v.to_vec()),
            };
            batch.at = at;
            batch.rows.push(row);
            batch.bytes += size;
            self.high_water = self.high_water.max(batch.bytes + self.bytes);
        }
        if !batch.rows.is_empty() {
            self.send(batch, &mut delta)?;
        }
        while self.pending > 0 {
            self.receive(&mut delta)?;
        }
        if admitted != delta.traffic.records {
            return Err("Incomplete Kafka batch".into());
        }
        Ok(Poll {
            delta,
            next,
            limited: admitted == remaining,
        })
    }
}
pub struct Poll {
    pub delta: Stats,
    pub next: BTreeMap<i32, i64>,
    pub limited: bool,
}

#[test]
fn out_of_order_replies_cannot_advance_past_a_slow_or_failed_batch() {
    // Reply B is available first. A must still be applied first. A later
    // worker failure invalidates the entire local poll delta.
    let mut txs = vec![];
    let mut workers = vec![];
    for _ in 0..2 {
        let (input, _unused) = mpsc::sync_channel(2);
        let (sender, output) = mpsc::sync_channel(2);
        txs.push(sender);
        workers.push(Worker { input, output });
    }
    let mut reader = Workers {
        workers,
        first: 0,
        pending: 4,
        bytes: 10,
        high_water: 10,
    };
    let reply = |n| {
        let mut stats = Stats::default();
        stats.traffic.records = n;
        (n as usize, Ok(stats))
    };
    txs[1].send(reply(2)).unwrap();
    txs[1].send(reply(4)).unwrap();
    txs[0].send(reply(1)).unwrap();
    txs[0].send((3, Err("fault".into()))).unwrap();
    let mut local = Stats::default();
    reader.receive(&mut local).unwrap();
    assert_eq!((local.traffic.records, reader.bytes), (1, 9));
    reader.receive(&mut local).unwrap();
    assert_eq!((local.traffic.records, reader.bytes), (3, 7));
    assert_eq!(reader.receive(&mut local).unwrap_err(), "fault");
    assert_eq!(reader.pending, 1);
    assert_eq!(local.traffic.records, 3);
}
