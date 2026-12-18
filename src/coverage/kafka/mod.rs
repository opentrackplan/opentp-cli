//! Manual, group-free assignment. Only reducer-applied positions can leave
//! this module. The client never commits a position to the broker.
mod checkpoint;
mod position;
#[cfg(test)]
mod tests;
mod workers;

use super::{
    End, Session,
    config::Source,
    connection::{Broker, loopback},
    now,
};
use checkpoint::{Checkpoint, Saved, digest};
use krafka::{
    Kafka, TopicInfo,
    admin::{AclOperation, DescribeTopicsOptions},
    consumer::{AutoOffsetReset, Consumer, IsolationLevel, TopicPartition},
    error::ErrorCode,
};
use position::{Cut, Offsets, Range};
use serde_json::json;
use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};
use workers::Workers;

// Highly compressible analytics data can expand past 16 MiB in a
// single broker batch. This bound is independent of the per-hit limit.
const MAX_DECODED_MIB: usize = 32;

fn oversized_batch(error: &krafka::KrafkaError) -> bool {
    // Krafka wraps codec errors in a protocol error. Use its local hint
    // only to refine diagnostics. Never forward the underlying message.
    matches!(error, krafka::KrafkaError::Protocol { message, .. }
        if message.contains("possible compression bomb"))
}

fn problem(e: krafka::KrafkaError) -> String {
    if oversized_batch(&e) {
        return format!(
            "Kafka batch exceeds the {MAX_DECODED_MIB} MiB decompression limit. Reduce the producer batch size"
        );
    }
    if e.is_authentication_error() {
        "Kafka authentication failed"
    } else if e.is_authorization_error() {
        "Kafka access denied"
    } else if e.is_unsupported_version() {
        "Kafka API version is unsupported"
    } else if e.is_retriable() {
        // Never forward the broker-supplied message, endpoints or request body.
        return match e {
            krafka::KrafkaError::Broker { code, .. } => format!("Kafka broker error ({code:?})"),
            krafka::KrafkaError::Protocol { kind, .. } => {
                format!("Kafka protocol error ({kind:?})")
            }
            krafka::KrafkaError::Timeout { .. } => "Kafka request timed out".into(),
            _ => "Kafka is unavailable. Check network and broker availability".into(),
        };
    } else {
        "Kafka request failed. Check broker settings, TLS, topic and retained offsets"
    }
    .into()
}

/// A missing leader or a stale epoch can be temporary. Other errors,
/// including denied access and invalid offsets, must surface immediately.
fn offset_vector(
    mut answers: HashMap<(String, i32), krafka::Result<i64>>,
    topic: &str,
    ids: &BTreeSet<i32>,
    ts: i64,
    may_retry: bool,
) -> Result<Option<Offsets>, String> {
    let mut vector = Offsets::new();
    for &id in ids {
        match answers.remove(&(topic.to_owned(), id)) {
            Some(Ok(offset)) if offset >= 0 || (ts >= 0 && offset == -1) => {
                vector.insert(id, offset);
            }
            Some(Ok(_)) => return Err("Invalid Kafka offset response".into()),
            Some(Err(krafka::KrafkaError::Broker {
                code:
                    ErrorCode::FencedLeaderEpoch
                    | ErrorCode::UnknownLeaderEpoch
                    | ErrorCode::NotLeaderForPartition
                    | ErrorCode::LeaderNotAvailable,
                ..
            }))
            | None
                if may_retry => {}
            Some(Err(e)) => return Err(problem(e)),
            None => return Err("Missing Kafka offset response".into()),
        }
    }
    Ok((vector.len() == ids.len()).then_some(vector))
}

struct Reader {
    client: Kafka,
    consumer: Consumer,
    topic: String,
    local: bool,
}

