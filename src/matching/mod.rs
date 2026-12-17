//! Recognition is the OR of version predicates. Validate every recognized
//! version independently, even when a different key already has a valid hit.
pub mod input;

use crate::{
    checks::{Checks, Kind},
    cli::Options,
    config::plan::Plan,
    diagnostics::{Log, count, report, stdout},
    model::{array, entries, text},
    resolver::Shape,
    snapshot::Snapshot,
    validation::{
        fields::bounded_problems,
        overlap::{Predicate, value_token},
    },
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    fs::File,
    io,
    path::Path,
};

const ISSUE_LIMIT: usize = 100;

pub(crate) fn tokens(hit: &Value) -> HashMap<&str, String> {
    entries(hit)
        .map(|(key, value)| (key.as_str(), value_token(value)))
        .collect()
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub key: String,
    pub version: Option<String>,
    pub current: bool,
    pub deprecated: bool,
    pub unconstrained: bool,
    pub validation: &'static str,
    pub issues: Vec<Value>,
    pub skipped_checks: Vec<Value>,
    pub extra_count: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}
impl Row {
    fn record(&mut self, skipped: bool, issue: Value) {
        let list = if skipped {
            &mut self.skipped_checks
        } else {
            &mut self.issues
        };
        if list.len() < ISSUE_LIMIT {
            list.push(issue);
        } else {
            self.truncated = true;
        }
    }
    fn checks(&mut self, checks: &Checks<'_>, value: &Value, field: &Value, segments: &Value) {
        for (id, params) in entries(&field["checks"]) {
            if params == false {
                continue;
            }
            if matches!(checks.kind(id), Kind::Unknown | Kind::Reserved) || checks.is_webhook(id) {
                self.record(true, json!({"id":id,"segments":segments}));
            } else if !checks
                .run(value, &json!({(id):params}), &Value::Null)
                .is_empty()
            {
                // Rule messages can contain submitted values. Never forward them.
                self.record(false, json!({"code":"check","id":id,"segments":segments}));
            }
        }
    }
}

/// Caller has established membership, including any fixed value or allowed set.
pub(crate) fn validate(
    plan: &Plan,
    key: &str,
    shape: &Shape<'_>,
    predicate: &Predicate,
    hit: &Value,
) -> Row {
    let checks = Checks::new(
        &plan.spec()["checks"],
        &plan.settings["checks"]["bindings"],
        false,
    );
    let mut row = Row {
        key: key.into(),
        version: shape.id().map(str::to_owned),
        current: shape.current(),
        deprecated: shape.deprecated,
        unconstrained: predicate.constrained.is_empty(),
        extra_count: entries(hit)
            .filter(|(k, _)| !shape.fields.contains_key(k.as_str()))
            .count(),
        ..Row::default()
    };
    for (&name, item) in &shape.fields {
        let field = &item.field;
        let v = &hit[name];
        if v.is_null() {
            if shape.required(field) {
                row.record(false, json!({"code":"required","segments":[name]}));
            }
            continue;
        }
        for problem in bounded_problems(v, field, &plan.dicts, ISSUE_LIMIT + 1 - row.issues.len()) {
            let mut segments = vec![json!(name)];
            if let Some(i) = problem
                .suffix
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .and_then(|s| s.parse::<usize>().ok())
            {
                segments.push(json!(i));
            }
            row.record(false, json!({"code":problem.code,"segments":segments}));
            if row.issues.len() == ISSUE_LIMIT && row.truncated {
                break;
            }
        }
        row.checks(&checks, v, field, &json!([name]));
        if field["items"]["checks"].is_object() {
            for (i, item) in array(v).iter().enumerate().filter(|(_, v)| !v.is_null()) {
                row.checks(&checks, item, &field["items"], &json!([name, i]));
            }
        }
    }
    row.validation = if !row.issues.is_empty() {
        "invalid"
    } else if !row.skipped_checks.is_empty() {
        "incomplete"
    } else {
        "valid"
    };
    row
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    target: String,
    current_only: bool,
    pub outcome: &'static str,
    pub recognized_keys: usize,
    valid_keys: usize,
    historical_only: bool,
    pub matches: Vec<Row>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expectation_met: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    expectation_issues: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<&'static str>,
}

