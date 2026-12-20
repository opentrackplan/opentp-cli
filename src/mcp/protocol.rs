//! Newline-delimited JSON-RPC on stdio. The 2025 sessions use initialize.
//! The newer stateless protocol supplies its version and capabilities per call.
use super::{Groups, MAX_BYTES, Store, catalog};
use crate::{
    VERSION,
    diagnostics::Log,
    model::{kind, text},
};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

const MAX_FRAME: usize = 8 * 1024 * 1024;

const REVISION: &str = "2026-07-28";
const LATEST_SESSION: &str = "2025-11-25";
const PROTOCOL: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const SUMMARY: &str = "opentp://plan/summary";
const EVENTS: &str = "opentp://events/";

fn implementation() -> Value {
    json!({"name":"opentp","title":"OpenTrackPlan","version":VERSION})
}
fn error(code: i32, message: impl AsRef<str>) -> Value {
    json!({"code":code,"message":message.as_ref()})
}
fn tool_error(message: impl AsRef<str>) -> Value {
    json!({"content":[{"type":"text","text":message.as_ref()}],"isError":true})
}
fn encoded(result: &Value) -> Result<String, String> {
    let s = crate::model::numbers::encode(result, true);
    if s.len() > MAX_BYTES {
        return Err(format!(
            "The response is {} KB, more than the {} KB limit for one response. Narrow the request by target, version, keys or a lower limit.",
            s.len().div_ceil(1024),
            MAX_BYTES / 1024
        ));
    }
    Ok(s)
}
fn decode(s: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(s.len());
    let mut it = s.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hi = (it.next()? as char).to_digit(16)?;
            let lo = (it.next()? as char).to_digit(16)?;
            bytes.push((hi * 16 + lo) as u8)
        } else {
            bytes.push(b)
        }
    }
    String::from_utf8(bytes).ok()
}
fn envelope(meta: &Value) -> Result<bool, Value> {
    let Some(ver) = meta.get(PROTOCOL) else {
        return Ok(false);
    };
    if ver != REVISION {
        return Err(
            json!({"code":-32022,"message":format!("Unsupported protocol version: {}",text(ver)),"data":{"supported":[REVISION],"requested":ver}}),
        );
    }
    let invalid = |key: &str, problem: &str| json!({"code":-32602,"message":format!("Invalid _meta envelope for protocol revision {REVISION}: {key}: {problem}"),"data":{"envelope":{"key":key,"problem":problem}}});
    if meta.get(CAPABILITIES).is_none() {
        return Err(invalid(CAPABILITIES, "missing"));
    }
    for key in [CAPABILITIES, CLIENT] {
        if let Some(value) = meta.get(key)
            && !value.is_object()
        {
            return Err(invalid(
                key,
                &format!("Invalid input: expected object, received {}", kind(value)),
            ));
        }
    }
    if let Some(client) = meta.get(CLIENT) {
        for key in ["name", "version"] {
            if !client[key].is_string() {
                return Err(invalid(
                    &format!("{CLIENT}.{key}"),
                    &format!(
                        "Invalid input: expected string, received {}",
                        client.get(key).map_or("undefined", kind)
                    ),
                ));
            }
        }
    }
    Ok(true)
}
fn invalid(name: &str, expected: &str, value: Option<&Value>) -> Value {
    json!({"expected":expected,"code":"invalid_type","path":["params",name],"message":format!("Invalid input: expected {expected}, received {}",value.map_or("undefined",kind))})
}
fn invalid_json(errors: Vec<Value>) -> String {
    serde_json::to_string_pretty(&errors).expect("JSON data")
}
fn initialize(groups: Groups, params: &Value) -> Result<Value, Value> {
    let mut errors = vec![];
    for (name, expected) in [
        ("protocolVersion", "string"),
        ("capabilities", "object"),
        ("clientInfo", "object"),
    ] {
        if kind(&params[name]) != expected {
            errors.push(invalid(name, expected, params.get(name)))
        }
    }
    if !errors.is_empty() {
        return Err(error(-32603, invalid_json(errors)));
    }
    let version = match text(&params["protocolVersion"]) {
        v @ ("2024-10-07" | "2024-11-05" | "2025-03-26" | "2025-06-18") => v,
        _ => LATEST_SESSION,
    };
    Ok(
        json!({"protocolVersion":version,"capabilities":groups.capabilities(),"serverInfo":implementation(),"instructions":groups.instructions()}),
    )
}

