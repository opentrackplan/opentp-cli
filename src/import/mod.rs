//! Validate an entire YAML stream before writing the first file. A replacement
//! authorized by --force only applies to the destination observed at preflight.
mod destination;

use crate::{
    config::{files, plan::Plan},
    model::{display, entries, text},
    parser::{
        self,
        write::{FileId, Prepared, file_id, multiple_links},
    },
    revision::Identity,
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
    // Only a marker followed by separation or the end of a line is special.
    // A flow mapping can start on the same line as its document marker.
    fn tail<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
        let rest = line.strip_prefix(marker)?;
        (rest.is_empty() || rest.starts_with([' ', '\t']))
            .then(|| rest.trim_start_matches([' ', '\t']))
    }
    for (i, line) in source.lines().enumerate() {
        let marker = line.strip_prefix('\u{feff}').unwrap_or(line);
        if let Some(rest) = tail(marker, "---") {
            flush(&mut lines, start);
            if rest.is_empty() {
                start = i + 2;
            } else {
                start = i + 1;
                lines.push(if rest.starts_with('#') { rest } else { marker });
            }
        } else if let Some(rest) = tail(marker, "...")
            && (rest.is_empty() || rest.starts_with('#'))
        {
            if !rest.is_empty() {
                lines.push(rest);
            }
            flush(&mut lines, start);
            start = i + 2;
        } else {
            lines.push(line)
        }
    }
    flush(&mut lines, start);
    documents
}

#[derive(Debug, Serialize)]
pub struct Imported {
    pub document: usize,
    pub line: usize,
    pub key: String,
    pub file: String,
    pub text: String,
    pub replaces: bool,
    #[serde(skip)]
    actual: PathBuf,
    #[serde(skip)]
    before: Option<Vec<u8>>,
    #[serde(skip)]
    identity: Option<FileId>,
}
#[derive(Debug, Serialize)]
pub struct Problem {
    pub document: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub path: String,
    pub message: String,
}
impl Problem {
    fn new(index: usize, key: Option<&str>, path: &str, msg: impl Into<String>) -> Self {
        Self {
            document: index,
            line: None,
            key: key.map(str::to_owned),
            path: path.into(),
            message: msg.into(),
        }
    }
}
#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_id: Option<String>,
    pub skipped_checks: Vec<Value>,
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
    let documents = split(source.strip_prefix('\u{feff}').unwrap_or(source));
    let lines: Vec<_> = documents.iter().map(|d| d.line).collect();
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
        if plan.profile() != crate::Spec::September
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
        let identity = if replaces {
            Some(file_id(&dest.actual).map_err(|e| format!("Cannot inspect {file}: {e}"))?)
        } else {
            None
        };
        paths.insert(dest.id, out.events.len());
        drafts.push(event);
        out.events.push(Imported {
            document: n,
            line: document.line,
            identity,
            key,
            file,
            text: document.text,
            replaces,
            actual: dest.actual,
            before,
        });
    }
    let mut skipped = Vec::new();
    let mut issues = plan.dict_errors.clone();
    let replaced: std::collections::HashSet<_> = drafts.iter().map(|e| e.path.as_str()).collect();
    if plan.profile() == crate::Spec::September {
        // November checks the combined key and alias namespace in history::issues.
        for other in plan
            .events
            .iter()
            .filter(|e| !replaced.contains(e.path.as_str()))
        {
            if let Some(event) = out.events.iter().find(|e| e.key == other.key) {
                out.errors.push(Problem::new(
                    event.document,
                    Some(&event.key),
                    "event.key",
                    format!(
                        "Duplicate event key: also used by {}",
                        draft::project_file(plan, &other.path)
                    ),
                ));
            }
        }
    } else if !drafts.is_empty() {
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
        skipped.extend(validation.checks.skipped_ids());
    }
    if !drafts.is_empty() {
        let (diagnostics, ids) = draft::validate(plan, &drafts, fail_on, None);
        issues.extend(diagnostics);
        skipped.extend(ids);
    }
    skipped.sort();
    skipped.dedup();
    out.skipped_checks = crate::checks::skipped_checks(&skipped);
    for event in &out.events {
        if event.replaces && multiple_links(&event.actual) && out.errors.is_empty() {
            out.errors.push(Problem::new(
                event.document,
                Some(&event.key),
                "event.taxonomy",
                format!("{} has multiple hard links", event.file),
            ));
        }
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
    for problem in out.errors.iter_mut().chain(&mut out.warnings) {
        problem.line = problem.document.checked_sub(1).map(|i| lines[i]);
    }
    out.errors.sort_by_key(|e| e.document);
    out.warnings.sort_by_key(|e| e.document);
    if !out.errors.is_empty() {
        out.events.clear()
    }
    Ok(out)
}

/// A preview is scoped to these bytes and decisions. It grants no permissions.
pub(crate) fn preview(
    plan: &Plan,
    source: &str,
    force: bool,
    fail_on: &[String],
    revision: &str,
) -> Result<Proposal, String> {
    let mut result = propose(plan, source, force, fail_on)?;
    if result.errors.is_empty() {
        let mut id = Identity::default();
        id.add("opentp-import-v1");
        id.add(crate::VERSION);
        id.add(plan.profile().version());
        id.add(revision);
        id.add(source);
        id.add([u8::from(force)]);
        for event in &result.events {
            id.add(&event.file);
            id.add(&event.key);
            id.add(&event.text);
            id.add([u8::from(event.replaces)]);
            if let Some(before) = &event.before {
                id.add(before);
            }
        }
        result.preview_id = Some(format!("v1-{}", id.finish()));
    }
    Ok(result)
}