pub fn evaluate(
    s: &Snapshot,
    target: &str,
    hit: &Value,
    current_only: bool,
    expected: Option<&str>,
) -> Report {
    let p = &s.plan;
    let tokens = tokens(hit);
    let mut matches = vec![];
    let mut expectation_issues = vec![];
    let mut recognized = HashSet::new();
    let mut valid = HashSet::new();
    let mut current_valid = false;
    let mut incomplete = false;
    let nested: HashSet<_> = entries(hit)
        .flat_map(|(_, item)| entries(item).map(|(k, _)| k.as_str()))
        .collect();
    let mut envelope = false;
    for (key, term) in s.overlap().terms(target) {
        let event = s.by_key(key).expect("validated event");
        let t = &event.resolved(&p.config, &p.dicts).targets[target];
        if current_only && t.current != term.version {
            continue;
        }
        if !nested.is_empty() && !envelope {
            envelope = nested.iter().any(|k| term.predicate.fields.contains(*k));
        }
        if let Some(field) = term.predicate.mismatch(&tokens) {
            if expected == Some(key) {
                expectation_issues.push(json!({"version":t.versioned.then_some(&term.version),"code":"identity","segments":[field]}));
            }
            continue;
        }
        let shape = Shape::new(p, t, &t.versions[&term.version]);
        let row = validate(p, key, &shape, &term.predicate, hit);
        recognized.insert(key);
        if row.validation == "valid" {
            valid.insert(key);
            current_valid |= row.current;
        }
        incomplete |= row.validation == "incomplete";
        matches.push(row);
    }
    let outcome = match recognized.len() {
        0 => "unmatched",
        1 if !valid.is_empty() => "matched",
        1 if incomplete => "incomplete",
        1 => "invalid",
        _ => "ambiguous",
    };
    let expectation_met = expected.map(|key| outcome == "matched" && valid.contains(key));
    if expected.is_some_and(|k| recognized.contains(k)) {
        expectation_issues.clear();
    } else if expected.is_some() && expectation_issues.is_empty() {
        expectation_issues.push(json!({"code":"uncoveredTarget","segments":[]}));
    }
    Report {
        target: target.into(),
        current_only,
        outcome,
        recognized_keys: recognized.len(),
        valid_keys: valid.len(),
        historical_only: !valid.is_empty() && !current_valid,
        matches,
        expectation_met,
        expectation_issues,
        hint: envelope.then_some(
            "Nested fields resemble plan fields. Supply the logical object without a tracker envelope.",
        ),
    }
}
impl Report {
    pub fn success(&self) -> bool {
        self.outcome == "matched" && self.expectation_met != Some(false)
    }
    fn render(&self) -> String {
        let mut out = format!(
            "{}  {}  {}  {}  {}\n",
            self.target,
            self.outcome.to_uppercase(),
            count(self.recognized_keys, "recognized key"),
            count(self.valid_keys, "valid key"),
            count(self.matches.len(), "version")
        );
        let mut last = None;
        for row in &self.matches {
            if last != Some(&row.key) {
                let _ = writeln!(out, "  {}", row.key);
                last = Some(&row.key);
            }
            let _ = write!(
                out,
                "    {}  {}",
                row.version.as_deref().unwrap_or("unversioned"),
                row.validation
            );
            if row.current {
                out.push_str("  current");
            }
            if row.deprecated {
                out.push_str("  deprecated");
            }
            if row.unconstrained {
                out.push_str("  recognizes every hit");
            }
            if row.extra_count > 0 {
                let _ = write!(out, "  {}", count(row.extra_count, "extra field"));
            }
            out.push('\n');
            for issue in &row.issues {
                let _ = writeln!(
                    out,
                    "      {} {} {}",
                    issue["segments"],
                    text(&issue["code"]),
                    text(&issue["id"])
                );
            }
            for issue in &row.skipped_checks {
                let _ = writeln!(
                    out,
                    "      {} skipped check {}",
                    issue["segments"],
                    text(&issue["id"])
                );
            }
            if row.truncated {
                out.push_str("      Further issues omitted\n");
            }
        }
        if self.historical_only {
            out.push_str("Only historical versions are valid.\n");
        }
        if let Some(met) = self.expectation_met {
            out.push_str(if met {
                "Expectation met\n"
            } else {
                "Expectation failed\n"
            });
            for reason in &self.expectation_issues {
                let _ = writeln!(
                    out,
                    "  {} {} {}",
                    reason["version"],
                    reason["segments"],
                    text(&reason["code"])
                );
            }
        }
        if let Some(hint) = self.hint {
            let _ = writeln!(out, "{hint}");
        }
        out
    }
}
pub(crate) fn run(o: &Options, log: Log) -> Result<u8, String> {
    let s = Snapshot::inspect(o, log)?;
    let target = match o.target.as_deref() {
        Some(id) => {
            s.check_target(id)?;
            id
        }
        None if s.plan.bases.len() == 1 => s.plan.bases.first().unwrap().0.as_str(),
        None => return Err("Specify --target for a plan with multiple targets".into()),
    };
    let expected = o.expect.as_deref().map(|k| s.canonical(k)).transpose()?;
    let file = o.hit.as_deref().ok_or("Missing JSON hit")?;
    let hit = if file == Path::new("-") {
        input::read(io::stdin().lock())?
    } else {
        input::read(File::open(file).map_err(|e| format!("Cannot open hit file: {e}"))?)?
    };
    let result = evaluate(&s, target, &hit, o.current_only, expected);
    if o.json {
        report(&result)?;
    } else {
        stdout(&result.render())?;
    }
    Ok(u8::from(!result.success()))
}
