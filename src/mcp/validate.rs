use super::Snapshot;
use crate::{
    config::{
        plan::Plan,
        settings::{Severity, severity},
    },
    diagnostics::Issue,
    model::{Event, strings, text},
    parser,
    transforms::template,
    validation::draft,
};
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::collections::HashMap;

pub fn require_template(p: &Plan) -> Result<(), String> {
    let problems = template::problems(&p.spec()["paths"]["events"]["template"]);
    if problems.is_empty() {
        return Ok(());
    }
    Err(format!(
        "spec.paths.events.template in opentp.yaml is unusable ({}). Fix the template first.",
        problems.join("; ")
    ))
}

pub fn relative(p: &Plan, name: &str) -> Result<String, String> {
    let path = draft::event_path(p, name);
    if draft::relative(&path) {
        Ok(path)
    } else {
        Err(format!(
            "Invalid event file path '{path}': use a path relative to the events root or the project root"
        ))
    }
}
pub struct FileStatus {
    pub state: &'static str,
    pub reason: Option<String>,
}
pub fn status(p: &Plan, path: &str) -> FileStatus {
    let (state, reason) = if p.events.iter().any(|e| e.path == path) {
        ("loaded", None)
    } else if let Some(issue) = p.event_errors.iter().find(|i| i.event == path) {
        ("load-error", Some(issue.message.clone()))
    } else if !p.events_dir().join(path).exists() {
        ("not-found", None)
    } else if ![".yaml", ".yml"]
        .iter()
        .any(|suffix| path.to_ascii_lowercase().ends_with(suffix))
    {
        ("not-loaded", Some("not a .yaml or .yml file".into()))
    } else {
        (
            "not-loaded",
            Some(format!(
                "does not match spec.paths.events.template '{}', so opentp skips it",
                p.template()
            )),
        )
    };
    FileStatus { state, reason }
}
fn entry(issue: &Issue, with_file: bool) -> Value {
    let mut result = if with_file {
        json!({"file":issue.event})
    } else {
        json!({})
    };
    result["path"] = json!(issue.path);
    result["message"] = json!(issue.message);
    if let Some(rule) = issue
        .rule
        .as_ref()
        .filter(|_| !with_file || !issue.is_error())
    {
        result["rule"] = json!(rule)
    }
    result
}
pub fn plan(s: &Snapshot, args: &Value) -> Result<Value, String> {
    let p = &s.plan;
    let limit = args["limit"].as_u64().unwrap_or(100) as usize;
    let issues = s.validation();
    let wanted = strings(&args["files"])
        .map(|name| relative(p, name))
        .collect::<Result<IndexSet<_>, _>>()?;
    let mut counts = HashMap::<&str, usize>::new();
    let mut total = 0;
    let mut errors = vec![];
    let mut warnings = vec![];
    for issue in issues {
        if issue.is_error() {
            total += 1
        }
        if wanted.is_empty() || wanted.contains(&issue.event) {
            if issue.is_error() {
                *counts.entry(&issue.event).or_default() += 1;
                errors.push(issue);
            } else {
                warnings.push(issue)
            }
        }
    }
    let skipped = s.skipped_checks();
    let mut result = json!({"valid":total==0 && skipped.is_empty(),"localValid":total==0,"complete":skipped.is_empty(),"skippedChecks":crate::checks::skipped_checks(skipped),"eventCount":p.events.len(),"errorCount":total});
    if !wanted.is_empty() {
        let mut valid = true;
        let mut files = vec![];
        for name in wanted {
            let info = status(p, &name);
            let mut item = json!({"file":draft::project_file(p,&name),"status":info.state});
            if let Some(reason) = info.reason {
                item["reason"] = reason.into()
            }
            let count = counts.get(name.as_str()).copied().unwrap_or_default();
            item["errorCount"] = count.into();
            valid &= info.state == "loaded" && count == 0;
            files.push(item)
        }
        result["filesValid"] = valid.into();
        result["files"] = Value::Array(files)
    }
    result["errors"] = Value::Array(
        errors
            .iter()
            .take(limit)
            .map(|issue| entry(issue, true))
            .collect(),
    );
    if errors.len() > limit {
        result["truncated"] = true.into()
    }
    result["warningCount"] = warnings.len().into();
    result["warnings"] = Value::Array(
        warnings
            .iter()
            .take(limit)
            .map(|issue| entry(issue, true))
            .collect(),
    );
    if warnings.len() > limit {
        result["warningsTruncated"] = true.into()
    }
    Ok(result)
}

