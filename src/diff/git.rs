//! Read an exact local commit as data. No checkout, filters, index, hooks,
//! remotes or per-file Git processes. Only regular YAML files reach the loader.
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

const MAX_TREE: u64 = 32 * 1024 * 1024;
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_TOTAL: u64 = 128 * 1024 * 1024;

fn git(root: &Path) -> Command {
    let mut c = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            c.env_remove(name);
        }
    }
    c.current_dir(root)
        .args([
            "--no-replace-objects",
            "--no-pager",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.protectNTFS=true",
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    c
}
fn read(root: &Path, args: &[&str], limit: u64) -> Result<Vec<u8>, String> {
    let mut child = git(root)
        .args(args)
        .spawn()
        .map_err(|e| format!("Cannot run git: {e}"))?;
    let mut data = vec![];
    let result = child
        .stdout
        .take()
        .unwrap()
        .take(limit + 1)
        .read_to_end(&mut data);
    if result.is_err() || data.len() as u64 > limit {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Cannot read Git output within the size limit".into());
    }
    if !child.wait().map_err(|e| e.to_string())?.success() {
        return Err(format!(
            "git {} failed. Check the local revision, repository and available history.",
            args[0]
        ));
    }
    Ok(data)
}
fn object(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.as_bytes().iter().all(u8::is_ascii_hexdigit)
}
fn path(raw: &str) -> Result<&Path, String> {
    let p = Path::new(raw);
    if raw.is_empty()
        || raw.contains(['\\', ':'])
        || raw.chars().any(char::is_control)
        || raw.split('/').any(|s| {
            s.is_empty() || s == "." || s.eq_ignore_ascii_case(".git") || s.ends_with(['.', ' '])
        })
        || !p.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return Err("Unsafe path in Git tree".into());
    }
    Ok(p)
}
fn tree<'a>(root: &Path, entries: &'a [u8]) -> Result<Vec<(&'a str, PathBuf)>, String> {
    let mut blobs = Vec::new();
    for row in entries.split(|&v| v == 0).filter(|r| !r.is_empty()) {
        let (header, name) = std::str::from_utf8(row)
            .map_err(|_| "Non-UTF-8 Git path")?
            .split_once('\t')
            .ok_or("Malformed Git tree")?;
        let mut words = header.split(' ');
        let mode = words.next().ok_or("Missing mode")?;
        let kind = words.next().ok_or("Missing object type")?;
        let id = words
            .next()
            .filter(|id| object(id))
            .ok_or("Bad object name")?;
        let name = path(name)?;
        match (mode, kind) {
            ("040000", "tree") => fs::create_dir(root.join(name))
                .map_err(|e| format!("Cannot create unique Git directory: {e}"))?,
            ("100644" | "100755", "blob") => {
                if name
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml")
                    })
                {
                    blobs.push((id, root.join(name)));
                }
            }
            _ => {
                return Err(format!(
                    "Unsafe Git entry '{}' (links and submodules are unsupported)",
                    name.display()
                ));
            }
        }
    }
    Ok(blobs)
}
fn copy_blobs(root: &Path, blobs: Vec<(&str, PathBuf)>) -> Result<(), String> {
    let mut child = git(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        let mut input = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut total = 0;
        for (id, path) in blobs {
            writeln!(input, "{id}").map_err(|e| e.to_string())?;
            let mut line = String::new();
            reader.read_line(&mut line).map_err(|e| e.to_string())?;
            let len = line
                .trim_end()
                .strip_prefix(&format!("{id} blob "))
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or("Missing Git blob. Ensure the complete base is available locally.")?;
            if len > MAX_FILE || total + len > MAX_TOTAL {
                return Err("Git YAML input exceeds 8 MiB per file or 128 MiB total".into());
            }
            total += len;
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(path)
                .map_err(|e| format!("Cannot create unique Git file: {e}"))?;
            let written = std::io::copy(&mut reader.by_ref().take(len), &mut file)
                .map_err(|e| e.to_string())?;
            let mut sep = [0];
            if written != len || reader.read_exact(&mut sep).is_err() || sep[0] != b'\n' {
                return Err("Truncated Git blob".into());
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    result?;
    if !status.success() {
        return Err("git cat-file failed".into());
    }
    Ok(())
}
pub fn snapshot(root: &Path, reference: &str) -> Result<(TempDir, String), String> {
    if reference.is_empty()
        || reference.starts_with('-')
        || reference.contains([':', '{', '}', '\\'])
        || reference
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Invalid local Git revision".into());
    }
    let raw = read(
        root,
        &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
        128,
    )?;
    let commit = std::str::from_utf8(&raw)
        .map_err(|_| "Invalid commit ID")?
        .trim();
    if !object(commit) {
        return Err("Invalid commit ID".into());
    }
    // Select the subtree first. Plain ls-tree -t in a subdirectory also
    // emits ancestor entries, which must never become extraction paths.
    let prefix = read(root, &["rev-parse", "--show-prefix"], 8192)?;
    let prefix = std::str::from_utf8(&prefix)
        .map_err(|_| "Non-UTF-8 Git path")?
        .trim_end_matches(['\n', '\r']);
    let subtree = format!("{commit}:{prefix}");
    let entries = read(
        root,
        &["ls-tree", "-rzt", "--full-tree", &subtree],
        MAX_TREE,
    )?;
    let dir = tempfile::Builder::new()
        .prefix("opentp-diff-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let blobs = tree(dir.path(), &entries)?;
    copy_blobs(root, blobs)?;
    Ok((dir, commit.into()))
}
#[cfg(test)]
mod tests {
    #[test]
    fn hostile_paths() {
        for name in [
            "/outside",
            "a/../x",
            "a//x",
            "a/./b",
            "..\\x",
            "C:/CON",
            "x/.GIT/config",
            "a./x",
            "a /x",
        ] {
            assert!(super::path(name).is_err(), "{name}");
        }
    }
}
