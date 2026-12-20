use serde::Serialize;
use std::io::{self, Write};

#[derive(Clone, Copy, Debug, Default)]
pub struct Log(u8);
impl Log {
    pub fn new(level: &str, verbose: bool) -> Result<Self, String> {
        let level = match level {
            "trace" => 0,
            "debug" => 1,
            "" | "info" => 2,
            "warn" => 3,
            "error" => 4,
            "fatal" => 5,
            v => {
                return Err(format!(
                    "Invalid OPENTP_LOG_LEVEL '{v}'. Expected one of: trace, debug, info, warn, error, fatal"
                ));
            }
        };
        Ok(Self(if verbose { 1 } else { level }))
    }
    pub fn debug(self, message: impl std::fmt::Display) {
        if self.0 <= 1 {
            eprintln!("⋯ {message}")
        }
    }
    pub fn info(self, message: impl std::fmt::Display) {
        if self.0 <= 2 {
            eprintln!("{message}")
        }
    }
    pub fn warn(self, message: impl std::fmt::Display) {
        if self.0 <= 3 {
            eprintln!("⚠ {message}")
        }
    }
    pub fn error(self, message: impl std::fmt::Display) {
        if self.0 <= 4 {
            eprintln!("✗ {message}")
        }
    }
}

/// A pipeline consumer can stop reading normally, for example after one line.
/// Windows named pipes and macOS socket pairs can report a disconnected peer
/// instead of a broken pipe. Only apply the socket exception to socket output.
pub(crate) fn closed_pipe(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        const ERROR_NO_DATA: i32 = 232;
        const ERROR_PIPE_NOT_CONNECTED: i32 = 233;
        if matches!(
            error.raw_os_error(),
            Some(ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED)
        ) {
            return true;
        }
    }
    #[cfg(target_os = "macos")]
    if disconnected_socket(error, io::stdout()) {
        return true;
    }
    error.kind() == io::ErrorKind::BrokenPipe
}

#[cfg(target_os = "macos")]
fn disconnected_socket(error: &io::Error, output: impl std::os::fd::AsFd) -> bool {
    use std::{fs::File, os::unix::fs::FileTypeExt};

    error.raw_os_error() == Some(libc::ENOTCONN)
        && output
            .as_fd()
            .try_clone_to_owned()
            .and_then(|fd| File::from(fd).metadata())
            .is_ok_and(|metadata| metadata.file_type().is_socket())
}