impl Reader {
    async fn connect(connection: Broker, topic: String) -> Result<Self, String> {
        let client = Kafka::builder(connection.bootstrap)
            .client_id("opentp-coverage")
            .security(connection.auth)
            .allow_auto_create_topics(false)
            .connect_timeout(Duration::from_secs(5))
            .request_timeout(Duration::from_secs(10))
            .connect()
            .await
            .map_err(problem)?;
        let consumer = client
            .consumer_without_group()
            .enable_auto_commit(false)
            .metrics_push(false)
            .auto_offset_reset(AutoOffsetReset::None)
            .isolation_level(IsolationLevel::ReadCommitted)
            .max_poll_records(512)
            .max_buffered_records(Some(512))
            .fetch_max_wait(Duration::from_millis(100))
            .fetch_max_bytes(4 * 1024 * 1024)
            .max_partition_fetch_bytes(2 * 1024 * 1024)
            .max_decompressed_size(MAX_DECODED_MIB * 1024 * 1024)
            .build()
            .await
            .map_err(problem)?;
        Ok(Self {
            client,
            consumer,
            topic,
            local: connection.local,
        })
    }
    async fn metadata(&self) -> Result<TopicInfo, String> {
        let meta = self
            .consumer
            .fetch_metadata(Some(&self.topic))
            .await
            .map_err(problem)?;
        if self.local && meta.brokers.iter().any(|b| !loopback(b.host())) {
            return Err("A plaintext broker advertised a non-loopback address".into());
        }
        // A metadata-only principal can list committed offsets even when
        // Fetch is denied. Krafka backs off on that partition instead of
        // returning an error from poll. Check the named topic at startup
        // and on refresh, including a live reader waiting at the high end.
        let description = self
            .client
            .admin()
            .describe_topic(
                &self.topic,
                DescribeTopicsOptions::default().include_authorized_operations(true),
            )
            .await
            .map_err(problem)?;
        if description
            .authorized_operations
            .is_some_and(|ops| !ops.contains(AclOperation::Read))
        {
            return Err("Kafka access denied. Topic read permission is required".into());
        }
        let info = meta
            .topics
            .into_iter()
            .find(|t| t.name == self.topic)
            .ok_or("Kafka topic not found")?;
        if description.topic_id != [0; 16]
            && info.topic_id != [0; 16]
            && description.topic_id != info.topic_id
        {
            return Err("Kafka topic identity changed during discovery".into());
        }
        Ok(info)
    }

    async fn offsets(
        &self,
        ids: &BTreeSet<i32>,
        ts: i64,
        scope: &TopicInfo,
    ) -> Result<Offsets, String> {
        let partitions: Vec<_> = ids.iter().map(|&id| (self.topic.as_str(), id)).collect();
        let mut retries = 0;
        loop {
            let answers = self.consumer.offsets_for_times(&partitions, ts).await;
            let may_retry = retries < 3 && scope.topic_id != [0; 16];
            if let Some(offsets) = offset_vector(answers, &self.topic, ids, ts, may_retry)? {
                return Ok(offsets);
            }
            // A partition may be listed just before its leader can answer
            // ListOffsets. Discard the whole partial vector. Never change
            // the selected topic, partition set or applied cursor to retry.
            retries += 1;
            tokio::time::sleep(Duration::from_millis(100 * retries)).await;
            let fresh = self.metadata().await?;
            if fresh.topic_id != scope.topic_id
                || fresh.partitions.len() != scope.partitions.len()
                || scope
                    .partitions
                    .keys()
                    .any(|id| !fresh.partitions.contains_key(id))
            {
                return Err(
                    "Kafka topic identity or partition set changed during offset discovery".into(),
                );
            }
        }
    }

    async fn continuity(&self, cut: &Cut, metadata: &TopicInfo) -> Result<(), String> {
        let changed: Vec<_> = cut
            .partitions
            .iter()
            .filter_map(|(&id, cursor)| {
                cursor
                    .epoch
                    .filter(|e| Some(*e) != metadata.leader_epoch(id))
                    .map(|epoch| (TopicPartition::new(&self.topic, id), epoch))
            })
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        let mut answers = self
            .client
            .admin()
            .offset_for_leader_epoch(changed.clone(), Default::default())
            .await
            .map_err(problem)?;
        for (partition, _) in changed {
            let end = answers
                .remove(&partition)
                .ok_or("Cannot verify Kafka history")?
                .map_err(problem)?;
            let p = &cut.partitions[&partition.partition()];
            if end.end_offset < p.end.unwrap_or(p.next) {
                return Err("Kafka history diverged. Start a new coverage session".into());
            }
        }
        Ok(())
    }

