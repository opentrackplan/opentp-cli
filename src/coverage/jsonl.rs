//! One bounded byte frame per record. Drain through LF even on oversize.
use super::{End, Session, aggregate::Record, now};
use crate::matching::{input::MAX_BYTES, prepared::Facts};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::Duration,
};

pub(super) fn run(path: PathBuf, session: &mut Session<'_>) -> Result<End, String> {
    if path == Path::new("-") {
        return stream(
            BufReader::new(Pipe::start(session.running.clone())?),
            session,
            false,
        );
    }
    let file = File::open(path).map_err(|_| "Cannot open coverage JSONL input")?;
    stream(BufReader::new(file), session, false)
}

/// A blocking stdin read can outlive a SIGINT. Only the standalone command
/// uses this reader. Dropping it closes the bounded handoff immediately.
struct Pipe {
    chunks: mpsc::Receiver<io::Result<Vec<u8>>>,
    running: Arc<AtomicBool>,
    pending: io::Cursor<Vec<u8>>,
}
impl Pipe {
    fn start(running: Arc<AtomicBool>) -> Result<Self, String> {
        let (send, chunks) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("opentp-stdin".into())
            .spawn(move || {
                let mut reader = io::stdin().lock();
                loop {
                    let mut data = vec![0; 64 * 1024];
                    match reader.read(&mut data) {
                        Ok(0) => break,
                        Ok(n) => data.truncate(n),
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            let _ = send.send(Err(e));
                            break;
                        }
                    }
                    if send.send(Ok(data)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| "Cannot start coverage stdin reader")?;
        Ok(Self {
            chunks,
            running,
            pending: io::Cursor::default(),
        })
    }
}
impl Read for Pipe {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.running.load(Ordering::Relaxed) {
            let n = self.pending.read(out)?;
            if n > 0 || out.is_empty() {
                return Ok(n);
            }
            match self.chunks.recv_timeout(Duration::from_millis(100)) {
                Ok(data) => self.pending = io::Cursor::new(data?),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => continue,
            }
        }
        Ok(0)
    }
}

pub(super) fn stream(
    mut reader: impl BufRead,
    session: &mut Session<'_>,
    database: bool,
) -> Result<End, String> {
    let mut number = 0u64;
    let end = read_frames(&mut reader, session, database, &mut number);
    if !database {
        session.source_info["linesRead"] = number.into();
    }
    end
}

fn read_frames(
    reader: &mut impl BufRead,
    session: &mut Session<'_>,
    database: bool,
    number: &mut u64,
) -> Result<End, String> {
    let mut line = Vec::new();
    let mut facts = Facts::default();
    let mut whitespace = true;
    let mut oversized = false;
    loop {
        if !session.active() {
            return Ok(End::Interrupted);
        }
        let input = reader
            .fill_buf()
            .map_err(|_| "Coverage source read failed")?;
        if !session.active() {
            return Ok(End::Interrupted);
        }
        let eof = input.is_empty();
        let size = input
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(input.len());
        let complete = size < input.len();
        if eof && line.is_empty() && !oversized {
            return Ok(End::Exhausted);
        }
        whitespace &= input[..size].iter().all(u8::is_ascii_whitespace);
        if line.len() + size > MAX_BYTES + 1 {
            oversized = true;
        } else if !oversized {
            line.extend_from_slice(&input[..size]);
        }
        reader.consume(size + usize::from(complete));
        if !complete && !eof {
            continue;
        }
        *number += 1;
        if complete && line.last() == Some(&b'\r') {
            line.pop();
        }
        let stats = &mut session.state.totals;
        if whitespace && !database {
            stats.diagnostics.blank_lines += 1;
        } else {
            let record = if database {
                if !complete || oversized || line.len() > MAX_BYTES || !line.starts_with(b"{") {
                    return Err("Invalid or incomplete ClickHouse response".into());
                }
                if session.request.options.limit == Some(stats.traffic.records) {
                    return Err("ClickHouse returned more rows than requested".into());
                }
                Record::Projected(&line)
            } else if oversized || line.len() > MAX_BYTES {
                Record::Oversize
            } else {
                Record::Bytes(&line)
            };
            stats.record(
                &session.plan,
                &session.request.routing,
                &mut facts,
                record,
                now(),
            )?;
            if !database && session.request.options.limit == Some(stats.traffic.records) {
                return Ok(End::Limit);
            }
        }
        if session.interactive && number.is_multiple_of(2048) {
            session.progress()?;
        }
        line.clear();
        whitespace = true;
        oversized = false;
    }
}