pub struct DraftResult {
    pub errors: Vec<Value>,
    warnings: Vec<Value>,
    plan_problems: usize,
    skipped: Vec<String>,
}

pub fn check(s: &Snapshot, e: &Event) -> DraftResult {
    let p = &s.plan;
    let index =
        (severity(&p.settings, &s.fail_on, "overlap") != Severity::Off).then(|| s.overlap());
    let (issues, skipped) = draft::validate(p, std::slice::from_ref(e), &s.fail_on, index);
    let mut errors = vec![];
    let mut warnings = vec![];
    let mut plan_problems = 0;
    for issue in issues {
        if p.profile() != crate::Spec::September
            && issue.event != e.path
            && matches!(
                issue.rule.as_deref(),
                Some("historyAlias" | "eventPath" | "replacement")
            )
        {
            errors.push(entry(&issue, true));
        } else if issue.event != e.path {
            plan_problems += usize::from(issue.is_error())
        } else if issue.is_error() {
            errors.push(entry(&issue, false))
        } else {
            warnings.push(entry(&issue, false))
        }
    }
    if !e.key.is_empty()
        && let Some(other) = p
            .events
            .iter()
            .find(|other| other.path != e.path && other.key == e.key)
    {
        errors.push(json!({"path":"event.key","message":format!("Duplicate event key: also used by {}",draft::project_file(p,&other.path))}))
    }
    DraftResult {
        errors,
        warnings,
        plan_problems,
        skipped,
    }
}

pub fn event(s: &Snapshot, args: &Value) -> Result<Value, String> {
    let p = &s.plan;
    require_template(p)?;
    let path = relative(p, text(&args["path"]))?;
    let file = draft::project_file(p, &path);
    let info = status(p, &path);
    let existing = |result: &mut Value| {
        result["replacesExistingFile"] = (info.state != "not-found").into();
        if let Some(ref reason) = info.reason {
            result["existingFileProblem"] = json!(reason)
        }
    };
    let failed = |at: &str, message: &str| {
        let mut result = json!({"valid":false,"localValid":false,"complete":true,"skippedChecks":[],"file":file});
        existing(&mut result);
        result["errors"] = json!([{"path":at,"message":message}]);
        result["warnings"] = json!([]);
        Ok(result)
    };
    let Some(vars) = p.taxonomy.template.as_ref().and_then(|t| t.extract(&path)) else {
        let root = draft::prefix(p);
        return failed(
            "",
            &format!(
                "The file path does not match spec.paths.events.template '{}' (relative to {}), so opentp would not load it",
                p.template(),
                if root.is_empty() {
                    "the project root"
                } else {
                    &root
                }
            ),
        );
    };
    let doc = match parser::parse(text(&args["yaml"])) {
        Ok(doc) => doc,
        Err(e) => return failed("", &e),
    };
    let event = match p.event(&path, &p.events_dir().join(&path), doc, &vars) {
        Ok(e) => e,
        Err(e) => return failed(&e.path, &e.message),
    };
    let checked = check(s, &event);
    let mut result = json!({"valid":checked.errors.is_empty() && checked.skipped.is_empty(),"localValid":checked.errors.is_empty(),"complete":checked.skipped.is_empty(),"skippedChecks":crate::checks::skipped_checks(&checked.skipped),"file":file,"key":event.raw()["key"],"expectedKey":event.expected,"taxonomy":event.taxonomy});
    existing(&mut result);
    result["errors"] = Value::Array(checked.errors);
    result["warnings"] = Value::Array(checked.warnings);
    if !checked.skipped.is_empty() {
        result["note"] = checked
            .skipped
            .into_iter()
            .map(|id| format!("webhook binding '{id}' was not run for a draft"))
            .collect::<Vec<_>>()
            .join("; ")
            .into();
    }
    if checked.plan_problems > 0 {
        result["planProblems"] = checked.plan_problems.into();
        result["planProblemsNote"]="opentp.yaml or dictionaries have problems that are not specific to this event: run validate_plan".into();
    }
    Ok(result)
}
