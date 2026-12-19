use super::{Log, Options, format, prepare, stdout};
use crate::{
    config::{files, tracker},
    generators::{self, Context, select},
    model::{array, text},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read},
    path::Path,
};

fn unique_destinations(runs: &[Run], root: &Path) -> Result<(), String> {
    let mut seen = HashSet::new();
    #[cfg(unix)]
    let mut identities = HashSet::new();
    for run in runs {
        let path = files::absolute(&root.join(text(&run.options["output"])));
        let mut dest = path.clone();
        if let Some(existing) = path.ancestors().find(|p| p.exists())
            && let Ok(real) = fs::canonicalize(existing)
        {
            dest = real.join(path.strip_prefix(existing).expect("ancestor"));
        }
        #[cfg(windows)]
        let dest = std::path::PathBuf::from(dest.to_string_lossy().to_lowercase());
        let duplicate = !seen.insert(dest);
        #[cfg(unix)]
        let duplicate = duplicate
            || fs::metadata(&path).is_ok_and(|m| {
                use std::os::unix::fs::MetadataExt;
                m.is_file() && !identities.insert((m.dev(), m.ino()))
            });
        if duplicate {
            return Err(format!(
                "Duplicate generate.run output: {}",
                files::quoted(&path)
            ));
        }
    }
    Ok(())
}

#[derive(Default)]
struct Comparison {
    current: usize,
    missing: usize,
    outdated: usize,
}

impl Comparison {
    fn check(&mut self, path: &Path, base: &Path, expected: &[u8], log: Log) -> Result<(), String> {
        let display = path
            .strip_prefix(base)
            .ok()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(path);
        let name = files::quoted(display);
        let status =
            match compare(path, expected).map_err(|e| format!("Cannot compare {name}: {e}"))? {
                None => {
                    self.missing += 1;
                    "MISSING"
                }
                Some(false) => {
                    self.outdated += 1;
                    "OUTDATED"
                }
                Some(true) => {
                    self.current += 1;
                    "OK"
                }
            };
        log.info(format!("{status:<10} {name}"));
        Ok(())
    }

    fn finish(self, log: Log) -> u8 {
        let Self {
            current,
            missing,
            outdated,
        } = self;
        let total = current + missing + outdated;
        log.info(format!(
            "Checked {total} outputs. {current} current, {outdated} outdated, {missing} missing."
        ));
        u8::from(missing + outdated > 0)
    }
}

/// Compare exact bytes without retaining another copy of a large output.
fn compare(path: &Path, mut expected: &[u8]) -> io::Result<Option<bool>> {
    match fs::metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound && !path.is_symlink() => return Ok(None),
        Err(err) => return Err(err),
        Ok(meta) if !meta.is_file() => return Err(io::Error::other("expected a regular file")),
        _ => (),
    }
    let mut file = fs::File::open(path)?;
    let mut chunk = [0; 16384];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            return Ok(Some(expected.is_empty()));
        }
        let Some(rest) = expected.strip_prefix(&chunk[..n]) else {
            return Ok(Some(false));
        };
        expected = rest;
    }
}

