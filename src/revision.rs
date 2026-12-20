//! Stable plan inputs for read-only snapshots and reviewed imports.
//! UI polling uses metadata. MCP and import also identify the exact bytes.
use crate::config::{TOOL_FILES, files, plan::Plan};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Default)]
pub(crate) struct Identity(Sha256);

impl Identity {
    pub fn add(&mut self, data: impl AsRef<[u8]>) {
        let bytes = data.as_ref();
        self.0.update((bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
    }
    pub fn finish(self) -> String {
        format!("{:x}", self.0.finalize())
    }
}

#[derive(PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    length: u64,
    directory: bool,
    digest: Option<[u8; 32]>,
}

#[derive(Default, PartialEq, Eq)]
pub(crate) struct Signature {
    stamps: Vec<(PathBuf, Option<Stamp>)>,
    pub revision: String,
}

fn visit(plan: &Plan, mut file: impl FnMut(PathBuf) -> Result<(), String>) -> Result<(), String> {
    let root = files::absolute(&plan.root);
    for dir in [Some(plan.events_dir()), plan.dictionaries_dir()]
        .into_iter()
        .flatten()
    {
        let dir = files::absolute(&dir);
        if !dir.starts_with(&root)
            || dir
                .ancestors()
                .take_while(|p| *p != root)
                .any(|p| p.is_symlink())
        {
            return Err(
                "Plan directories must stay inside the plan root without symbolic links".into(),
            );
        }
        // A missing root and an empty directory have different load results.
        file(dir.clone())?;
        let mut pending = vec![dir];
        while let Some(dir) = pending.pop() {
            let entries = match fs::read_dir(&dir) {
                Ok(reader) => reader,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("Cannot read {}: {e}", dir.display())),
            };
            for entry in entries {
                let entry = entry.map_err(|e| e.to_string())?;
                let kind = entry.file_type().map_err(|e| e.to_string())?;
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if !kind.is_file() {
                    return Err(format!(
                        "Unsafe link or special file in plan: {}",
                        entry.file_name().to_string_lossy()
                    ));
                } else if entry.path().extension().is_some_and(|s| {
                    s.eq_ignore_ascii_case("yaml") || s.eq_ignore_ascii_case("yml")
                }) {
                    file(entry.path())?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn confine(plan: &Plan) -> Result<(), String> {
    visit(plan, |_| Ok(()))
}

impl Signature {
    fn read(path: &Path, contents: bool) -> Result<Option<Stamp>, String> {
        // On Unix read the stamp from the same descriptor as the digest.
        // Do not follow a replacement symlink or block on a replaced FIFO.
        #[cfg(unix)]
        let mut opened: Option<fs::File> = None;
        #[cfg(unix)]
        let metadata = if contents {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
                .and_then(|file| opened.insert(file).metadata())
        } else {
            path.symlink_metadata()
        };
        #[cfg(not(unix))]
        let metadata = path.symlink_metadata();
        let metadata = match metadata {
            Ok(m) if m.is_file() || m.is_dir() => m,
            Ok(_) => return Err(format!("Unsafe link or special file: {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("Cannot inspect {}: {e}", path.display())),
        };
        let digest = if contents && metadata.is_file() {
            #[cfg(unix)]
            let mut reader = opened.expect("opened for digest");
            #[cfg(not(unix))]
            let mut reader =
                fs::File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
            let mut hash = Sha256::new();
            std::io::copy(&mut reader, &mut hash)
                .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
            Some(hash.finalize().into())
        } else {
            None
        };
        Ok(Some(Stamp {
            modified: metadata.modified().map_err(|e| e.to_string())?,
            length: metadata.len(),
            directory: metadata.is_dir(),
            digest,
        }))
    }

    fn collect(&mut self, contents: bool, types: Option<&Path>) -> Result<(), String> {
        // Canonical input order is independent of directory iteration and
        // scheduling. Hash every byte even if both size and mtime match.
        self.stamps
            .sort_unstable_by(|a, b| a.0.as_os_str().cmp(b.0.as_os_str()));
        self.stamps.dedup_by(|a, b| a.0 == b.0);
        let fill = |entries: &mut [(PathBuf, Option<Stamp>)]| -> Result<(), String> {
            for (file, stamp) in entries {
                *stamp = Self::read(
                    file,
                    contents || types.is_some_and(|root| file.starts_with(root)),
                )?;
            }
            Ok(())
        };
        if !contents || self.stamps.len() < 128 {
            return fill(&mut self.stamps);
        }
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8);
        let chunk = self.stamps.len().div_ceil(workers).max(64);
        std::thread::scope(|scope| {
            let mut jobs = vec![];
            for files in self.stamps.chunks_mut(chunk) {
                jobs.push(
                    std::thread::Builder::new()
                        .spawn_scoped(scope, move || fill(files))
                        .map_err(|e| e.to_string())?,
                );
            }
            for job in jobs {
                job.join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e))?;
            }
            Ok(())
        })
    }

    pub fn capture(
        plan: &Plan,
        root: &Path,
        explicit: Option<&Path>,
        contents: bool,
    ) -> Result<Self, String> {
        let mut result = Self::default();
        let mut track = |path| result.stamps.push((path, None));
        let root = files::absolute(root);
        let source = files::absolute(&plan.root);
        for name in TOOL_FILES {
            if explicit.is_none() || !name.starts_with("opentp.cli.") {
                track(root.join(name));
            }
            if source != root {
                track(source.join(name));
            }
        }
        if let Some(path) = explicit {
            track(files::absolute(path));
        }
        if plan
            .pinned
            .as_deref()
            .is_some_and(|s| s.starts_with("git+"))
        {
            for path in [".git", ".git/HEAD", ".git/objects"] {
                track(source.join(path));
            }
        }
        visit(plan, |file| {
            track(file);
            Ok(())
        })?;
        // Local reference polling uses cheap event stamps. Type definitions
        // affect every view, even after same-length edits with restored times.
        let types =
            (plan.profile() == crate::Spec::December).then(|| files::absolute(&plan.types_dir()));
        result.collect(contents, types.as_deref())?;
        if contents {
            let mut id = Identity::default();
            id.add("opentp-plan-v1");
            // The same root may arrive as a logical --root or the physical
            // working directory (notably /var and /private/var on macOS).
            let physical_root = fs::canonicalize(&root).map_err(|e| e.to_string())?;
            let physical_source = fs::canonicalize(&source).map_err(|e| e.to_string())?;
            let physical = |file: &Path| {
                if let Ok(rel) = file.strip_prefix(&source) {
                    physical_source.join(rel)
                } else if let Ok(rel) = file.strip_prefix(&root) {
                    physical_root.join(rel)
                } else {
                    fs::canonicalize(file).unwrap_or_else(|_| file.to_owned())
                }
            };
            id.add(physical_root.as_os_str().as_encoded_bytes());
            id.add(physical_source.as_os_str().as_encoded_bytes());
            id.add(
                plan.settings_path
                    .as_deref()
                    .map(physical)
                    .unwrap_or_default()
                    .as_os_str()
                    .as_encoded_bytes(),
            );
            for (file, stamp) in &result.stamps {
                id.add(physical(file).as_os_str().as_encoded_bytes());
                match stamp {
                    None => id.add("missing"),
                    Some(m) if m.directory => id.add("directory"),
                    Some(stamp) => {
                        id.add("file");
                        id.add(stamp.digest.expect("captured file contents"));
                    }
                }
            }
            result.revision = id.finish();
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli, diagnostics::Log};
    use serde_json::json;

    fn fixture(size: usize) -> (tempfile::TempDir, Plan) {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("events")).unwrap();
        fs::write(
            root.path().join("opentp.yaml"),
            r#"opentp: 2026-11
info: { title: Compare, version: "1" }
spec:
  paths:
    events: { root: /events, template: "{name}.yaml" }
  events:
    taxonomy:
      name: {title: Name, type: string, required: true}
    payload:
      targets: {all: [web]}
      schema:
        code: {type: string}
"#,
        )
        .unwrap();
        for n in 0..size {
            fs::write(root.path().join(format!("events/{n}.yaml")),format!("opentp: 2026-11\nevent:\n  key: item{n}\n  payload:\n    schema:\n      code: {{value: item{n}}}\n")).unwrap();
        }
        let plan = cli::open(
            &cli::Options {
                root: root.path().into(),
                ..Default::default()
            },
            Log::new("fatal", false).unwrap(),
        )
        .unwrap();
        (root, plan)
    }

    #[test]
    fn stable_across_enumeration_changes_but_sensitive_to_all_plan_bytes() {
        let (root, plan) = fixture(150);
        let capture = || {
            Signature::capture(&plan, root.path(), None, true)
                .unwrap()
                .revision
        };
        let prior = capture();
        let event = root.path().join("events/42.yaml");
        let bytes = fs::read(&event).unwrap();
        fs::remove_file(&event).unwrap();
        assert_ne!(capture(), prior);
        fs::write(&event, &bytes).unwrap();
        assert_eq!(capture(), prior);
        fs::write(root.path().join("events/notes.txt"), "unrelated").unwrap();
        assert_eq!(capture(), prior);
        let original = event.metadata().unwrap().modified().unwrap();
        fs::write(
            &event,
            String::from_utf8(bytes)
                .unwrap()
                .replace("item42", "item99"),
        )
        .unwrap();
        fs::File::options()
            .write(true)
            .open(event)
            .unwrap()
            .set_modified(original)
            .unwrap();
        assert_ne!(capture(), prior);
    }

    #[test]
    #[ignore = "controlled release benchmark"]
    fn benchmark_signatures() {
        for size in [100, 1000, 10_000] {
            let (root, plan) = fixture(size);
            for contents in [false, true] {
                let mut samples = Vec::new();
                let mut reads = 0;
                for i in 0..33 {
                    let started = std::time::Instant::now();
                    let sig = Signature::capture(&plan, root.path(), None, contents).unwrap();
                    let us = started.elapsed().as_micros();
                    reads = sig
                        .stamps
                        .iter()
                        .filter(|(_, entry)| entry.as_ref().is_some_and(|s| s.digest.is_some()))
                        .count();
                    assert_eq!(reads, if contents { size + 1 } else { 0 });
                    if i >= 3 {
                        samples.push(us);
                    }
                }
                println!(
                    "OPENTP_SIGNATURE {}",
                    json!({"events":size,"contents":contents,"reads":reads,"samplesUs":samples})
                );
            }
        }
    }
}
