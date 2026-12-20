//! Single loopback listener. A short lock protects the plan generation and
//! indexes. Never hold it while waiting for a client to read or write bytes.
mod api;
mod coverage;
mod december;
mod http;
mod snippet;

#[cfg(feature = "embed-ui")]
mod bundle {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}
#[cfg(not(feature = "embed-ui"))]
mod bundle {
    pub const DIGEST: &str = "";
    pub const ASSETS: &[(&str, &str, &[u8])] = &[];
}
use crate::{cli::Options, config, diagnostics::Log, snapshot::Store};
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, TcpListener},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}
pub(crate) fn run(o: &Options, log: Log) -> Result<u8, String> {
    if bundle::ASSETS.is_empty() {
        return Err("Missing embedded UI. In ui/ run 'npm ci' and 'npm run build', then 'cargo build --locked --release --features embed-ui' in the CLI directory.".into());
    }
    let mut store = Store::offline(o);
    let initial = store.current();
    if let Err(e) = &initial {
        if config::find(&o.root).is_none() || e.contains("No verified local copy") {
            return Err(e.to_string());
        }
        log.warn("Cannot load this plan. The reference will retry after edits.");
    }
    let port = o.port.unwrap_or(8080);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|e| {
        format!("Cannot listen on 127.0.0.1:{port} ({e}). Try --port 0 or another free port.")
    })?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let host = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .to_string();
    let running = Arc::new(AtomicBool::new(true));
    let flag = running.clone();
    ctrlc::set_handler(move || flag.store(false, Ordering::Relaxed)).map_err(|e| e.to_string())?;
    let active = Arc::new(AtomicUsize::new(0));
    let monitor = coverage::Monitor::start(o, store.pinned())?;
    let mut revision = Instant::now();
    let shared = Arc::new(Mutex::new(store));
    eprintln!("OpenTrackPlan reference at http://{host}/");
    while running.load(Ordering::Relaxed) {
        // Stop an old reader even if no browser is currently connected.
        if let Some(view) = &monitor
            && revision.elapsed() >= Duration::from_secs(1)
            && let Ok(mut store) = shared.try_lock()
        {
            view.check(store.current().ok().map(|s| s.generation));
            revision = Instant::now();
        }
        match listener.accept() {
            Ok((socket, peer)) => {
                if !peer.ip().is_loopback() || active.load(Ordering::Relaxed) >= 32 {
                    continue;
                }
                active.fetch_add(1, Ordering::Relaxed);
                let permit = Permit(active.clone());
                let (state, name, view) = (shared.clone(), host.clone(), monitor.clone());
                let _ = thread::Builder::new().spawn(move || {
                    let _permit = permit;
                    let _ = http::handle(socket, &name, &state, view.as_deref());
                });
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
            Err(e) if e.kind() == ErrorKind::Interrupted => (),
            Err(e) => {
                log.error(format!("Listener failed: {e}"));
                return Ok(1);
            }
        }
    }
    if let Some(monitor) = monitor {
        monitor.stop();
    }
    Ok(0)
}
