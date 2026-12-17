use super::{Log, Options, format, prepare, stdout};
use crate::{
    config::{files, tracker},
    generators::{self, Context, select},
    model::{array, text},
};
use serde_json::{Value, json};
use std::fs;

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
                stdout(&content)?
            }
            for file in output.files {
                let path = files::absolute(&o.root.join(&file.path));
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir).map_err(|e| e.to_string())?
                }
                if run.index.is_some() && file.path == text(&run.options["output"]) {
                    let dir = plan
                        .settings_path
                        .as_deref()
                        .and_then(|p| p.parent())
                        .unwrap_or(&plan.root);
                    select::contained(dir, text(&run.filter["output"]))?;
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
    Ok(0)
}
