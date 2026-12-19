//! End-to-end contracts for local agent workflows on synthetic plans.
use opentp::{
    cli::{Command, Options},
    diagnostics::Log,
    mcp::{Groups, Store},
};
use serde_json::{Value, json};
use std::{fs, path::Path, process};

const ROOT: &str = r#"opentp: 2026-11
info: { title: Shop, version: "1" }
spec:
  paths:
    events: { root: /events, template: "{area}/{event}.yaml" }
  events:
    taxonomy:
      area: { title: Area, type: string, required: true }
      event: { title: Event, type: string, required: true }
    payload:
      targets: { all: [web] }
      schema:
        code: { type: string }
"#;
const SETTINGS: &str = "opentp: 2026-11\nkeygen: { template: '{area}::{event}' }\n";
const PROFILES: [&str; 2] = ["2026-11", "2026-09"];

fn fixture(version: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("events")).unwrap();
    fs::write(
        dir.path().join("opentp.yaml"),
        ROOT.replace("2026-11", version),
    )
    .unwrap();
    fs::write(
        dir.path().join("opentp.cli.yaml"),
        SETTINGS.replace("2026-11", version),
    )
    .unwrap();
    dir
}

fn start(root: &Path) -> (Store, Groups) {
    Store::start(
        &Options {
            command: Command::Mcp,
            root: root.into(),
            ..Default::default()
        },
        Log::new("fatal", false).unwrap(),
    )
    .unwrap()
}

fn run(root: &Path, args: &[&str], code: i32) -> process::Output {
    let mut cmd = process::Command::new(env!("CARGO_BIN_EXE_opentp"));
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("OPENTP_")
        {
            cmd.env_remove(name);
        }
    }
    let out = cmd
        .env("OPENTP_CACHE_DIR", root.join("test-cache"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
    out
}

fn report(root: &Path, args: &[&str], code: i32) -> Value {
    let out = run(root, &[args, &["--json"]].concat(), code);
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
}

fn event(version: &str, key: &str, value: &str) -> String {
    format!(
        "opentp: {version}\nevent:\n  key: cart::{key}\n  taxonomy: {{}}\n  payload:\n    schema:\n      code: {{ value: {value} }}\n"
    )
}

fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut pending = vec![root.to_owned()];
    let mut files = vec![];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = opentp::config::files::slash(path.strip_prefix(root).unwrap());
            if path.is_symlink() {
                files.push((
                    name,
                    fs::read_link(path)
                        .unwrap()
                        .as_os_str()
                        .as_encoded_bytes()
                        .to_vec(),
                ));
            } else if path.is_dir() {
                files.push((format!("{name}/"), vec![]));
                pending.push(path);
            } else {
                files.push((name, fs::read(path).unwrap()));
            }
        }
    }
    files.sort();
    files
}

fn request(server: &mut opentp::mcp::Server, method: &str, params: Value) -> Value {
    let input = json!({"jsonrpc":"2.0","id":"fixture","method":method,"params":params}).to_string();
    let mut out = vec![];
    server
        .serve(
            input.as_bytes(),
            &mut out,
            Log::new("fatal", false).unwrap(),
        )
        .unwrap();
    let reply: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(reply["id"], "fixture");
    reply
}
fn tool(server: &mut opentp::mcp::Server, name: &str, args: Value) -> Value {
    let result =
        request(server, "tools/call", json!({"name":name,"arguments":args}))["result"].clone();
    assert_ne!(result["isError"], true, "{result}");
    let encoded = result["content"][0]["text"].as_str().unwrap();
    assert!(encoded.len() <= opentp::mcp::MAX_BYTES);
    let parsed: Value = serde_json::from_str(encoded).unwrap();
    assert_eq!(parsed, result["structuredContent"]);
    assert_eq!(
        result["_meta"]["opentp.dev/planRevision"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    parsed
}
#[path = "agents/batch.rs"]
mod batch;
#[path = "agents/drafts.rs"]
mod drafts;
#[path = "agents/init.rs"]
mod init;
#[path = "agents/offline.rs"]
mod offline;
#[path = "agents/protocol.rs"]
mod protocol;
