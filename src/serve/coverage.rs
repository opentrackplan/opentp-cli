//! One opt-in reader per server. Browsers only read immutable projections.
//! No request can select an address, change the stream or start another reader.
use super::http::{Query, Result};
use crate::{
    cli::Options,
    coverage,
    model::{array, text},
    snapshot::Snapshot,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

struct Publication {
    data: Option<Arc<Value>>,
    error: Option<&'static str>,
    published: Instant,
    stale: bool,
}

pub(super) struct Monitor {
    generation: u64,
    running: Arc<AtomicBool>,
    latest: Mutex<Publication>,
}
impl Monitor {
    pub fn start(opts: &Options, snapshot: Option<Arc<Snapshot>>) -> Option<Arc<Self>> {
        opts.coverage.source.as_ref()?;
        let initial = snapshot.filter(|snap| snap.problems.is_empty());
        let this = Arc::new(Self {
            running: Arc::new(AtomicBool::new(initial.is_some())),
            generation: initial.as_ref().map_or(0, |s| s.generation),
            latest: Mutex::new(Publication {
                data: None,
                error: None,
                published: Instant::now(),
                stale: initial.is_none(),
            }),
        });
        if let Some(snapshot) = initial {
            let session = this.clone();
            let opts = opts.clone();
            let reader = std::thread::Builder::new()
                .name("opentp-coverage".into())
                .spawn(move || session.read(&snapshot, &opts));
            if reader.is_err() {
                this.latest.lock().unwrap().error = Some("Cannot start the reader.");
                this.running.store(false, Ordering::Relaxed);
            }
        }
        Some(this)
    }

    fn read(&self, snapshot: &Snapshot, opts: &Options) {
        let result = coverage::observe(snapshot, opts, self.running.clone(), &mut |value| {
            let mut view = self.latest.lock().unwrap();
            if !view.stale {
                view.data = Some(Arc::new(value));
                view.published = Instant::now();
            }
            Ok(())
        });
        if let Err(message) = result {
            // Repository and connector errors can include private details.
            // Expose only fixed, actionable categories to the browser.
            let reason = if message.contains("target") || message.contains("routing") {
                "Check coverage.target and its mapping to plan targets."
            } else if message.contains("source") && message.contains("Unknown") {
                "The selected source is missing from coverage.sources."
            } else {
                "Cannot read this source. Check the local profile and run opentp coverage for details."
            };
            self.latest.lock().unwrap().error = Some(reason);
        }
        self.running.store(false, Ordering::Relaxed);
    }

    pub fn check(&self, current: Option<u64>) {
        if current != Some(self.generation) {
            self.stop();
            let mut view = self.latest.lock().unwrap();
            view.stale = true;
            view.data = None;
            view.error = None;
        }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }

    pub fn request(&self, s: &Snapshot, path: &str, q: &Query) -> Result<Value> {
        let (snapshot, age, failure) = {
            let view = self
                .latest
                .lock()
                .map_err(|_| (503, "Coverage unavailable"))?;
            if view.stale {
                if path != "/api/coverage" {
                    return Err((409, "Coverage belongs to the previous plan"));
                }
                return Ok(
                    json!({"status":"stale","message":"The plan or its settings changed. Restart serve to reconnect this source."}),
                );
            }
            (view.data.clone(), view.published.elapsed(), view.error)
        };
        let Some(data) = snapshot else {
            if path != "/api/coverage" {
                return Err((409, "No current coverage report"));
            }
            return Ok(
                json!({"status":if failure.is_some(){"failed"}else{"starting"},"message":failure}),
            );
        };
        if path == "/api/coverage/events" {
            return page(s, &data, q);
        }
        let status = if failure.is_some() {
            "failed"
        } else if data["run"]["state"] == "running" && age > Duration::from_secs(15) {
            "delayed"
        } else {
            text(&data["run"]["state"])
        };
        let mut summary = totals(&data);
        for name in ["reportVersion", "run", "plan"] {
            summary[name] = data[name].clone();
        }
        // Only aggregate lag is needed. Keep source coordinates out of the UI.
        let source = &data["source"];
        let lag = array(&source["partitions"])
            .iter()
            .filter_map(|p| text(&p["lagOffsets"]).parse::<u64>().ok())
            .map(u128::from)
            .sum::<u128>();
        summary["source"] = json!({"type":source["type"],"mode":source["mode"],"targets":source["targets"],
            "lagOffsets":lag.to_string(),"progressAgeMs":source["progressAgeMs"],
            "timestampFrom":source["timestampFrom"],"timestampUntil":source["timestampUntil"],
            "retentionMayLimitHistory":source["retentionMayLimitHistory"]});
        if let Some(window) = data.get("window") {
            summary["window"] = totals(window);
        }
        summary["status"] = json!(status);
        summary["message"] = json!(failure);
        Ok(summary)
    }
}
fn totals(source: &Value) -> Value {
    let mut out = json!({});
    for field in [
        "traffic",
        "coverage",
        "rates",
        "targetTraffic",
        "diagnostics",
        "observedOverlaps",
        "start",
        "end",
        "clock",
        "warmingUp",
        "observationGap",
    ] {
        if let Some(v) = source.get(field) {
            out[field] = v.clone();
        }
    }
    out
}

fn page(s: &Snapshot, report: &Value, q: &Query) -> Result<Value> {
    let get = |key: &str| q.get(key).map(String::as_str);
    if get("generation").and_then(|n| n.parse::<u64>().ok()) != Some(s.generation)
        || get("sequence")
            .and_then(|n| n.parse::<u64>().ok())
            .is_none_or(|n| report["run"]["sequence"] != n)
    {
        return Err((409, "Coverage changed. Request the current summary first."));
    }
    let data = match get("scope").unwrap_or("lifetime") {
        "lifetime" => report,
        "window" => report.get("window").ok_or((400, "No rolling window"))?,
        _ => return Err((400, "Unknown scope")),
    };
    let number = |key: &str, default: usize| {
        get(key).map_or(Ok(default), |v| {
            v.parse::<usize>().map_err(|_| (400, "Invalid page"))
        })
    };
    let skip = number("offset", 0)?;
    let limit = number("limit", 50)?;
    if !(1..=100).contains(&limit) {
        return Err((400, "Page size must be 1 to 100"));
    }
    let target = get("target");
    if target.is_some_and(|t| !array(&report["source"]["targets"]).iter().any(|id| id == t)) {
        return Err((400, "Unknown coverage target"));
    }
    let wanted = get("q").filter(|v| !v.trim().is_empty()).map(|needle| {
        s.ranked(needle, s.plan.events.len())
            .into_iter()
            .map(|(e, _, _)| e.key.as_str())
            .collect::<HashSet<_>>()
    });
    let filter = get("filter").unwrap_or("all");
    if !matches!(
        filter,
        "all" | "covered" | "uncovered" | "unseen" | "historical" | "problems" | "excluded"
    ) {
        return Err((400, "Unknown coverage filter"));
    }
    let rows = array(&data["events"]).iter().filter(|row| {
        let key = text(&row["key"]);
        if target.is_some_and(|t| row["target"] != t)
            || get("key").is_some_and(|k| k != key)
            || wanted.as_ref().is_some_and(|keys| !keys.contains(key))
        {
            return false;
        }
        match filter {
            "covered" => row["covered"] == true,
            "uncovered" => row["eligible"] == true && row["covered"] == false,
            "unseen" => row["eligible"] == true && row["recognizedHits"] == 0,
            "historical" => row["historicalOnlyHits"] != 0,
            "problems" => ["invalidHits", "incompleteHits", "ambiguousHits"]
                .iter()
                .any(|k| row[*k] != 0),
            "excluded" => row["eligible"] == false,
            _ => true,
        }
    });
    let mut count = 0usize;
    let mut events = vec![];
    for row in rows {
        if count >= skip && events.len() < limit {
            events.push(row);
        }
        count += 1;
    }
    Ok(json!({"sequence":report["run"]["sequence"],"total":count,"offset":skip,"events":events}))
}
