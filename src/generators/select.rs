//! Shared filtering and containment for named generators and configured runs.
use super::BUILTINS;
use crate::{
    cli::Options,
    config::{files, plan::Plan},
    model::{Event, array, entries, strings, text},
};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub fn matches(filter: &Value, taxonomy: &Value, covered: &[String]) -> bool {
    entries(&filter["events"]).all(|(name, expected)| {
        let actual = &taxonomy[name];
        match expected {
            Value::Array(values) => values.contains(actual),
            value => value == actual,
        }
    }) && filter["target"]
        .as_str()
        .is_none_or(|t| covered.iter().any(|id| id == t))
}

pub fn select<'a>(plan: &'a Plan, filter: &Value) -> Vec<&'a Event> {
    plan.events
        .iter()
        .filter(|e| {
            let targets = if filter["target"].is_string() {
                &plan.view().event(e).resolved.covered[..]
            } else {
                &[]
            };
            matches(filter, &e.taxonomy, targets)
        })
        .collect()
}

pub fn named(o: &Options, defs: &Value) -> Value {
    let mut filter = json!({"events":{}});
    if let Some(t) = &o.target {
        filter["target"] = json!(t)
    }
    for (field, s) in &o.taxonomy {
        let value = match text(&defs[field]["type"]) {
            "integer" | "number" if !s.trim().is_empty() => {
                crate::model::numbers::parse(s).map(crate::model::numbers::number)
            }
            "boolean" => s.parse::<bool>().ok().map(Value::Bool),
            _ => None,
        }
        .unwrap_or_else(|| json!(s));
        let want = &mut filter["events"][field];
        if want.is_null() {
            *want = json!([])
        }
        want.as_array_mut().unwrap().push(value)
    }
    filter
}
pub fn problems(filter: &Value, config: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    let spec = &config["spec"]["events"];
    let defs = &spec["taxonomy"];
    let all = &spec["payload"]["targets"]["all"];
    if let Some(name) = filter["target"].as_str()
        && !array(all).contains(&filter["target"])
    {
        let list = if all.is_array() {
            strings(all).collect::<Vec<_>>().join(", ")
        } else {
            "none".into()
        };
        errors.push(format!("target: unknown target '{name}' (targets: {list})"));
    }
    for (name, _) in entries(&filter["events"]) {
        if defs.get(name).is_none()
            && !entries(defs).any(|(_, field)| field["fragments"].get(name).is_some())
        {
            errors.push(format!(
                "events.{name}: '{name}' is not a taxonomy field or fragment"
            ))
        }
    }
    errors
}
pub fn contained(dir: &Path, value: &str) -> Result<(), String> {
    let git = |s: &str| {
        matches!(
            s.trim_end_matches(['.', ' ']).to_ascii_lowercase().as_str(),
            ".git" | "git~1"
        )
    };
    if value.starts_with(['/', '\\'])
        || (value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && value.as_bytes().get(1) == Some(&b':'))
    {
        return Err(format!(
            "'{value}' is an absolute path: write a path relative to the directory of opentp.cli.yaml"
        ));
    }
    let inside_git = || format!("'{value}' is inside a .git directory");
    if value.split(['/', '\\']).any(git) {
        return Err(inside_git());
    }
    let path = files::absolute(&dir.join(value));
    let existing = path
        .ancestors()
        .find(|p| fs::symlink_metadata(p).is_ok())
        .unwrap_or(dir);
    let canonical = fs::canonicalize(existing)
        .map_err(|_| format!("'{value}' contains a symbolic link that cannot be resolved"))?;
    let real = canonical.join(path.strip_prefix(existing).unwrap_or(Path::new("")));
    let root = fs::canonicalize(dir).unwrap_or_else(|_| files::absolute(dir));
    let relative = real.strip_prefix(root).map_err(|_| {
        format!(
            "'{value}' leaves the directory of opentp.cli.yaml ({})",
            dir.display()
        )
    })?;
    if relative
        .components()
        .any(|c| git(&c.as_os_str().to_string_lossy()))
    {
        return Err(inside_git());
    }
    Ok(())
}

pub fn run_problems(plan: &Plan, dir: &Path, i: usize, entry: &Value, cli: bool) -> Vec<String> {
    let mut out = vec![];
    let name = text(&entry["generator"]);
    if name == "site" && (entry.get("pretty").is_some() || entry.get("file").is_some()) {
        out.push("generator: site does not accept pretty or file".into());
    }
    if entry.get("full").is_some() && !matches!(name, "json" | "yaml") {
        out.push("full: only supported for json and yaml".into());
    }
    if cli {
        let available = BUILTINS;
        if !available.contains(&name) {
            out.push(format!(
                "generator: unknown generator '{name}' (available: {})",
                available.join(", ")
            ))
        }
        if let Err(e) = contained(dir, text(&entry["output"])) {
            out.push(format!("output: {e}"))
        }
    }
    if let Some(file) = entry["file"].as_str() {
        let path = files::absolute(&dir.join(file));
        if let Err(e) = contained(dir, file) {
            out.push(format!("file: {e}"))
        } else if !path.is_file() {
            out.push(format!("file: file not found: {}", path.display()))
        }
    } else if name == "template" {
        out.push("file: the template generator needs a template file".into())
    }
    out.extend(problems(entry, &plan.config));
    out.into_iter()
        .map(|m| format!("generate.run[{i}].{m}"))
        .collect()
}