    async fn start(
        &self,
        s: &mut Session<'_>,
        range: &Range,
        checkpoint: Option<&Checkpoint>,
        saved: Option<Saved>,
    ) -> Result<Scan, String> {
        let metadata = self.metadata().await?;
        let available = metadata.partitions.keys().copied().collect();
        let ids = range.select(&available)?;
        let identity = if checkpoint.is_some() {
            if metadata.topic_id == [0; 16] {
                return Err("Kafka checkpoint needs a stable broker topic ID".into());
            }
            let cluster = self
                .client
                .admin()
                .describe_cluster(Default::default())
                .await
                .map_err(problem)?;
            if cluster.cluster_id.is_empty() {
                return Err("Kafka checkpoint needs a stable cluster ID".into());
            }
            digest(&(
                "coverage-v1",
                &s.info["digest"],
                &s.request.routing,
                &self.topic,
                cluster.cluster_id,
                metadata.topic_id,
                &available,
                &ids,
                range.follow,
                s.request.window,
            ))?
        } else {
            String::new()
        };
        let low = self.offsets(&ids, -2, &metadata).await?;
        // ListOffsets honors the consumer's read_committed isolation level.
        let high = self.offsets(&ids, -1, &metadata).await?;
        let mut cut = if let Some(saved) = saved {
            if saved.identity != identity || !saved.cut.partitions.keys().eq(ids.iter()) {
                return Err("Coverage checkpoint belongs to a different plan, source, route, range mode or window".into());
            }
            let targets = s.request.routing.targets.len();
            saved.state.totals.validate(&s.plan, targets)?;
            match (&saved.state.window, s.request.window) {
                (Some(window), Some(seconds)) => window.validate(seconds, &s.plan, targets)?,
                (None, None) => {}
                _ => return Err("Inconsistent Kafka checkpoint window".into()),
            }
            if saved.state.started < 0
                || saved.state.sequence >= super::config::MAX_COUNT
                || saved.cut.lower.is_some_and(|t| t < 0)
                || saved.cut.upper.is_some() != (!range.follow && saved.cut.lower.is_some())
                || saved.cut.upper.is_some_and(|t| Some(t) < saved.cut.lower)
            {
                return Err("Inconsistent Kafka checkpoint interval".into());
            }
            self.continuity(&saved.cut, &metadata).await?;
            for (&id, c) in &saved.cut.partitions {
                c.validate(id, low[&id], high[&id])?;
                if c.end.is_some() == range.follow {
                    return Err("Inconsistent Kafka checkpoint mode".into());
                }
            }
            s.state = saved.state;
            // Each durable cut precedes its publication. Reserve that number
            // even if the previous reader died while writing to stdout.
            s.state.sequence += 1;
            if let Some(window) = &mut s.state.window {
                window.gap = true;
                window.observing_since = now();
                window.tick(now())?;
            }
            s.source_info["resumed"] = json!(true);
            saved.cut
        } else {
            let time = match range.lower {
                Some(ts) => Some(self.offsets(&ids, ts, &metadata).await?),
                None => None,
            };
            let mut cut = Cut::new(range);
            for &id in &ids {
                let cursor =
                    range.initial(id, low[&id], high[&id], time.as_ref().map(|v| v[&id]))?;
                cut.partitions.insert(id, cursor);
            }
            cut
        };
        for (&id, p) in &mut cut.partitions {
            p.low = low[&id];
            p.visible = high[&id];
            p.epoch = metadata.leader_epoch(id);
        }
        self.consumer
            .assign(&self.topic, ids.iter().copied().collect())
            .await
            .map_err(problem)?;
        self.seek_applied(&cut).await?;
        for (&id, c) in &cut.partitions {
            if c.done() {
                self.consumer.pause(&self.topic, &[id]).await;
            }
        }
        Ok(Scan {
            cut,
            identity,
            ids,
            available,
            topic_id: metadata.topic_id,
        })
    }

    async fn seek_applied(&self, cut: &Cut) -> Result<(), String> {
        self.consumer
            .seek_many(
                cut.partitions
                    .iter()
                    .map(|(&id, p)| (TopicPartition::new(&self.topic, id), p.next)),
            )
            .await
            .map_err(problem)
    }

