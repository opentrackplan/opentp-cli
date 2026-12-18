//! Observe processed logical hits against a pinned inspection snapshot.
mod aggregate;
pub(crate) mod config;
mod jsonl;
pub(crate) mod metrics;
mod output;
mod report;
mod window;
mod workers;

use crate::{cli::Options, diagnostics::Log, matching::prepared::Prepared, snapshot::Snapshot};
use aggregate::Stats;
use config::Request;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use window::Window;

type Timestamp = i64;
fn now() -> Timestamp {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Running,
    Exhausted,
    Limit,
    Interrupted,
    Failed,
}
impl End {
    fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Exhausted => "complete",
            Self::Limit => "sample",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
        }
    }
    fn reason(self) -> Option<&'static str> {
        match self {
            Self::Running => None,
            Self::Exhausted => Some("exhausted"),
            Self::Limit => Some("limit"),
            Self::Interrupted => Some("interrupted"),
            Self::Failed => Some("error"),
        }
    }
}

#[derive(Default)]
struct State {
    last_record: Option<Timestamp>,
    started: Timestamp,
    sequence: u64,
    totals: Stats,
    window: Option<Window>,
}
impl State {
    fn apply(&mut self, delta: &Stats, at: Timestamp) -> Result<(), String> {
        if let Some(window) = &mut self.window {
            window.apply(delta, at)?;
        }
        self.totals.merge(delta)?;
        if delta.traffic.records != 0 {
            self.last_record = Some(at);
        }
        Ok(())
    }
}

struct Session<'s> {
    request: Request,
    plan: Arc<Prepared<'s>>,
    info: Value,
    source_info: Value,
    state: State,
    running: Arc<AtomicBool>,
    last_report: Instant,
    interactive: bool,
    metrics: Option<metrics::Exporter>,
    publish: &'s mut dyn FnMut(Value) -> Result<(), String>,
}

fn fingerprint(snapshot: &Snapshot) -> String {
    let p = &snapshot.plan;
    let mut hash = Sha256::new();
    for doc in [&p.config, &p.settings["checks"]] {
        hash.update(serde_json::to_vec(doc).expect("plan value"));
    }
    hash.update(serde_json::to_vec(&p.dicts).expect("dictionary values"));
    for e in &p.events {
        hash.update(serde_json::to_vec(&(&e.path, &e.doc)).expect("event document"));
    }
    format!("{:x}", hash.finalize())
}

impl Session<'_> {
    fn active(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
    fn emit(&mut self, end: End) -> Result<(), String> {
        let time = now();
        let value = report::build(self, end, time)?;
        if let Some(metrics) = &self.metrics {
            metrics.update(&value, self.state.last_record, time);
        }
        (self.publish)(value)?;
        self.last_report = Instant::now();
        Ok(())
    }
    fn report_due(&self) -> bool {
        (self.interactive || self.request.options.follow)
            && self.last_report.elapsed() >= Duration::from_secs(5)
    }
}

pub(super) fn observe(
    snapshot: &Snapshot,
    cli: &Options,
    running: Arc<AtomicBool>,
    metrics: Option<metrics::Exporter>,
    publish: &mut dyn FnMut(Value) -> Result<(), String>,
) -> Result<u8, String> {
    let request = Request::new(snapshot, cli)?;
    let plan = Prepared::new(snapshot, &request.routing.targets);
    let at = now();
    let mut s = Session {
        source_info: json!({"type":"jsonl","targets":request.routing.targets, "workers":request.workers, "peakQueueBytes":0,
            "mode":if request.options.follow {"follow"}else{"finite"},"limit":request.options.limit}),
        info: json!({"opentp":snapshot.plan.config["opentp"],"version":snapshot.plan.config["info"]["version"],
            "digest":fingerprint(snapshot),"skippedPaths":snapshot.plan.unmatched_event_paths.len(),
            "warnings":snapshot.warnings.len()}),
        state: State {
            started: at,
            sequence: 0,
            totals: Default::default(),
            last_record: None,
            window: request.options.window.map(|n| Window::new(n, at)),
        },
        request,
        plan: Arc::new(plan),
        running,
        metrics,
        publish,
        last_report: Instant::now(),
        interactive: cli.command == crate::cli::Command::Serve,
    };
    let result = jsonl::run(&mut s);
    match result {
        Ok(end) => {
            s.emit(end)?;
            Ok(if end == End::Interrupted { 130 } else { 0 })
        }
        Err(e) => {
            if s.state.totals.traffic.records > 0 || s.state.sequence > 0 {
                let _ = s.emit(End::Failed);
            }
            Err(e)
        }
    }
}

pub(super) fn run(cli: &Options, log: Log) -> Result<u8, String> {
    let snapshot = Snapshot::inspect(cli, log)?;
    let running = Arc::new(AtomicBool::new(true));
    let flag = running.clone();
    ctrlc::set_handler(move || flag.store(false, Ordering::Relaxed)).map_err(|e| e.to_string())?;
    output::publish(&snapshot, cli, running)
}
