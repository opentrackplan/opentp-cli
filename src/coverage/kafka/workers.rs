//! One poll in flight. A partition always maps to the same worker. The
//! coordinator advances its cut only after every admitted batch returns.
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

pub struct Workers {
    queues: Vec<SyncSender<Batch>>,
    replies: Receiver<Reply>,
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
        let (reply, replies) = mpsc::sync_channel(count * 2);
        let mut queues = vec![];
        for _ in 0..count {
            let (send, recv) = mpsc::sync_channel::<Batch>(2);
            queues.push(send);
            let tx = reply.clone();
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
            queues,
            replies,
            pending: 0,
            bytes: 0,
            high_water: 0,
        }
    }
    fn receive(&mut self, total: &mut Stats) -> Result<(), String> {
        let (bytes, result) = self.replies.recv().map_err(|_| LOST)?;
        self.pending -= 1;
        self.bytes -= bytes;
        total.merge(&result?)
    }
    fn send(&mut self, worker: usize, batch: Batch, total: &mut Stats) -> Result<(), String> {
        while self.pending >= self.queues.len() * 2 || self.bytes + batch.bytes > MAX_QUEUED {
            self.receive(total)?;
        }
        self.bytes += batch.bytes;
        self.high_water = self.high_water.max(self.bytes);
        self.queues[worker].send(batch).map_err(|_| LOST)?;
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
        let mut batches: Vec<Batch> = (0..self.queues.len()).map(|_| Batch::default()).collect();
        let mut staged = 0;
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
            // Count both staging and outstanding work, even for thousands
            // of partitions. A poll has a separate client-side fetch budget.
            if staged + self.bytes + size > MAX_QUEUED {
                for (worker, batch) in batches.iter_mut().enumerate() {
                    if !batch.rows.is_empty() {
                        self.send(worker, std::mem::take(batch), &mut delta)?;
                    }
                }
                staged = 0;
                while self.bytes + size > MAX_QUEUED {
                    self.receive(&mut delta)?;
                }
            }
            let worker = id as usize % self.queues.len();
            let batch = &mut batches[worker];
            if batch.rows.len() >= ROWS || batch.bytes + size > MAX_BATCH {
                staged -= batch.bytes;
                self.send(worker, std::mem::take(batch), &mut delta)?;
            }
            // Copy only the value. Drop the fetch buffer, headers and key.
            let row = match record.value {
                None => Payload::Tombstone,
                Some(v) if v.len() > MAX_BYTES => Payload::Oversize,
                Some(v) => Payload::Value(v.to_vec()),
            };
            staged += size;
            self.high_water = self.high_water.max(staged + self.bytes);
            batch.at = at;
            batch.rows.push(row);
            batch.bytes += size;
        }
        for (worker, batch) in batches.into_iter().enumerate() {
            if !batch.rows.is_empty() {
                self.send(worker, batch, &mut delta)?;
            }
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