pub struct Server {
    store: Store,
    groups: Groups,
    december: bool,
    tools: Vec<Value>,
}
const REFRESH: &str = "The plan profile changed. Refresh tools/list or restart the MCP session.";
impl Server {
    pub fn new(store: Store, groups: Groups) -> Self {
        let december = store
            .installed()
            .is_some_and(|s| s.plan.profile() == crate::Spec::December);
        Self {
            store,
            groups,
            december,
            tools: groups.tools_for(december),
        }
    }
    fn call(&mut self, params: &Value) -> Result<Value, Value> {
        let mut errors = vec![];
        if !params["name"].is_string() {
            errors.push(invalid("name", "string", params.get("name")))
        }
        if let Some(args) = params.get("arguments")
            && !args.is_object()
        {
            errors.push(invalid("arguments", "record", Some(args)))
        }
        if !errors.is_empty() {
            return Err(error(
                -32602,
                format!("Invalid tools/call request: {}", invalid_json(errors)),
            ));
        }
        let name = text(&params["name"]);
        let Some(tool) = self.tools.iter().find(|t| t["name"] == name) else {
            return Err(error(-32602, format!("Tool {name} not found")));
        };
        let mut args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut invoke = || -> Result<Value, String> {
            catalog::validate(tool, &mut args)?;
            let snapshot = self.store.current()?;
            if self.groups.describe
                && self.december != (snapshot.plan.profile() == crate::Spec::December)
            {
                return Err(REFRESH.into());
            }
            let mut data = snapshot.call(self.groups, name, &args)?;
            let content = if name == "generate" {
                data.as_object_mut()
                    .and_then(|d| d.shift_remove("output"))
                    .unwrap_or_default()
            } else {
                Value::String(encoded(&data)?)
            };
            Ok(
                json!({"content":[{"type":"text","text":content}],"structuredContent":data,"_meta":{"opentp.dev/planRevision":snapshot.revision}}),
            )
        };
        Ok(invoke().unwrap_or_else(tool_error))
    }
    fn resource(&mut self, params: &Value) -> Result<Value, Value> {
        let Some(uri) = params["uri"].as_str() else {
            return Err(error(
                -32603,
                invalid_json(vec![invalid("uri", "string", params.get("uri"))]),
            ));
        };
        let missing = |message: String| json!({"code":-32602,"message":message,"data":{"uri":uri}});
        let (tool, args) = if uri == SUMMARY {
            ("describe_plan", json!({}))
        } else if let Some(key) = uri
            .strip_prefix(EVENTS)
            .filter(|k| !k.is_empty() && !k.contains('/'))
        {
            let key = decode(key).ok_or_else(|| missing("URI error".into()))?;
            ("get_event", json!({"key":key}))
        } else {
            return Err(missing(format!("Resource not found: {uri}")));
        };
        let plan = self.store.current().map_err(|e| error(-32603, e))?;
        if self.december != (plan.plan.profile() == crate::Spec::December) {
            return Err(error(-32603, REFRESH));
        }
        let data = plan.call(self.groups, tool, &args).map_err(missing)?;
        let text = encoded(&data).map_err(|e| error(-32603, e))?;
        Ok(
            json!({"contents":[{"uri":uri,"text":text}],"_meta":{"opentp.dev/planRevision":plan.revision}}),
        )
    }
    fn dispatch(&mut self, method: &str, params: &Value) -> Result<Value, Value> {
        let modern = envelope(&params["_meta"])?;
        let g = self.groups;
        let mut value = match method {
            "initialize" if !modern => initialize(g, params)?,
            "ping" if !modern => json!({}),
            "server/discover" if modern => {
                json!({"supportedVersions":[REVISION],"capabilities":g.capabilities(),"instructions":g.instructions()})
            }
            "tools/list" => {
                // Discovery stays available during a load error. No call can
                // read plan data until the store installs a valid snapshot.
                if let Ok(s) = self.store.current() {
                    self.december = s.plan.profile() == crate::Spec::December;
                    self.tools = g.tools_for(self.december);
                }
                json!({"tools":self.tools})
            }
            "tools/call" => self.call(params)?,
            "resources/list" if g.describe => {
                json!({"resources":[{"uri":SUMMARY,"name":"plan-summary","title":"Tracking plan summary","description":"The same as describe_plan","mimeType":"application/json"}]})
            }
            "resources/templates/list" if g.describe => {
                json!({"resourceTemplates":[{"name":"event","uriTemplate":"opentp://events/{key}","title":"Event","description":"The same as get_event for one key","mimeType":"application/json"}]})
            }
            "resources/read" if g.describe => self.resource(params)?,
            _ => return Err(error(-32601, "Method not found")),
        };
        if modern {
            value["resultType"] = "complete".into();
            if method != "tools/call" {
                value["ttlMs"] = 0.into();
                value["cacheScope"] = "private".into();
            }
            value["_meta"]["io.modelcontextprotocol/serverInfo"] = implementation();
        }
        Ok(value)
    }
    pub fn respond(&mut self, message: &Value) -> Option<Value> {
        let id = message.get("id")?;
        if message["jsonrpc"] != "2.0"
            || !message["method"].is_string()
            || !(id.is_string() || id.is_number())
        {
            return None;
        }
        Some(
            match self.dispatch(text(&message["method"]), &message["params"]) {
                Ok(result) => json!({"result":result,"jsonrpc":"2.0","id":id}),
                Err(err) => json!({"jsonrpc":"2.0","id":id,"error":err}),
            },
        )
    }
    pub fn serve(&mut self, input: impl BufRead, output: impl Write, log: Log) -> io::Result<()> {
        self.serve_with_disconnect(input, output, log, |_| false)
    }

