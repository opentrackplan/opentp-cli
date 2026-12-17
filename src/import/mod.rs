//! Validate an entire YAML stream before writing the first file. A replacement
//! authorized by --force only applies to the destination observed at preflight.
mod destination;

use crate::{
    config::{files, plan::Plan},
    model::{display, entries, text},
    parser::{self, write::checked},
    transforms::template::{self, Matcher},
    validation::draft,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::HashMap, fs, io, path::PathBuf};

#[derive(Serialize, Debug)]
pub struct Input {
    pub index: usize,
    pub line: usize,
    pub text: String,
}
pub fn split(source: &str) -> Vec<Input> {
    let mut documents = vec![];
    let mut lines = vec![];
    let mut start = 1;
    let mut flush = |lines: &mut Vec<&str>, start| {
        if lines
            .iter()
            .any(|s| !s.trim().is_empty() && !s.trim_start().starts_with('#'))
        {
            documents.push(Input {
                index: documents.len() + 1,
                line: start,
                text: format!("{}\n", lines.join("\n").trim_end_matches('\n')),
            });
        }
        lines.clear()
    };
    for (i, line) in source.lines().enumerate() {
        if line
            .strip_prefix("---")
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(char::is_whitespace))
        {
            flush(&mut lines, start);
            start = i + 2;
        } else if line.trim_end() != "..." {
            lines.push(line)
        }
    }
    flush(&mut lines, start);
    documents
}

#[derive(Debug, Serialize)]
pub struct Imported {
    pub document: usize,
    pub key: String,
    pub file: String,
    pub text: String,
    pub replaces: bool,
    #[serde(skip)]
    actual: PathBuf,
    #[serde(skip)]
    before: Option<Vec<u8>>,
}
#[derive(Debug, Serialize)]
pub struct Problem {
    pub document: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub path: String,
    pub message: String,
}
impl Problem {
    fn new(index: usize, key: Option<&str>, path: &str, msg: impl Into<String>) -> Self {
        Self {
            document: index,
            key: key.map(str::to_owned),
            path: path.into(),
            message: msg.into(),
        }
    }
}
#[derive(Default, Debug, Serialize)]
pub struct Proposal {
    pub documents: usize,
    pub events: Vec<Imported>,
    pub errors: Vec<Problem>,
    pub warnings: Vec<Problem>,
}
fn locate_values(keygen: Option<&Matcher>, key: &str, taxonomy: &Value) -> Value {
    let mut values = keygen
        .and_then(|m| m.extract(key))
        .unwrap_or_else(|| json!({}));
    for (name, value) in entries(taxonomy) {
        if value.is_string() || value.is_boolean() || value.is_number() {
            values[name] = display(value).into()
        }
    }
    values
}
pub fn propose(
    plan: &Plan,
    source: &str,
    force: bool,
    fail_on: &[String],
) -> Result<Proposal, String> {
    let documents = split(source);
    let mut out = Proposal {
        documents: documents.len(),
        ..Proposal::default()
    };
    let problems = template::problems(&plan.spec()["paths"]["events"]["template"]);
    if !problems.is_empty() {
        out.errors.push(Problem::new(
            0,
            None,
            "spec.paths.events.template",
            format!(
                "The events template of opentp.yaml is unusable ({})",
                problems.join("; ")
            ),
        ));
        return Ok(out);
    }
    let pattern = template::parts(plan.template())?;
    let fields = &plan
        .taxonomy
        .template
        .as_ref()
        .ok_or("Invalid events template")?
        .variables;
    let keygen = plan.keygen()["template"]
        .as_str()
        .and_then(|s| Matcher::new(s, false).ok());
    let fold = destination::case_insensitive(plan);
    let mut seen = HashMap::new();
    let mut paths = HashMap::<destination::Id, usize>::new();
    let mut drafts = vec![];
    for document in documents {
        let n = document.index;
        let doc = match parser::parse(&document.text) {
            Err(e) => {
                out.errors.push(Problem::new(n, None, "", e));
                continue;
            }
            Ok(doc) => doc,
        };
        let raw = &doc.value["event"];
        let key = text(&raw["key"]).to_owned();
        if key.is_empty() {
            out.errors.push(Problem::new(
                n,
                None,
                "event.key",
                "No event.key: the key gives the file path",
            ));
            continue;
        }
        let problem = |at: &str, msg: String| Problem::new(n, Some(&key), at, msg);
        if let Some(first) = seen.get(&key) {
            out.errors.push(problem(
                "event.key",
                format!("Duplicate event key: also in document {first}"),
            ));
            continue;
        }
        seen.insert(key.clone(), n);
        let values = locate_values(keygen.as_ref(), &key, &raw["taxonomy"]);
        if fields.iter().any(|f| text(&values[f]).is_empty()) {
            out.errors.push(problem("event.taxonomy",format!("Cannot place the event: the path needs {} (from event.taxonomy, or from the key with keygen in opentp.cli.yaml)",fields.join(", "))));
            continue;
        }
        let path = template::render(&pattern, &values, &Value::Null)?;
        if !draft::relative(&path) {
            out.errors.push(problem(
                "event.taxonomy",
                format!("The path '{path}' would leave the events root"),
            ));
            continue;
        }
        let event = match draft::load(plan, &path, doc) {
            Some(Ok(ev)) => ev,
            Some(Err(e)) => {
                out.errors.push(problem(&e.path, e.message));
                continue;
            }
            None => {
                out.errors.push(problem(
                    "",
                    format!("The path '{path}' does not match the events template"),
                ));
                continue;
            }
        };
        if plan.profile() == crate::Spec::December
            && plan
                .taxonomy
                .template
                .as_ref()
                .and_then(|matcher| matcher.extract(&path))
                .is_none_or(|extracted| fields.iter().any(|name| extracted[name] != values[name]))
        {
            out.errors.push(problem("event.taxonomy",format!("The path '{path}' changes the inferred taxonomy when read back. Choose unambiguous values or separators.")));
            continue;
        }
        let file = draft::project_file(plan, &path);
        let dest = match destination::locate(plan, &file, fold) {
            Ok(d) => d,
            Err(e) => {
                out.errors.push(problem("event.taxonomy", e));
                continue;
            }
        };
        if let Some(&i) = paths.get(&dest.id) {
            let first = &out.events[i];
            out.errors.push(problem(
                "event.taxonomy",
                format!(
                    "{file} is also the destination of document {} ({})",
                    first.document, first.key
                ),
            ));
            continue;
        }
        if let Some(other) = plan.events.iter().find(|e| e.key == key && e.path != path) {
            out.errors.push(problem(
                "event.key",
                format!(
                    "Duplicate event key: also used by {}",
                    draft::project_file(plan, &other.path)
                ),
            ));
            continue;
        }
        let replaces = dest.exists || plan.events.iter().any(|e| e.path == path);
        if replaces && !force {
            out.errors.push(problem(
                "",
                format!("{file} already exists: run with --force to replace it"),
            ));
            continue;
        }
        let before = if replaces {
            match fs::read(&dest.actual) {
                Ok(bytes) => Some(bytes),
                Err(e) => {
                    out.errors
                        .push(problem("", format!("Cannot read {file}: {e}")));
                    continue;
                }
            }
        } else {
            None
        };
        paths.insert(dest.id, out.events.len());
        drafts.push(event);
        out.events.push(Imported {
            document: n,
            key,
            file,
            text: document.text,
            replaces,
            actual: dest.actual,
            before,
        });
    }
    let mut issues = plan.dict_errors.clone();
    if plan.profile() == crate::Spec::December && !drafts.is_empty() {
        let replaced: std::collections::HashSet<_> =
            drafts.iter().map(|e| e.path.as_str()).collect();
        issues.extend(
            plan.event_errors
                .iter()
                .filter(|e| !replaced.contains(e.event.as_str()))
                .cloned(),
        );
        let validation = crate::validation::Validator::new(plan, fail_on, false);
        for event in &plan.events {
            if !replaced.contains(event.path.as_str()) {
                issues.extend(
                    validation
                        .event(event)
                        .into_iter()
                        .filter(crate::diagnostics::Issue::is_error),
                );
            }
        }
    }
    if !drafts.is_empty() {
        issues.extend(draft::validate(plan, &drafts, fail_on, None).0)
    }
    let selected: HashMap<_, _> = drafts
        .iter()
        .zip(&out.events)
        .map(|(draft, event)| (&draft.path, (draft, event)))
        .collect();
    for mut issue in issues {
        let list = if issue.is_error() {
            &mut out.errors
        } else {
            &mut out.warnings
        };
        if let Some((draft, event)) = selected.get(&issue.event) {
            if issue.is_error()
                && let Some(field) = issue.path.strip_prefix("taxonomy.")
                && fields.iter().any(|name| name == field)
                && draft.raw()["taxonomy"].get(field).is_none()
            {
                issue.message.push_str(&format!(
                    ". Import inferred this path value from event.key. Set event.taxonomy.{field} to the original value before key generation."
                ));
            }
            list.push(Problem::new(
                event.document,
                Some(&event.key),
                &issue.path,
                issue.message,
            ));
        } else {
            let path = crate::model::path(&issue.event, &issue.path);
            list.push(Problem::new(0, None, &path, issue.message))
        }
    }
    out.errors.sort_by_key(|e| e.document);
    out.warnings.sort_by_key(|e| e.document);
    if !out.errors.is_empty() {
        out.events.clear()
    }
    Ok(out)
}