fn write_output(f: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> Result<(), String> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    match f(&mut out).and_then(|_| out.flush()) {
        Err(err) if !closed_pipe(&err) => Err(err.to_string()),
        _ => Ok(()),
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

pub fn stdout(text: &str) -> Result<(), String> {
    write_output(|w| w.write_all(text.as_bytes()))
}
pub fn report(value: &impl Serialize) -> Result<(), String> {
    write_output(|w| {
        crate::model::numbers::write(&mut *w, value, true)?;
        w.write_all(b"\n")
    })
}
#[cfg(test)]
mod tests {
    #[test]
    fn stdout_errors_propagate_except_for_closed_pipes() {
        use super::{closed_pipe, write_output};
        use std::io::{Error, ErrorKind};
        assert!(write_output(|_| Err(ErrorKind::BrokenPipe.into())).is_ok());
        for kind in [
            ErrorKind::PermissionDenied,
            ErrorKind::WriteZero,
            ErrorKind::StorageFull,
        ] {
            assert!(write_output(|_| Err(kind.into())).is_err());
        }
        for code in [232, 233] {
            assert_eq!(closed_pipe(&Error::from_raw_os_error(code)), cfg!(windows));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        assert!(!closed_pipe(&Error::from_raw_os_error(libc::ENOTCONN)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_disconnect_is_specific_to_socket_output() {
        use std::{io::Error, os::unix::net::UnixStream};

        let (writer, reader) = UnixStream::pair().unwrap();
        drop(reader);
        let disconnect = Error::from_raw_os_error(libc::ENOTCONN);
        assert!(super::disconnected_socket(&disconnect, &writer));
        let file = tempfile::tempfile().unwrap();
        assert!(!super::disconnected_socket(&disconnect, &file));
        let (_reader, pipe) = std::io::pipe().unwrap();
        assert!(!super::disconnected_socket(&disconnect, &pipe));
        for code in [libc::EIO, libc::EACCES, libc::ENOSPC] {
            assert!(!super::disconnected_socket(
                &Error::from_raw_os_error(code),
                &writer
            ));
        }
    }

    #[test]
    fn pretty_json_and_chunked_output() {
        use serde_json::json;
        use std::io::Write;
        let docs = [
            json!({"success":false,"events":2,"errors":[{"event":"a.yaml","path":"","message":"multi\nline \"quoted\"","severity":"error"}],"warnings":[]}),
            json!({"success":true,"events":0,"errors":[],"warnings":[]}),
            json!({"nested":{"list":[1,[2,3],{"a":null}],"empty":{}},"items":[1,"two",null,null,{"deep":[{"x":1}]},[]],"last":"x"}),
            json!({}),
        ];
        for value in docs {
            let mut out = Vec::new();
            crate::model::numbers::write(&mut out, &value, true).unwrap();
            assert_eq!(
                out,
                serde_json::to_string_pretty(&value).unwrap().as_bytes()
            );
        }
        let doc = json!({"list":[{"n":0},{"n":1},{"n":2}]});
        let mut chunks = Vec::new();
        let mut writer = std::io::BufWriter::with_capacity(16, &mut chunks);
        crate::model::numbers::write(&mut writer, &doc, true).unwrap();
        drop(writer);
        assert_eq!(chunks,b"{\n  \"list\": [\n    {\n      \"n\": 0\n    },\n    {\n      \"n\": 1\n    },\n    {\n      \"n\": 2\n    }\n  ]\n}");
        let lines: Vec<String> = (0..2500)
            .map(|i| {
                if i % 7 == 0 {
                    format!("\n[{i}]")
                } else {
                    format!("line {i}")
                }
            })
            .collect();
        let mut writer = std::io::BufWriter::new(Vec::new());
        for line in &lines {
            writeln!(writer, "{line}").unwrap()
        }
        assert_eq!(
            writer.into_inner().unwrap(),
            format!("{}\n", lines.join("\n")).as_bytes()
        );
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Origin {
    #[default]
    Document,
    Event,
    Dictionary,
    Declaration(crate::resolver::origin::Source),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    #[serde(skip)]
    pub(crate) origin: Option<Box<Origin>>,
    pub event: String,
    pub path: String,
    pub message: String,
    pub severity: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}
impl Issue {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            origin: None,
            event: String::new(),
            path: path.into(),
            message: message.into(),
            severity: "error",
            rule: None,
        }
    }
    pub fn at(mut self, file: &str) -> Self {
        self.event = file.to_owned();
        self
    }
    pub(crate) fn for_event(mut self, file: &str) -> Self {
        self.event = file.to_owned();
        self.origin = Some(Box::new(Origin::Event));
        self
    }
    pub(crate) fn for_dictionary(mut self, file: &str) -> Self {
        self.event = file.to_owned();
        self.origin = Some(Box::new(Origin::Dictionary));
        self
    }
    pub(crate) fn declaration(&mut self, source: crate::resolver::origin::Source) {
        self.origin = Some(Box::new(Origin::Declaration(source)));
    }
    pub fn warning(mut self) -> Self {
        self.severity = "warning";
        self
    }
    pub fn with_rule(mut self, id: &str) -> Self {
        self.rule = Some(id.into());
        self
    }
    pub(crate) fn november_rule(self, spec: crate::Spec, id: &str) -> Self {
        if spec != crate::Spec::September {
            self.with_rule(id)
        } else {
            self
        }
    }
    pub fn is_error(&self) -> bool {
        self.severity == "error"
    }
}
pub fn within(parent: &str, child: &str) -> bool {
    child
        .strip_prefix(parent)
        .is_some_and(|s| s.is_empty() || s.starts_with(['.', '[']))
}
/// Retain the specific semantic issue when a schema alternative also failed.
pub fn supplement(issues: &mut Vec<Issue>, extra: Vec<Issue>) {
    let before = issues.len();
    for issue in extra {
        if !issues[..before]
            .iter()
            .any(|e| within(&issue.path, &e.path) || within(&e.path, &issue.path))
        {
            issues.push(issue)
        }
    }
}
pub mod format;