    async fn refresh(&self, s: &mut Session<'_>, scan: &mut Scan) -> Result<(), String> {
        let metadata = self.metadata().await?;
        let available: BTreeSet<_> = metadata.partitions.keys().copied().collect();
        if metadata.topic_id != scan.topic_id || !scan.available.is_subset(&available) {
            return Err("Kafka topic identity or partition set changed".into());
        }
        if available != scan.available {
            if s.request.options.follow {
                return Err("Kafka added partitions. Start a new session to change scope".into());
            }
            s.source_info["partitionsAdded"] = json!(true);
        }
        self.continuity(&scan.cut, &metadata).await?;
        let low = self.offsets(&scan.ids, -2, &metadata).await?;
        let high = self.offsets(&scan.ids, -1, &metadata).await?;
        for (&id, p) in &mut scan.cut.partitions {
            p.validate(id, low[&id], high[&id])?;
            p.low = low[&id];
            p.visible = high[&id];
            p.epoch = metadata.leader_epoch(id);
        }
        Ok(())
    }

    async fn consume(
        &self,
        s: &mut Session<'_>,
        scan: &mut Scan,
        workers: &mut Workers,
        checkpoint: Option<&Checkpoint>,
    ) -> Result<End, String> {
        let initial = s.state.totals.traffic.records;
        let mut refresh = Instant::now();
        let mut progress = Instant::now();
        let mut retries = 0u32;
        let mut retry_count = 0u64;
        s.source_info["pollRetries"] = json!(retry_count);
        let mut latency = Latency::default();
        if let Some(file) = checkpoint {
            // Persist the starting vector even if killed before the first
            // interval. Re-evaluating "latest" on resume would skip records.
            file.save(&scan.identity, &scan.cut, &s.state)?;
        }
        scan.cut.report(&mut s.source_info);
        if s.request.options.follow {
            s.emit(End::Running)?;
        }
        let mut advances = Vec::new();
        let end = loop {
            if scan.cut.complete() {
                break End::Exhausted;
            }
            if !s.active() {
                break End::Interrupted;
            }
            if !s.request.options.follow && progress.elapsed() > Duration::from_secs(30) {
                return Err("Kafka did not confirm the requested end position".into());
            }
            let records = match self.consumer.poll(Duration::from_millis(200)).await {
                Ok(v) => {
                    if retries != 0 {
                        // Reject a replaced topic or a lost retained prefix
                        // before admitting anything after a transport error.
                        self.refresh(s, scan).await?;
                        retries = 0;
                    }
                    v
                }
                Err(e) if e.is_retriable() && !oversized_batch(&e) && retries < 3 => {
                    if !s.active() {
                        break End::Interrupted;
                    }
                    retries += 1;
                    retry_count += 1;
                    s.source_info["pollRetries"] = json!(retry_count);
                    // Clear any buffered suffix from the failed poll in one
                    // atomic seek. No worker from the prior poll is in flight.
                    self.seek_applied(&scan.cut).await?;
                    tokio::time::sleep(Duration::from_millis(200 * u64::from(retries))).await;
                    continue;
                }
                Err(e) => return Err(problem(e)),
            };
            let delivered = Instant::now();
            let remaining = s
                .request
                .options
                .limit
                .map_or(u64::MAX, |n| n - (s.state.totals.traffic.records - initial));
            let at = now();
            let batch = workers.process(records, &scan.cut, remaining, at)?;
            // Confirm all positions first. A failed worker or a lost
            // assignment cannot advance only part of the cut.
            advances.clear();
            for (&id, p) in &scan.cut.partitions {
                if p.done() {
                    continue;
                }
                let applied = batch.next.get(&id).copied().unwrap_or(p.next);
                // After a complete poll the delivery position can also prove
                // progress over control records and compacted tail gaps.
                let next = if batch.limited {
                    applied
                } else {
                    let n = self
                        .consumer
                        .position(&self.topic, id)
                        .await
                        .ok_or("Lost Kafka delivery position")?;
                    if n < applied {
                        return Err("Kafka delivery position moved backwards".into());
                    }
                    p.clamp(n)
                };
                if next != p.next {
                    advances.push((id, next));
                }
            }
            if batch.delta.traffic.records > 0 || batch.delta.diagnostics.filtered_by_time > 0 {
                s.state.apply(&batch.delta, at)?;
                latency.record(delivered.elapsed());
            }
            for &(id, next) in &advances {
                let p = scan.cut.partitions.get_mut(&id).unwrap();
                p.next = next;
                p.visible = p.visible.max(next);
                progress = Instant::now();
            }
            for &(id, next) in &advances {
                if scan.cut.partitions[&id].done() {
                    self.consumer.pause(&self.topic, &[id]).await;
                    // Discard any fetched records beyond this partition's
                    // exclusive end so they cannot starve the others.
                    self.consumer
                        .seek(&self.topic, id, next)
                        .await
                        .map_err(problem)?;
                }
            }
            if batch.limited {
                break End::Limit;
            }
            if refresh.elapsed() >= Duration::from_secs(5) {
                self.refresh(s, scan).await?;
                latency.report(&mut s.source_info);
                scan.cut.report(&mut s.source_info);
                s.source_info["progressAgeMs"] = json!(progress.elapsed().as_millis() as u64);
                s.source_info["peakQueueBytes"] = json!(workers.peak_bytes());
                if let Some(window) = &mut s.state.window {
                    window.tick(now())?;
                }
                if let Some(file) = checkpoint {
                    file.save(&scan.identity, &scan.cut, &s.state)?;
                }
                s.progress()?;
                refresh = Instant::now();
            }
        };
        if end != End::Interrupted {
            self.refresh(s, scan).await?;
        }
        latency.report(&mut s.source_info);
        scan.cut.report(&mut s.source_info);
        s.source_info["peakQueueBytes"] = json!(workers.peak_bytes());
        s.source_info["progressAgeMs"] = json!(progress.elapsed().as_millis() as u64);
        if let Some(file) = checkpoint {
            file.save(&scan.identity, &scan.cut, &s.state)?;
        }
        Ok(end)
    }
}