struct Run {
    name: String,
    options: Value,
    filter: Value,
    index: Option<usize>,
}
pub(super) fn run(o: &Options, log: Log) -> Result<u8, String> {
    let mut plan = prepare(o, log)?;
    let dir = plan
        .settings_path
        .as_deref()
        .and_then(|p| p.parent())
        .unwrap_or(&plan.root);
    let mut runs = Vec::new();
    let mut problems = vec![];
    if let Some(name) = &o.generator {
        let available = generators::BUILTINS;
        if !available.contains(&name.as_str()) {
            return Err(format!(
                "Unknown generator. Available: {} name={}",
                available.join(", "),
                json!(name)
            ));
        }
        let filter = select::named(o, plan.defs());
        problems.extend(
            select::problems(&filter, &plan.config)
                .into_iter()
                .map(|p| {
                    if let Some(field) = p.strip_prefix("events.") {
                        format!("--taxonomy {field}")
                    } else {
                        format!("--{p}")
                    }
                }),
        );
        let mut options = json!({});
        for (key, value) in [
            ("output", &o.output),
            ("file", &o.file),
            ("package", &o.package),
            ("target", &o.target),
        ] {
            if let Some(s) = value {
                options[key] = json!(s)
            }
        }
        if o.full {
            options["full"] = true.into();
        }
        if let Some(v) = o.pretty {
            options["pretty"] = json!(v)
        }
        runs.push(Run {
            name: name.clone(),
            options,
            filter,
            index: None,
        });
    } else {
        for (i, entry) in array(&plan.settings["generate"]["run"]).iter().enumerate() {
            problems.extend(
                select::run_problems(&plan, dir, i, entry, true)
                    .into_iter()
                    .map(|p| format!("opentp.cli.yaml: {p}")),
            );
            runs.push(Run {
                name: text(&entry["generator"]).to_owned(),
                options: generators::run_options(entry, dir, true),
                filter: entry.clone(),
                index: Some(i),
            });
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n✗ "));
    }
    let site = runs.iter().any(|r| r.name == "site");
    if site {
        generators::site_available()?;
    }
    if o.check || site {
        unique_destinations(&runs, &o.root)?;
    }
    if plan.template().is_empty()
        || plan.spec()["paths"]["events"]["root"]
            .as_str()
            .is_none_or(str::is_empty)
    {
        return Err("Events path not configured".into());
    }
    plan.load(log)?;
    plan.events
        .sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
    let tracker = tracker::resolve(
        &plan.settings["tracker"],
        &plan.config,
        &plan.tracker_origin,
    );
    let resolved = runs
        .iter()
        .any(|r| generators::resolved_export(&r.name, &r.options));
    let errors = generators::export_errors(&plan, &tracker, resolved);
    if !errors.is_empty() {
        eprintln!("{}", format::errors(&errors.iter().collect::<Vec<_>>()));
        log.error(format!("Generation aborted: the tracking plan could not be loaded (run 'opentp validate') errorCount={} eventCount={}",errors.len(),plan.events.len()));
        return Ok(1);
    }
    let dir = plan
        .settings_path
        .as_deref()
        .and_then(|p| p.parent())
        .unwrap_or(&plan.root);
    let mut comparison = Comparison::default();
    for run in runs {
        let events = select::select(&plan, &run.filter);
        log.debug(format!(
            "Running generator generator={} events={}",
            json!(run.name),
            events.len()
        ));
        let context = Context {
            plan: &plan,
            events: &events,
            tracker: &tracker.binding,
            options: &run.options,
        };
        let result = context.generate(&run.name).and_then(|output| {
            if let Some(content) = output.stdout {
                if o.check {
                    return Err("Check mode needs an output file".into());
                }
                stdout(&content)?
            }
            for file in output.files {
                let path = files::absolute(&o.root.join(&file.path));
                if run.index.is_some() && file.path == text(&run.options["output"]) {
                    select::contained(dir, text(&run.filter["output"]))?;
                }
                if o.check {
                    let base = if run.index.is_some() { dir } else { &o.root };
                    comparison.check(&path, base, file.content.as_bytes(), log)?;
                    continue;
                }
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir).map_err(|e| e.to_string())?
                }
                fs::write(&path, file.content).map_err(|e| e.to_string())?;
                log.info(format!("Generated file={}", files::quoted(&path)))
            }
            Ok(())
        });
        if let Err(e) = result {
            let label = run
                .index
                .map(|i| format!(" entry=\"generate.run[{i}]\""))
                .unwrap_or_default();
            log.error(format!("Generator failed error={}{label}", json!(e)));
            return Ok(1);
        }
    }
    Ok(if o.check { comparison.finish(log) } else { 0 })
}
