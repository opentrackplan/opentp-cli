//! Observe processed logical hits against a pinned inspection snapshot.
mod aggregate;
mod clickhouse;
pub(crate) mod config;
mod connection;
mod jsonl;
mod kafka;
mod output;
mod report;
pub(crate) use report::lag_offsets;
mod window;

use crate::{cli::Options, diagnostics::Log, matching::prepared::Prepared, snapshot::Snapshot};
use aggregate::Stats;
use config::{Request, Source};
use serde::{Deserialize, Serialize};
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

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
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
        self.totals.merge(delta)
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
        let value = report::build(self, end)?;
        (self.publish)(value)?;
        self.last_report = Instant::now();
        Ok(())
    }
    fn progress(&mut self) -> Result<(), String> {
        if (self.interactive || self.request.options.follow)
            && self.last_report.elapsed() >= Duration::from_secs(5)
        {
            self.emit(End::Running)?;
        }
        Ok(())
    }
}

pub(super) fn observe(
    snapshot: &Snapshot,
    cli: &Options,
    running: Arc<AtomicBool>,
    publish: &mut dyn FnMut(Value) -> Result<(), String>,
) -> Result<u8, String> {
    let request = Request::new(snapshot, cli)?;
    let plan = Prepared::new(snapshot, &request.routing.targets);
    let at = now();
    let mut s = Session {
        source_info: json!({"type":request.source.kind(),"targets":request.routing.targets,
            "mode":if request.options.follow {"follow"}else{"finite"},"limit":request.options.limit}),
        info: json!({"opentp":snapshot.plan.config["opentp"],"version":snapshot.plan.config["info"]["version"],
            "digest":fingerprint(snapshot),"skippedPaths":snapshot.plan.unmatched_event_paths.len(),
            "warnings":snapshot.warnings.len()}),
        state: State {
            started: at,
            sequence: 0,
            totals: Default::default(),
            window: request.window.map(|n| Window::new(n, at)),
        },
        request,
        plan: Arc::new(plan),
        running,
        publish,
        last_report: Instant::now(),
        interactive: cli.command == crate::cli::Command::Serve,
    };
    let result = match connection::open(&s.request.source, cli, &snapshot.plan)? {
        connection::Connection::File => {
            let Source::Jsonl { file } = &s.request.source else {
                unreachable!()
            };
            jsonl::run(file.clone(), &mut s)
        }
        connection::Connection::Kafka(broker) => kafka::run(&mut s, *broker),
        connection::Connection::ClickHouse(db) => clickhouse::run(&mut s, db),
    };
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
