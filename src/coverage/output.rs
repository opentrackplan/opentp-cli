//! Only one replaceable snapshot may wait behind a slow stdout writer.
//! Neither broker progress nor the durable cursor depends on rendering.
use super::{observe, report};
use crate::{cli::Options, snapshot::Snapshot};
use serde_json::Value;
use std::{
    io::Write,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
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
    fn replace(&mut self, mut value: Value) -> Result<(), String> {
        if self.closed {
            return Err("Cannot write coverage report".into());
        }
        if self.pending.is_some() {
            self.coalesced += 1;
        }
        value["run"]["coalesced"] = self.coalesced.into();
        self.pending = Some(value);
        Ok(())
    }
}

pub(super) fn publish(
    snapshot: &Snapshot,
    cli: &Options,
    running: Arc<AtomicBool>,
) -> Result<u8, String> {
    if !cli.coverage.follow {
        return observe(snapshot, cli, running, &mut |value| write(value, cli.json));
    }
    let slot = Mutex::new(Slot::default());
    let ready = Condvar::new();
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            loop {
                let mut queue = ready
                    .wait_while(slot.lock().unwrap(), |s| s.pending.is_none() && !s.closed)
                    .unwrap();
                let Some(value) = queue.pending.take() else {
                    return Ok::<(), String>(());
                };
                drop(queue);
                if let Err(e) = write(value, cli.json) {
                    slot.lock().unwrap().closed = true;
                    running.store(false, Ordering::Relaxed);
                    return Err(e);
                }
            }
        });
        let result = observe(snapshot, cli, running.clone(), &mut |value| {
            slot.lock().unwrap().replace(value)?;
            ready.notify_one();
            Ok(())
        });
        slot.lock().unwrap().closed = true;
        ready.notify_one();
        writer.join().map_err(|_| "Coverage writer failed")??;
        result
    })
}

#[test]
fn the_terminal_snapshot_replaces_all_pending_progress() {
    let mut slot = Slot::default();
    for i in 0..100 {
        slot.replace(serde_json::json!({"run":{"sequence":i}}))
            .unwrap();
    }
    assert_eq!(
        slot.pending.take().unwrap()["run"],
        serde_json::json!({"sequence":99,"coalesced":99})
    );
    slot.closed = true;
    assert!(slot.replace(Value::Null).is_err());
}