    // Only the stdio transport recognizes a closed response pipe. Input errors
    // and errors from arbitrary library writers must still reach the caller.
    pub(super) fn serve_with_disconnect(
        &mut self,
        mut input: impl BufRead,
        mut output: impl Write,
        log: Log,
        disconnected: impl Fn(&io::Error) -> bool,
    ) -> io::Result<()> {
        let mut buf = vec![];
        loop {
            buf.clear();
            if input
                .by_ref()
                .take((MAX_FRAME + 1) as u64)
                .read_until(b'\n', &mut buf)?
                == 0
            {
                break;
            }
            if buf.len() > MAX_FRAME {
                if buf.last() != Some(&b'\n') {
                    input.skip_until(b'\n')?;
                }
                log.error("MCP frame exceeds 8 MiB. Send a smaller request or review the full batch with the CLI.");
                continue;
            }
            if buf.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let message = match serde_json::from_slice(&buf) {
                Ok(msg) => msg,
                Err(e) => {
                    log.error(format!(
                        "MCP transport error error={}",
                        json!(e.to_string())
                    ));
                    continue;
                }
            };
            if let Some(reply) = self.respond(&message)
                && let Err(error) = write_reply(&mut output, &reply)
            {
                if disconnected(&error) {
                    break;
                }
                return Err(error);
            }
        }
        Ok(())
    }
}

fn write_reply(output: &mut impl Write, reply: &Value) -> io::Result<()> {
    crate::model::numbers::write(&mut *output, reply, false)?;
    output.write_all(b"\n")?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::closed_pipe;
    use std::io::{BufReader, ErrorKind};

    struct Failure(ErrorKind);

    impl Read for Failure {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(self.0.into())
        }
    }

    impl Write for Failure {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(self.0.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    const PING: &[u8] = b"{\"jsonrpc\":\"2.0\",\"method\":\"ping\",\"id\":1}\n";

    #[test]
    fn stdio_stops_on_a_disconnected_reply_without_reading_the_next_request() {
        let mut server = Server::new(Store::new(&Default::default()), Groups::all());
        let requests = PING.repeat(2);
        let mut input = &requests[..];
        let output = io::BufWriter::new(Failure(ErrorKind::BrokenPipe));
        server
            .serve_with_disconnect(&mut input, output, Log::default(), closed_pipe)
            .unwrap();
        assert_eq!(input, PING);
    }

    #[test]
    fn input_errors_and_other_output_errors_propagate() {
        let mut server = Server::new(Store::new(&Default::default()), Groups::all());
        let log = Log::default();
        let input = BufReader::new(Failure(ErrorKind::BrokenPipe));
        let error = server
            .serve_with_disconnect(input, io::sink(), log, closed_pipe)
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::BrokenPipe);
        for kind in [
            ErrorKind::StorageFull,
            ErrorKind::PermissionDenied,
            ErrorKind::WriteZero,
        ] {
            let error = server
                .serve_with_disconnect(PING, Failure(kind), log, closed_pipe)
                .unwrap_err();
            assert_eq!(error.kind(), kind);
        }
        let error = server
            .serve(PING, Failure(ErrorKind::BrokenPipe), log)
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::BrokenPipe);
    }
}