#[derive(Debug, Serialize)]
pub(crate) struct Failure {
    pub code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip)]
    pub detail: String,
}

impl Failure {
    pub fn stale(reason: impl Into<String>) -> Self {
        Self {
            code: "stale_preview",
            path: None,
            detail: reason.into(),
        }
    }
    fn at(event: &Imported, detail: impl Into<String>) -> Self {
        Self {
            code: "write_failed",
            path: Some(event.file.clone()),
            detail: detail.into(),
        }
    }
}

fn verify(plan: &Plan, event: &Imported) -> Result<(), String> {
    let dest = destination::locate(plan, &event.file, false)?;
    if dest.exists && event.before.is_none() {
        return Err("EEXIST: a file appeared after planning".into());
    }
    if dest.actual != event.actual || dest.exists != event.replaces {
        return Err("Destination changed after planning".into());
    }
    if let Some(before) = &event.before {
        let p = &event.actual;
        if multiple_links(p)
            || file_id(p).ok() != event.identity
            || fs::read(p).as_ref().ok() != Some(before)
        {
            return Err("file changed since it was read".into());
        }
        if fs::metadata(p)
            .map_err(|e| e.to_string())?
            .permissions()
            .readonly()
        {
            return Err("file is read-only".into());
        }
    }
    Ok(())
}

pub(crate) fn publish(
    plan: &Plan,
    proposal: &Proposal,
    written: &mut Vec<String>,
    mut before_commit: impl FnMut(usize) -> Result<(), Failure>,
) -> Result<(), Failure> {
    if !proposal.errors.is_empty() {
        return Err(Failure {
            code: "invalid_batch",
            path: None,
            detail: "Cannot write an invalid import".into(),
        });
    }
    for event in &proposal.events {
        verify(plan, event).map_err(|e| Failure::at(event, e))?;
    }
    let mut prepared = Vec::with_capacity(proposal.events.len());
    for event in &proposal.events {
        let at = |e: io::Error| Failure::at(event, e.to_string());
        if let Some(parent) = event.actual.parent() {
            fs::create_dir_all(parent).map_err(at)?;
        }
        verify(plan, event).map_err(|e| Failure::at(event, e))?;
        prepared.push(
            Prepared::new(
                &event.actual,
                event.before.as_deref(),
                event.text.as_bytes(),
                ".opentp-import-",
            )
            .map_err(at)?,
        );
    }
    for (i, (event, mut staged)) in proposal.events.iter().zip(prepared).enumerate() {
        before_commit(i)?;
        verify(plan, event).map_err(|e| Failure::at(event, e))?;
        staged
            .commit()
            .map_err(|e| Failure::at(event, e.to_string()))?;
        written.push(event.file.clone());
    }
    Ok(())
}

pub fn write(plan: &Plan, proposal: &Proposal) -> Result<Vec<PathBuf>, String> {
    let mut written = Vec::new();
    if let Err(e) = publish(plan, proposal, &mut written, |_| Ok(())) {
        let detail = if written.is_empty() {
            "Nothing was written".to_string()
        } else {
            format!("Already written: {}", written.join(", "))
        };
        return Err(format!(
            "Cannot import {}: {}. {detail}",
            e.path.as_deref().unwrap_or("batch"),
            e.detail
        ));
    }
    Ok(written
        .into_iter()
        .map(|file| files::absolute(&plan.root.join(file)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_exact_writes_when_another_writer_wins_during_publication() {
        for stop in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            fs::create_dir(root.join("events")).unwrap();
            fs::write(
                root.join("opentp.yaml"),
                r#"opentp: 2026-11
info: { title: Stage, version: "1" }
spec:
  paths:
    events: { root: /events, template: "{name}.yaml" }
  events:
    taxonomy:
      name: {title: Name, type: string, required: true}
    payload:
      targets: {all: [web]}
"#,
            )
            .unwrap();
            let plan = crate::cli::open(
                &crate::cli::Options {
                    root: root.into(),
                    ..Default::default()
                },
                crate::snapshot::quiet(),
            )
            .unwrap();
            let batch=["one","two","three"].map(|key|format!("opentp: 2026-11\nevent:\n  key: {key}\n  taxonomy: {{name: {key}}}\n  payload: {{schema: {{}}}}\n")).join("---\n");
            let result = propose(&plan, &batch, false, &[]).unwrap();
            assert!(result.errors.is_empty(), "{result:?}");
            let mut written = Vec::new();
            let path = &result.events[stop].file;
            let failure = publish(&plan, &result, &mut written, |i| {
                if i == stop {
                    fs::write(root.join(path), "concurrent").unwrap();
                }
                Ok(())
            })
            .unwrap_err();
            assert_eq!(failure.code, "write_failed");
            assert_eq!(failure.path.as_ref(), Some(path));
            assert_eq!(
                written,
                result.events[..stop]
                    .iter()
                    .map(|e| &e.file)
                    .cloned()
                    .collect::<Vec<_>>()
            );
            for (i, e) in result.events.iter().enumerate() {
                let content = fs::read_to_string(root.join(&e.file)).ok();
                assert_eq!(
                    content.as_deref(),
                    if i < stop {
                        Some(e.text.as_str())
                    } else if i == stop {
                        Some("concurrent")
                    } else {
                        None
                    }
                );
            }
            assert_eq!(fs::read_dir(plan.events_dir()).unwrap().count(), stop + 1);
        }
    }
}
