use super::{MAX_BYTES, Snapshot};
use crate::{
    generators::{self, Context, select},
    model::{array, strings, text},
};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) fn read_only(args: &Value) -> Result<(), String> {
    if ["check", "output", "file", "package", "target"]
        .iter()
        .any(|k| args.get(k).is_some())
    {
        return Err("MCP returns generated text only. Use a configured run or run opentp generate --check in a terminal.".into());
    }
    if args["generator"] == "site" {
        return Err(
            "For an offline HTML reference run 'opentp generate site -o index.html' in a terminal"
                .into(),
        );
    }
    if let Some(name) = args.get("generator")
        && !matches!(name.as_str(), Some("json" | "yaml"))
    {
        return Err("Use json or yaml directly, or select a configured generator by run.".into());
    }
    Ok(())
}

pub fn generate(s: &Snapshot, args: &Value) -> Result<Value, String> {
    read_only(args)?;
    if !s.problems.is_empty() {
        return Err(format!(
            "The plan could not be loaded completely ({} problems). Check it with opentp validate --offline.",
            s.problems.len()
        ));
    }
    let p = &s.plan;
    let run = args["run"].as_u64().map(|n| n as usize);
    let requested = args["generator"].as_str();
    let mut metadata = json!({});
    let (name, mut options, mut events) = if let Some(i) = run {
        let runs = array(&p.settings["generate"]["run"]);
        let Some(entry) = runs.get(i) else {
            return Err(if runs.is_empty() {
                "opentp.cli.yaml has no generate.run entries: pass generator instead".into()
            } else {
                format!(
                    "No generate.run entry {i}: opentp.cli.yaml has {} (0 to {})",
                    runs.len(),
                    runs.len() - 1
                )
            });
        };
        let dir = p
            .settings_path
            .as_deref()
            .and_then(|path| path.parent())
            .unwrap_or(&p.root);
        let problems = select::run_problems(p, dir, i, entry, false);
        if !problems.is_empty() {
            return Err(format!("opentp.cli.yaml: {}", problems.join("; ")));
        }
        let name = text(&entry["generator"]);
        if name == "site" {
            return Err("For an offline HTML reference run 'opentp generate site -o index.html' in a terminal".into());
        }
        if let Some(other) = requested
            && other != name
        {
            return Err(format!(
                "generate.run[{i}] uses the {name} generator, not {other}: pass only run"
            ));
        }
        metadata["generator"] = name.into();
        metadata["run"] = i.into();
        if let Some(output) = entry.get("output") {
            metadata["entryOutput"] = output.clone()
        }
        metadata["note"] =
            "Returned as text, not written: run 'opentp generate' to write the output file".into();
        (
            name,
            generators::run_options(entry, dir, false),
            select::select(p, entry),
        )
    } else if let Some(name) = requested {
        metadata["generator"] = name.into();
        (name, json!({}), p.events.iter().collect())
    } else {
        return Err("Pass generator (json or yaml) or run (the index of a generate.run entry in opentp.cli.yaml)".into());
    };
    if let Some(full) = args.get("full") {
        if run.is_some() || !full.is_boolean() {
            return Err("Pass full as a boolean with generator, or set it in generate.run".into());
        }
        options["full"] = full.clone();
    }
    let keys = strings(&args["keys"]).collect::<Vec<_>>();
    if !keys.is_empty() {
        let missing = keys
            .iter()
            .copied()
            .filter(|k| s.by_key(k).is_none())
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(format!("Unknown event keys: {}", missing.join(", ")));
        }
        let selected = events.iter().map(|e| &e.path).collect::<HashSet<_>>();
        let mut outside = vec![];
        events = keys
            .iter()
            .filter_map(|&k| {
                let e = s.by_key(k)?;
                if !selected.contains(&e.path) {
                    outside.push(k)
                }
                Some(e)
            })
            .collect();
        if !outside.is_empty() {
            return Err(format!(
                "Not selected by generate.run[{}] (target, events): {}",
                run.unwrap_or_default(),
                outside.join(", ")
            ));
        }
    }
    if !generators::BUILTINS.contains(&name) {
        return Err(format!("Unknown generator '{name}'"));
    }
    if p.profile() == crate::Spec::September
        && generators::resolved_export(name, &options)
        && !generators::export_errors(p, &s.tracker, true).is_empty()
    {
        return Err(
            "Cannot resolve this plan. Run opentp validate --offline to see the errors.".into(),
        );
    }
    let context = Context {
        plan: p,
        events: &events,
        tracker: &s.tracker.binding,
        options: &options,
    };
    let result = context
        .generate(name)
        .map_err(|e| format!("The {name} generator failed: {e}"))?;
    if result.stdout.is_none() && !result.files.is_empty() {
        return Err(format!(
            "The {name} generator writes files instead of returning text, and opentp mcp never writes files: run 'opentp generate' in a terminal"
        ));
    }
    let output = result.stdout.unwrap_or_default();
    if output.len() > MAX_BYTES {
        let suffix = if run.is_none() {
            format!(" {name}")
        } else {
            String::new()
        };
        return Err(format!(
            "The {name} export is {} KB, more than the {} KB limit for one response: pass keys to export only some events, or run 'opentp generate{suffix}' in a terminal",
            output.len().div_ceil(1024),
            MAX_BYTES / 1024
        ));
    }
    metadata["eventCount"] = events.len().into();
    metadata["bytes"] = output.len().into();
    metadata["output"] = output.into();
    Ok(metadata)
}
