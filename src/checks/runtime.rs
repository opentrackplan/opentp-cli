//! Optional runtime for plugins that explicitly need Node or Bun APIs. Only
//! consult the process environment after checking plugin permissions. Never
//! choose an interpreter from the plan or perform a second import on error.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};
use tempfile::TempDir;

pub(super) struct Runtime {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    _work: TempDir,
}

impl Runtime {
    pub fn requested() -> Result<Option<Self>, String> {
        let Some(exe) = std::env::var_os("OPENTP_PLUGIN_RUNTIME").filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        let exe = Path::new(&exe);
        if !exe.is_absolute() || !exe.is_file() {
            return Err(
                "OPENTP_PLUGIN_RUNTIME must be an absolute path to the Node or Bun executable"
                    .into(),
            );
        }
        let mut host = Self::start(exe).map_err(|e| {
            format!(
                "Cannot start OPENTP_PLUGIN_RUNTIME ({}): {e}",
                exe.display()
            )
        })?;
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        host.request(json!({"op":"start","cwd":cwd}))?;
        Ok(Some(host))
    }

    fn start(exe: &Path) -> std::io::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("opentp-plugins-")
            .tempdir()?;
        let file = dir.path().join("host.mjs");
        fs::write(
            &file,
            concat!(
                include_str!("registry.js"),
                "\n",
                include_str!("runtime.js")
            ),
        )?;
        let mut command = Command::new(exe);
        if exe
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("bun"))
        {
            command.args(["--no-env-file", "--no-install"]);
        }
        let mut child = command
            .current_dir(dir.path())
            .arg(file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        Ok(Self {
            input: child.stdin.take().expect("piped stdin"),
            output: BufReader::new(child.stdout.take().expect("piped stdout")),
            child,
            _work: dir,
        })
    }

    pub fn request(&mut self, message: Value) -> Result<Value, String> {
        let mut send = || -> std::io::Result<Value> {
            // Buffer once to avoid a pipe write per scalar in a generator context.
            let mut line = serde_json::to_vec(&message)?;
            line.push(b'\n');
            self.input.write_all(&line)?;
            line.clear();
            if self.output.read_until(b'\n', &mut line)? == 0 {
                return Err(std::io::Error::other(
                    "plugin process exited without replying",
                ));
            }
            Ok(serde_json::from_slice(&line)?)
        };
        let mut reply = send().map_err(|e| format!("Plugin runtime error: {e}"))?;
        if let Some(reason) = reply["error"].as_str() {
            return Err(reason.into());
        }
        reply
            .as_object_mut()
            .and_then(|o| o.shift_remove("result"))
            .ok_or_else(|| "Unexpected plugin runtime response".into())
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
