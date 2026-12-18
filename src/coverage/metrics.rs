//! Optional Prometheus text exposition for a single running observer.
//! Scrapes own an immutable string and never wait for the next report.
use super::Timestamp;
use crate::model::{array, text};
use serde_json::Value;
use std::{
    fmt::Write,
    io::{self, Read, Write as _},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Snapshot = Arc<Mutex<Arc<str>>>;
pub(crate) struct Exporter {
    address: SocketAddr,
    latest: Snapshot,
    stop: Arc<AtomicBool>,
    server: Option<JoinHandle<()>>,
}

impl Exporter {
    pub(crate) fn bind(address: Option<SocketAddr>) -> Result<Option<Self>, String> {
        let Some(address) = address else {
            return Ok(None);
        };
        let listener = TcpListener::bind(address)
            .map_err(|e| format!("Cannot listen for Prometheus metrics at {address} ({e}). Choose another --metrics address."))?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let latest: Snapshot = Arc::new(Mutex::new(Arc::from("")));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopped) = (latest.clone(), stop.clone());
        let server = thread::Builder::new()
            .name("opentp-metrics".into())
            .spawn(move || listen(listener, shared, stopped))
            .map_err(|_| "Cannot start Prometheus listener")?;
        Ok(Some(Self {
            address,
            latest,
            stop,
            server: Some(server),
        }))
    }

    pub(super) fn update(&self, report: &Value, last: Option<Timestamp>, at: Timestamp) {
        let value: Arc<str> = render(report, last, at).into();
        let initial = std::mem::replace(&mut *self.latest.lock().unwrap(), value).is_empty();
        if initial {
            eprintln!("Prometheus metrics at http://{}/metrics", self.address);
        }
    }
}

impl Drop for Exporter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(server) = self.server.take() {
            server.thread().unpark();
            let _ = server.join();
        }
    }
}

