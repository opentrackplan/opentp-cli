//! Single-threaded WebAssembly interface. The host can only fill a buffer
//! reserved by Rust. No API accepts a pointer, a capacity or a deallocator.
use super::{Engine, MAX_HIT, MAX_PLAN, MAX_QUERY, MAX_REPLY, VERSION};
use serde_json::{Value, json};
use std::cell::RefCell;

enum Request {
    Load,
    Search,
    Match,
}

#[derive(Default)]
struct State {
    engine: Option<Engine>,
    pending: Option<Request>,
    buffer: Vec<u8>,
}

impl State {
    fn run(&mut self, index: u32, current: u32) -> Result<Value, String> {
        let Some(req) = self.pending.take() else {
            return Err("No pending request".into());
        };
        if current > 1 || (!matches!(req, Request::Match) && (index != 0 || current != 0)) {
            return Err("Invalid reference options".into());
        }
        let bytes = &self.buffer;
        if matches!(req, Request::Load) {
            let engine = Engine::load(bytes)?;
            let info = json!({"cli":VERSION,"format":super::FORMAT,"targets":engine.targets()});
            self.engine = Some(engine);
            return Ok(info);
        }
        let engine = self.engine.as_ref().ok_or("Reference unavailable")?;
        if matches!(req, Request::Search) {
            return engine.search(bytes).map_err(String::from);
        }
        let targets = engine.targets();
        let target = targets.get(index as usize).ok_or("Unknown target")?;
        engine.evaluate(target, current == 1, bytes)
    }
}

thread_local! {
    static STATE:RefCell<State>=RefCell::new(State::default());
}

/// The host must reacquire the memory view after every call, even if a
/// previously returned offset happens to be the same.
#[unsafe(no_mangle)]
pub extern "C" fn reserve(kind: u32, len: u32) -> u32 {
    STATE.with_borrow_mut(|s| {
        s.pending = None;
        s.buffer.clear();
        if kind == 0 {
            s.engine = None;
        }
        let len = len as usize;
        let req = match kind {
            0 if (1..=MAX_PLAN).contains(&len) => Request::Load,
            1 if len <= MAX_QUERY => Request::Search,
            2 if len <= MAX_HIT => Request::Match,
            _ => return 0,
        };
        if s.buffer.try_reserve_exact(len).is_err() {
            return 0;
        }
        s.buffer.resize(len, 0);
        s.pending = Some(req);
        s.buffer.as_mut_ptr() as u32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn respond(target: u32, current: u32) -> u32 {
    STATE.with_borrow_mut(|s| {
        let result = s
            .run(target, current)
            .unwrap_or_else(|msg| json!({"error":msg}));
        s.buffer.clear();
        if serde_json::to_writer(&mut s.buffer, &result).is_err() || s.buffer.len() > MAX_REPLY {
            s.buffer.clear();
            s.buffer
                .extend_from_slice(br#"{"error":"Reference response too large"}"#);
        }
        s.buffer.as_ptr() as u32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn reply_len() -> u32 {
    STATE.with_borrow(|s| {
        if s.pending.is_some() {
            0
        } else {
            s.buffer.len() as u32
        }
    })
}