/// Per-reader histogram, using 1 ms buckets and a bounded overflow bin.
struct Latency {
    bins: [u64; 1001],
    samples: u64,
    max: u64,
}
impl Default for Latency {
    fn default() -> Self {
        Self {
            bins: [0; 1001],
            samples: 0,
            max: 0,
        }
    }
}
impl Latency {
    fn record(&mut self, elapsed: Duration) {
        let ms = elapsed.as_micros().div_ceil(1000) as u64;
        self.max = self.max.max(ms);
        self.bins[ms.min(1000) as usize] += 1;
        self.samples += 1;
    }
    fn report(&self, out: &mut serde_json::Value) {
        let percentile = |p: u64| {
            let nth = (self.samples * p).div_ceil(100);
            let mut sum = 0;
            self.bins.iter().enumerate().find_map(|(i, n)| {
                sum += n;
                (sum >= nth && nth != 0).then_some(if i == 1000 { self.max } else { i as u64 })
            })
        };
        out["pollToApplyMs"] = json!({"samples":self.samples, "p50":percentile(50u64),
            "p95":percentile(95u64),"p99":percentile(99u64),"max":self.max});
    }
}

struct Scan {
    identity: String,
    ids: BTreeSet<i32>,
    available: BTreeSet<i32>,
    topic_id: [u8; 16],
    cut: Cut,
}

pub(super) fn run(s: &mut Session<'_>, connection: Broker) -> Result<End, String> {
    let Source::Kafka { topic, .. } = &s.request.source else {
        unreachable!()
    };
    let file = s
        .request
        .options
        .checkpoint
        .as_deref()
        .map(Checkpoint::open)
        .transpose()?;
    let saved = file.as_ref().map(Checkpoint::read).transpose()?.flatten();
    let range = Range::parse(&s.request, now(), saved.is_some())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Cannot start Kafka reader")?;
    let reader = runtime.block_on(Reader::connect(connection, topic.clone()))?;
    let mut scan = runtime.block_on(reader.start(s, &range, file.as_ref(), saved))?;
    let count = s
        .request
        .options
        .workers
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(4)));
    s.source_info["workers"] = json!(count);
    let plan = s.plan.clone();
    let routing = s.request.routing.clone();
    let outcome = std::thread::scope(|scope| {
        let mut workers = Workers::spawn(scope, &plan, &routing, count);
        runtime.block_on(reader.consume(s, &mut scan, &mut workers, file.as_ref()))
    });
    scan.cut.report(&mut s.source_info);
    let _ = runtime.block_on(reader.consumer.close());
    outcome
}
