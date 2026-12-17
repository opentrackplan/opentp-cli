//! Public, standalone fixtures for command and packaged service tests.
use opentp::model::{array, entries, text};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::LazyLock,
};

pub static CORPUS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/spec-2026-11.json")).unwrap());
pub fn case(id: &str) -> &'static Value {
    array(&CORPUS["cases"])
        .iter()
        .find(|r| r["id"] == id)
        .unwrap()
}
pub fn fixture(id: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, doc) in entries(&case(id)["files"]) {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            if doc.is_string() {
                text(doc).to_owned()
            } else {
                doc.to_string()
            },
        )
        .unwrap();
    }
    dir
}
pub fn command(root: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_opentp"));
    for key in [
        "OPENTP_ROOT",
        "OPENTP_LOG_LEVEL",
        "OPENTP_ALLOW_PLUGINS",
        "OPENTP_PLUGIN_RUNTIME",
    ] {
        c.env_remove(key);
    }
    c.current_dir(root);
    c
}
pub fn invoke(root: &Path, args: &[&str], input: &[u8], code: i32) -> (String, String) {
    let mut child = command(root)
        .args(args)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    if let Err(e) = child.stdin.take().unwrap().write_all(input) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe);
    }
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{args:?}\n{stdout}\n{stderr}"
    );
    if code == 2 {
        assert!(stdout.is_empty() && !stderr.is_empty(), "{args:?}");
    }
    (stdout, stderr)
}
pub fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let (out, _) = invoke(root, args, &[], code);
    serde_json::from_str(&out).unwrap()
}
