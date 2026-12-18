//! Only one replaceable snapshot may wait behind a slow stdout writer.
//! The reader and metrics remain independent of a blocked output pipe.
use super::{metrics::Exporter, observe, report};
use crate::{cli::Options, snapshot::Snapshot};
use serde_json::Value;
use std::{
    io::Write,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    time::Duration,
};

fn write(value: Value, json: bool) -> Result<(), String> {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    if json {
        serde_json::to_writer(&mut out, &value).map_err(|_| "Cannot write coverage report")?;
        writeln!(out)
    } else {
        write!(out, "{}", report::render(&value))
    }
    .and_then(|_| out.flush())
    .map_err(|_| "Cannot write coverage report".to_owned())
}

#[derive(Default)]
struct Slot {
    pending: Option<Value>,
    coalesced: u64,
    closed: bool,
}
impl Slot {
    fn replace(&mut self, mut value: Value, follow: bool) -> Result<(), String> {
        if self.closed {
            return Err("Cannot write coverage report".into());
        }
        if self.pending.is_some() {
            self.coalesced += 1;
        }
        if follow {
            value["run"]["coalesced"] = self.coalesced.into();
        }
        self.pending = Some(value);
        Ok(())
    }
}

#[derive(Default)]
struct Mailbox {
    slot: Mutex<Slot>,
    ready: Condvar,
}
impl Mailbox {
    fn close(&self) {
        self.slot.lock().unwrap().closed = true;
        self.ready.notify_one();
    }
    fn drain(&self, json: bool) -> Result<(), String> {
        loop {
            let mut queue = self
                .ready
                .wait_while(self.slot.lock().unwrap(), |s| {
                    s.pending.is_none() && !s.closed
                })
                .unwrap();
            let Some(value) = queue.pending.take() else {
                return Ok(());
            };
            drop(queue);
            write(value, json)?;
        }
    }
}

// A pipe can stay open forever without accepting another byte. A scoped
// join would then block even after Ctrl+C. Keep the writer independent of
// the reader and borrowed data. Give a cancelled CLI
// a grace period to deliver the final report before reporting a failed write.
fn finish(
    done: Receiver<Result<(), String>>,
    running: &AtomicBool,
    grace: Duration,
) -> Result<(), String> {
    loop {
        let interrupted = !running.load(Ordering::Relaxed);
        let wait = if interrupted {
            grace
        } else {
            Duration::from_millis(100)
        };
        match done.recv_timeout(wait) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Disconnected) => return Err("Coverage writer failed".into()),
            Err(RecvTimeoutError::Timeout) if interrupted => {
                return Err(
                    "Cannot finish the coverage report after interruption. Check the output reader"
                        .into(),
                );
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

pub(super) fn publish(
    snapshot: &Snapshot,
    cli: &Options,
    running: Arc<AtomicBool>,
) -> Result<u8, String> {
    let metrics = Exporter::bind(cli.coverage.metrics)?;
    let queue = Arc::new(Mailbox::default());
    let writer = Arc::clone(&queue);
    let flag = Arc::clone(&running);
    let json = cli.json;
    let (send, done) = mpsc::channel();
    std::thread::Builder::new()
        .name("opentp-stdout".into())
        .spawn(move || {
            let result = writer.drain(json);
            if result.is_err() {
                writer.close();
                flag.store(false, Ordering::Relaxed);
            }
            let _ = send.send(result);
        })
        .map_err(|_| "Cannot start coverage writer")?;
    let result = observe(snapshot, cli, running.clone(), metrics, &mut |value| {
        queue
            .slot
            .lock()
            .unwrap()
            .replace(value, cli.coverage.follow)?;
        queue.ready.notify_one();
        Ok(())
    });
    queue.close();
    finish(done, &running, Duration::from_secs(5))?;
    let status = result?;
    // SIGINT can also arrive after the scan, while stdout is draining.
    Ok(if running.load(Ordering::Relaxed) {
        status
    } else {
        130
    })
}

#[test]
fn interruption_allows_a_final_flush_but_cannot_wait_on_a_stalled_pipe_forever() {
    let stopped = AtomicBool::new(false);
    let (send, done) = mpsc::channel();
    send.send(Ok(())).unwrap();
    finish(done, &stopped, Duration::ZERO).unwrap();
    let (_blocked, done) = mpsc::channel();
    let err = finish(done, &stopped, Duration::ZERO).unwrap_err();
    assert!(err.contains("coverage report"));
    let (send, done) = mpsc::channel();
    send.send(Err("short write".to_owned())).unwrap();
    assert_eq!(
        finish(done, &stopped, Duration::ZERO).unwrap_err(),
        "short write"
    );
}

#[test]
fn the_terminal_snapshot_replaces_all_pending_progress() {
    let mut slot = Slot::default();
    for i in 0..100 {
        slot.replace(serde_json::json!({"run":{"sequence":i}}), true)
            .unwrap();
    }
    assert_eq!(
        slot.pending.take().unwrap()["run"],
        serde_json::json!({"sequence":99,"coalesced":99})
    );
    slot.closed = true;
    assert!(slot.replace(Value::Null, true).is_err());
}
