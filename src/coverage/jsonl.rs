//! Bound input independently of line length and reader speed. Idle and
//! partial lines still allow the reporting clock and cancellation to run.
use super::{End, Session, Timestamp, aggregate::Record, now, workers::Workers};
use crate::matching::input::MAX_BYTES;
use same_file::Handle;
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

const CHUNK: usize = 64 * 1024;
const IDLE: Duration = Duration::from_millis(100);
const READ_ERROR: &str = "Cannot read coverage JSONL input";
const CHANGED: &str =
    "Followed JSONL file was replaced, truncated or removed. Restart coverage with a stable input";

enum Input {
    Stdin(Receiver<io::Result<Vec<u8>>>),
    File {
        handle: Handle,
        follow: Option<PathBuf>,
        offset: u64,
        checked: Instant,
    },
}
enum Readout {
    Data,
    Idle,
    Eof,
}

impl Input {
    fn open(path: &Path, follow: bool) -> Result<Self, String> {
        if path != Path::new("-") {
            if !path.is_file() {
                return Err(
                    "Supply a regular JSONL file or pipe processed hits to 'opentp coverage -'"
                        .into(),
                );
            }
            return Ok(Self::File {
                handle: std::fs::File::open(path)
                    .and_then(Handle::from_file)
                    .map_err(|_| "Cannot open coverage JSONL file")?,
                follow: follow.then(|| path.to_owned()),
                offset: 0,
                checked: Instant::now(),
            });
        }
        // A blocked stdin read can outlive Ctrl+C or a plan reload. The
        // detached reader never borrows the plan and owns no report state.
        let (send, chunks) = mpsc::sync_channel(2);
        thread::Builder::new()
            .name("opentp-stdin".into())
            .spawn(move || {
                let mut reader = io::stdin().lock();
                loop {
                    let mut data = vec![0; CHUNK];
                    match reader.read(&mut data) {
                        Ok(n) => {
                            data.truncate(n);
                            if send.send(Ok(data)).is_err() || n == 0 {
                                break;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            let _ = send.send(Err(e));
                            break;
                        }
                    }
                }
            })
            .map_err(|_| "Cannot start coverage stdin reader")?;
        Ok(Self::Stdin(chunks))
    }

    fn next(&mut self, data: &mut Vec<u8>) -> Result<Readout, String> {
        match self {
            Self::Stdin(chunks) => match chunks.recv_timeout(IDLE) {
                Ok(Ok(chunk)) if chunk.is_empty() => Ok(Readout::Eof),
                Ok(Ok(chunk)) => {
                    *data = chunk;
                    Ok(Readout::Data)
                }
                Err(RecvTimeoutError::Timeout) => Ok(Readout::Idle),
                _ => Err(READ_ERROR.into()),
            },
            Self::File {
                handle,
                follow,
                offset,
                checked,
            } => {
                if let Some(path) = follow
                    && checked.elapsed() >= IDLE
                {
                    let current = Handle::from_path(path).map_err(|_| CHANGED)?;
                    if *handle != current
                        || current.as_file().metadata().map_err(|_| READ_ERROR)?.len() < *offset
                    {
                        return Err(CHANGED.into());
                    }
                    *checked = Instant::now();
                }
                data.resize(CHUNK, 0);
                let n = match handle.as_file_mut().read(data) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(Readout::Idle),
                    result => result.map_err(|_| READ_ERROR)?,
                };
                if n == 0 {
                    if follow.is_none() {
                        return Ok(Readout::Eof);
                    }
                    thread::sleep(IDLE);
                    return Ok(Readout::Idle);
                }
                *offset += n as u64;
                data.truncate(n);
                Ok(Readout::Data)
            }
        }
    }
}

#[derive(Default)]
struct Lines {
    pending: Vec<u8>,
    oversized: bool,
    nonblank: bool,
    admitted: u64,
}

impl Lines {
    fn extend(&mut self, part: &[u8]) {
        self.nonblank |= part.iter().any(|b| !b.is_ascii_whitespace());
        // Reserve one byte for a possible CR at the end of a full-size row.
        self.oversized |= self.pending.len() + part.len() > MAX_BYTES + 1;
        if !self.oversized {
            self.pending.extend_from_slice(part);
        }
    }

    fn finish(
        &mut self,
        tail: &[u8],
        lf: bool,
        at: Timestamp,
        session: &mut Session<'_>,
        pool: &mut Workers,
    ) -> Result<bool, String> {
        let line = if self.pending.is_empty() && !self.oversized {
            self.nonblank = tail.iter().any(|b| !b.is_ascii_whitespace());
            tail
        } else {
            self.extend(tail);
            self.pending.as_slice()
        };
        let row = if lf {
            line.strip_suffix(b"\r").unwrap_or(line)
        } else {
            line
        };
        let record = if !self.nonblank {
            None
        } else if self.oversized || row.len() > MAX_BYTES {
            Some(Record::Oversize)
        } else {
            Some(Record::Bytes(row))
        };
        self.admitted += u64::from(record.is_some());
        pool.push(session, record, at)?;
        self.pending.clear();
        self.oversized = false;
        self.nonblank = false;
        Ok(session.request.options.limit == Some(self.admitted))
    }
}

fn read(input: &mut Input, session: &mut Session<'_>, pool: &mut Workers) -> Result<End, String> {
    let mut data = Vec::new();
    let mut lines = Lines::default();
    while session.active() {
        if session.report_due() {
            pool.flush(session)?;
            session.emit(End::Running)?;
        }
        let next = match input.next(&mut data) {
            Ok(next) => next,
            Err(error) => {
                // Commit the admitted prefix on an input error. A classifier
                // failure instead stops the reducer at that specific batch.
                pool.flush(session)?;
                return Err(error);
            }
        };
        if !session.active() {
            return Ok(End::Interrupted);
        }
        match next {
            Readout::Eof => {
                if (lines.oversized || !lines.pending.is_empty())
                    && lines.finish(&[], false, now(), session, pool)?
                {
                    return Ok(End::Limit);
                }
                return Ok(End::Exhausted);
            }
            Readout::Idle => pool.flush(session)?,
            Readout::Data => {
                let at = now();
                let mut start = 0;
                for pos in memchr::memchr_iter(b'\n', &data) {
                    if lines.finish(&data[start..pos], true, at, session, pool)? {
                        return Ok(End::Limit);
                    }
                    start = pos + 1;
                }
                lines.extend(&data[start..]);
            }
        }
    }
    Ok(End::Interrupted)
}

pub(super) fn run(session: &mut Session<'_>) -> Result<End, String> {
    let mut input = Input::open(&session.request.file, session.request.options.follow)?;
    let plan = session.plan.clone();
    let routing = session.request.routing.clone();
    thread::scope(|scope| {
        let mut pool = Workers::spawn(scope, &plan, &routing, session.request.workers)?;
        if session.request.options.follow {
            session.emit(End::Running)?;
        }
        let end = read(&mut input, session, &mut pool)?;
        pool.flush(session)?;
        Ok(end)
    })
}