fn listen(listener: TcpListener, latest: Snapshot, stop: Arc<AtomicBool>) {
    let mut clients: Vec<JoinHandle<()>> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((socket, _)) => {
                clients.retain(|handle| !handle.is_finished());
                if clients.len() < 4 {
                    let view = latest.lock().unwrap().clone();
                    if let Ok(handle) =
                        thread::Builder::new()
                            .name("opentp-scrape".into())
                            .spawn(move || {
                                let _ = respond(socket, &view);
                            })
                    {
                        clients.push(handle);
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => thread::park_timeout(Duration::from_millis(25)),
        }
    }
}

fn local_host(headers: &[httparse::Header<'_>], address: SocketAddr) -> bool {
    let mut hosts = headers
        .iter()
        .filter(|h| h.name.eq_ignore_ascii_case("host"));
    let Some(host) = hosts.next().and_then(|h| std::str::from_utf8(h.value).ok()) else {
        return false;
    };
    hosts.next().is_none()
        && (host.parse::<SocketAddr>().ok() == Some(address)
            || host.eq_ignore_ascii_case(&format!("localhost:{}", address.port()))
            || address.port() == 80
                && (host.eq_ignore_ascii_case("localhost") || host == address.ip().to_string()))
}

fn respond(mut socket: TcpStream, view: &str) -> io::Result<()> {
    socket.set_nonblocking(false)?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut bytes = [0; 8192];
    let mut used = 0;
    let (status, body) = loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Ok(());
        };
        socket.set_read_timeout(Some(remaining))?;
        let n = socket.read(&mut bytes[used..])?;
        if n == 0 {
            return Ok(());
        }
        used += n;
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut request = httparse::Request::new(&mut headers);
        match request.parse(&bytes[..used]) {
            Ok(httparse::Status::Partial) if used < bytes.len() => continue,
            Ok(httparse::Status::Complete(_)) => (),
            _ => break ("400 Bad Request", ""),
        }
        if request.method != Some("GET") {
            break ("405 Method Not Allowed", "");
        }
        if request.path != Some("/metrics") {
            break ("404 Not Found", "");
        }
        let local = socket.local_addr()?;
        if local.ip().is_loopback() && !local_host(request.headers, local) {
            break ("403 Forbidden", "");
        }
        if request
            .headers
            .iter()
            .any(|h| h.name.eq_ignore_ascii_case("origin"))
        {
            break ("403 Forbidden", "");
        }
        if view.is_empty() {
            break ("503 Service Unavailable", "");
        }
        break ("200 OK", view);
    };
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    let allow = if status.starts_with("405") {
        "Allow: GET\r\n"
    } else {
        ""
    };
    write!(
        socket,
        "HTTP/1.1 {status}\r\n{allow}Content-Type: text/plain; version=0.0.4; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nCross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    socket.write_all(body.as_bytes())
}

fn escaped(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('"', "\\\"")
}

fn describe(out: &mut String, name: &str, kind: &str, help: &str) {
    let _ = writeln!(
        out,
        "# HELP opentp_coverage_{name} {help}\n# TYPE opentp_coverage_{name} {kind}"
    );
}

fn render(report: &Value, last: Option<Timestamp>, at: Timestamp) -> String {
    let mut out = String::new();
    describe(
        &mut out,
        "records_total",
        "counter",
        "Nonblank records since startup by mutually exclusive outcome.",
    );
    for (outcome, key) in [
        ("matched_current", "matchedCurrent"),
        ("matched_historical_only", "matchedHistoricalOnly"),
        ("invalid", "invalid"),
        ("incomplete", "incomplete"),
        ("ambiguous", "ambiguous"),
        ("unmatched", "unmatched"),
        ("unrouted", "unrouted"),
        ("malformed", "malformed"),
    ] {
        let _ = writeln!(
            out,
            "opentp_coverage_records_total{{outcome=\"{outcome}\"}} {}",
            report["traffic"][key]
        );
    }
    let view = report.get("window").unwrap_or(report);
    let coverage = &view["coverage"];
    describe(
        &mut out,
        "events",
        "gauge",
        "Distinct event keys in the active scope.",
    );
    for state in ["eligible", "covered"] {
        let _ = writeln!(
            out,
            "opentp_coverage_events{{state=\"{state}\"}} {}",
            coverage["events"][state]
        );
    }
    describe(
        &mut out,
        "deployments",
        "gauge",
        "Event and target pairs in the active scope.",
    );
    for row in array(&coverage["byTarget"]) {
        let target = escaped(text(&row["target"]));
        for state in ["eligible", "covered"] {
            let _ = writeln!(
                out,
                "opentp_coverage_deployments{{target=\"{target}\",state=\"{state}\"}} {}",
                row[state]
            );
        }
    }
    for (name, value, help) in [
        (
            "window_seconds",
            view["seconds"].as_u64().unwrap_or(0),
            "Processing window width in seconds, zero for lifetime.",
        ),
        (
            "window_ready",
            u64::from(view["warmingUp"] != true),
            "One after a full window or in lifetime mode.",
        ),
        (
            "window_records",
            view["traffic"]["records"].as_u64().unwrap_or(0),
            "Records in the active scope.",
        ),
    ] {
        describe(&mut out, name, "gauge", help);
        let _ = writeln!(out, "opentp_coverage_{name} {value}");
    }
    for (name, timestamp, help) in [
        (
            "last_record_timestamp_seconds",
            last,
            "Unix time of the last processed nonblank record.",
        ),
        (
            "snapshot_timestamp_seconds",
            Some(at),
            "Unix time of the last published snapshot.",
        ),
    ] {
        if let Some(ms) = timestamp {
            describe(&mut out, name, "gauge", help);
            let _ = writeln!(out, "opentp_coverage_{name} {}.{:03}", ms / 1000, ms % 1000);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coverage::aggregate::Traffic;
    use serde_json::json;

    #[test]
    fn counters_do_not_expire_and_labels_never_use_input_values() {
        let mut report = json!({
            "traffic": Traffic::default(),
            "coverage":{"events":{"eligible":2,"covered":1},"byTarget":[
                {"target":"web\\\"\n","eligible":2,"covered":1}
            ]},
            "events":[{"key":"private"}]
        });
        let initial = render(&report, None, 1000);
        assert!(initial.contains("window_seconds 0\n"));
        assert!(initial.contains("window_ready 1\n"));
        assert!(!initial.contains("last_record_timestamp_seconds"));
        assert!(initial.contains("target=\"web\\\\\\\"\\n\""));
        assert!(!initial.contains("private"));
        report["traffic"]["matchedCurrent"] = 12.into();
        report["window"] = json!({"warmingUp":true,"seconds":60,"traffic":{"records":0},
            "coverage":{"events":{"eligible":2,"covered":0},"byTarget":[]}});
        let live = render(&report, Some(1222), 89001);
        assert_eq!(live.matches("records_total{outcome").count(), 8);
        for expected in [
            "window_ready 0\n",
            "window_seconds 60\n",
            "window_records 0\n",
            "matched_current\"} 12\n",
            "events{state=\"covered\"} 0\n",
            "last_record_timestamp_seconds 1.222\n",
            "snapshot_timestamp_seconds 89.001\n",
        ] {
            assert!(live.contains(expected), "{live}");
        }
    }
}
