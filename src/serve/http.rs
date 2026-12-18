use super::{api, bundle, coverage::Monitor};
use crate::{matching::input::MAX_BYTES, model::numbers, snapshot::Store};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::HashMap,
    io::{self, Read, Write},
    net::TcpStream,
    sync::Mutex,
    time::{Duration, Instant},
};
const HEADERS: usize = 16 * 1024;
type Failure = (u16, &'static str);
const BAD: Failure = (400, "Invalid request");
const FORBIDDEN: Failure = (403, "This service only accepts same-origin local requests");
pub(super) type Query = HashMap<String, String>;
pub(super) type Result<T> = std::result::Result<T, Failure>;

struct Response {
    status: u16,
    mime: &'static str,
    bytes: Cow<'static, [u8]>,
}
impl Response {
    fn json(status: u16, v: Value) -> Self {
        Self {
            status,
            mime: "application/json; charset=utf-8",
            bytes: Cow::Owned(numbers::encode(&v, false).into_bytes()),
        }
    }
}
pub(super) fn handle(
    mut socket: TcpStream,
    host: &str,
    state: &Mutex<Store>,
    monitor: Option<&Monitor>,
) -> io::Result<()> {
    // BSD sockets can inherit O_NONBLOCK from the listener. Each client
    // has its own worker, so wait for fragmented requests up to the timeout.
    socket.set_nonblocking(false)?;
    let timeout = Duration::from_secs(5);
    socket.set_read_timeout(Some(timeout))?;
    socket.set_write_timeout(Some(timeout))?;
    // A browser can open a speculative connection without ever sending
    // a request. Close an idle socket silently instead of sending a 400
    // that a later navigation could mistake for its own response.
    if socket.peek(&mut [0u8; 1])? == 0 {
        return Ok(());
    }
    let res = read(&mut socket, host, state, monitor)
        .unwrap_or_else(|(status, message)| Response::json(status, json!({"error":message})));
    let reason = match res.status {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        503 => "Unavailable",
        _ => "Bad Request",
    };
    write!(
        socket,
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nCross-Origin-Resource-Policy: same-origin\r\nContent-Security-Policy: default-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'; object-src 'none'; img-src 'self' data:\r\n\r\n",
        res.status,
        res.mime,
        res.bytes.len()
    )?;
    socket.write_all(&res.bytes)
}
fn decode(s: &str) -> Result<String> {
    let mut bytes = Vec::new();
    let mut it = s.bytes();
    while let Some(c) = it.next() {
        bytes.push(match c {
            b'+' => b' ',
            b'%' => {
                let mut digit = || it.next().and_then(|b| (b as char).to_digit(16)).ok_or(BAD);
                (digit()? * 16 + digit()?) as u8
            }
            _ => c,
        });
    }
    String::from_utf8(bytes).map_err(|_| BAD)
}
fn query(q: &str) -> Result<Query> {
    let mut output = Query::new();
    for entry in q.split('&').filter(|s| !s.is_empty()) {
        let (key, value) = entry.split_once('=').ok_or(BAD)?;
        if output.insert(decode(key)?, decode(value)?).is_some() {
            return Err(BAD);
        }
    }
    Ok(output)
}
fn read(
    stream: &mut TcpStream,
    host: &str,
    state: &Mutex<Store>,
    monitor: Option<&Monitor>,
) -> Result<Response> {
    let start = Instant::now();
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    let end = loop {
        if bytes.len() >= HEADERS || start.elapsed() > Duration::from_secs(5) {
            return Err(BAD);
        }
        let n = stream.read(&mut buf).map_err(|_| BAD)?;
        if n == 0 {
            return Err(BAD);
        }
        let offset = bytes.len().saturating_sub(3);
        bytes.extend_from_slice(&buf[..n]);
        if let Some(i) = bytes[offset..].windows(4).position(|w| w == b"\r\n\r\n") {
            break offset + i + 4;
        }
    };
    if end > HEADERS {
        return Err(BAD);
    }
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut headers);
    if !req.parse(&bytes[..end]).map_err(|_| BAD)?.is_complete() {
        return Err(BAD);
    }
    let header = |name: &str| -> Result<Option<&str>> {
        let mut matches = req
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(name));
        let first = matches
            .next()
            .map(|h| std::str::from_utf8(h.value).map_err(|_| BAD))
            .transpose()?;
        if matches.next().is_some() {
            return Err(BAD);
        }
        Ok(first)
    };
    let origin = header("origin")?;
    let expected = format!("http://{host}");
    if header("host")? != Some(host)
        || origin.is_some_and(|s| s != expected)
        || header("sec-fetch-site")?.is_some_and(|v| !matches!(v, "same-origin" | "none"))
    {
        return Err(FORBIDDEN);
    }
    if header("transfer-encoding")?.is_some()
        || header("content-encoding")?.is_some()
        || header("expect")?.is_some()
    {
        return Err(BAD);
    }
    let raw = req.path.ok_or(BAD)?;
    let (path, q) = raw.split_once('?').unwrap_or((raw, ""));
    let length = header("content-length")?
        .unwrap_or("0")
        .parse::<usize>()
        .map_err(|_| BAD)?;
    if length > MAX_BYTES {
        return Err((413, "Request exceeds 1 MiB"));
    }
    if path == "/api/match" {
        if req.method != Some("POST") {
            return Err((405, "Use POST"));
        }
        if origin != Some(expected.as_str()) {
            return Err(FORBIDDEN);
        }
        if !header("content-type")?.is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap()
                .trim()
                .eq_ignore_ascii_case("application/json")
        }) {
            return Err((415, "Use application/json"));
        }
    } else {
        if req.method != Some("GET") {
            return Err((405, "Use GET"));
        }
        if length > 0 {
            return Err(BAD);
        }
        if !path.starts_with("/api/") {
            let name = if path == "/" { "/index.html" } else { path };
            let &(_, mime, asset) = bundle::ASSETS
                .iter()
                .find(|(p, _, _)| *p == name)
                .ok_or((404, "Not found"))?;
            return Ok(Response {
                status: 200,
                mime,
                bytes: Cow::Borrowed(asset),
            });
        }
    }
    let q = query(q)?;
    let mut body = bytes[end..].to_vec();
    if body.len() > length {
        return Err(BAD);
    }
    while body.len() < length {
        if start.elapsed() > Duration::from_secs(6) {
            return Err(BAD);
        }
        let take = buf.len().min(length - body.len());
        let n = stream.read(&mut buf[..take]).map_err(|_| BAD)?;
        if n == 0 {
            return Err(BAD);
        }
        body.extend_from_slice(&buf[..n]);
    }
    let mut store = state.lock().map_err(|_| (503, "Plan unavailable"))?;
    let (status, result) = api::request(&mut store, path, &q, &body, monitor)?;
    drop(store);
    Ok(Response::json(status, result))
}