fn write_one(plan: &Plan, event: &Imported) -> Result<PathBuf, String> {
    let dest = destination::locate(plan, &event.file, false)?;
    if dest.exists && event.before.is_none() {
        return Err("EEXIST: a file appeared after planning".into());
    }
    if dest.actual != event.actual || dest.exists != event.replaces {
        return Err("Destination changed after planning".into());
    }
    // On Windows the identity owns an open handle. Release it before
    // replacing the file, otherwise MoveFileEx can fail with access denied.
    drop(dest.id);
    if let Some(parent) = dest.actual.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?
    }
    if destination::locate(plan, &event.file, false)?.actual != dest.actual {
        return Err("Destination changed during import".into());
    }
    checked(&dest.actual, event.before.as_deref(), event.text.as_bytes()).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            format!("EEXIST: {e}")
        } else {
            e.to_string()
        }
    })?;
    Ok(files::absolute(&plan.root.join(&event.file)))
}
pub fn write(plan: &Plan, proposal: &Proposal) -> Result<Vec<PathBuf>, String> {
    if !proposal.errors.is_empty() {
        return Err("Cannot write an invalid import".into());
    }
    let mut written = vec![];
    for event in &proposal.events {
        match write_one(plan, event) {
            Ok(path) => written.push(path),
            Err(e) => {
                let completed = proposal.events[..written.len()]
                    .iter()
                    .map(|ev| ev.file.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                let detail = if written.is_empty() {
                    "Nothing was written".into()
                } else {
                    format!("Already written: {completed}")
                };
                return Err(format!("Cannot import {}: {e}. {detail}", event.file));
            }
        }
    }
    Ok(written)
}
