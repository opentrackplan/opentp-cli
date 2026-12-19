//! Recognition is the OR of version predicates. Validate every recognized
//! version independently, even when a different key already has a valid hit.
pub mod input;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod prepared;
#[cfg(test)]
mod tests;
mod validate;
pub(crate) use validate::Verdict;

#[cfg(not(target_arch = "wasm32"))]
use crate::{
    cli::Options,
    diagnostics::{Log, count, report, stdout},
    model::text,
};
use crate::{
    config::plan::Plan,
    model::entries,
    resolver::{Shape, Target},
    snapshot::Snapshot,
    validation::overlap::{Predicate, VersionPredicate, value_token},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[cfg(not(target_arch = "wasm32"))]
use std::{fmt::Write, fs::File, io, path::Path};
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
pub(crate) fn validate(
    plan: &Plan,
    key: &str,
    shape: &Shape<'_>,
    predicate: &Predicate,
    hit: &Value,
) -> Row {
    validate::detailed(plan, key, shape, predicate, hit).0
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

#[derive(Clone, Copy, Default)]
struct Selection<'a> {
    current_only: bool,
    expected: Option<&'a str>,
    details: bool,
    exhaustive: bool,
}

#[derive(Default)]
struct ResultSet {
    recognized: usize,
    valid: usize,
    current_valid: bool,
    incomplete: bool,
    expected_recognized: bool,
    expected_valid: bool,
    expectation_issues: Vec<Value>,
    envelope: bool,
}
impl ResultSet {
    fn outcome(&self) -> &'static str {
        match self.recognized {
            0 => "unmatched",
            1 if self.valid > 0 => "matched",
            1 if self.incomplete => "incomplete",
            1 => "invalid",
            _ => "ambiguous",
        }
    }
}

/// Both collectors visit the same ordered versions. A hit can pass several
/// versions of a key, so count transitions between keys instead of rows.
fn visit<'s>(
    s: &'s Snapshot,
    target: &str,
    hit: &Value,
    mode: Selection<'_>,
    mut collect: impl FnMut(&'s str, &'s Target, &'s VersionPredicate) -> Verdict,
) -> ResultSet {
    let mut result = ResultSet::default();
    let mut last_key = None;
    let mut last_valid = None;
    let nested: HashSet<_> = if mode.details {
        entries(hit)
            .flat_map(|(_, item)| entries(item).map(|(k, _)| k.as_str()))
            .collect()
    } else {
        HashSet::new()
    };
    // These two diagnostics depend on rejected versions as well.
    let exhaustive = mode.exhaustive || mode.expected.is_some() || !nested.is_empty();
    let (tokens, candidates) = s.overlap().point(target, hit, exhaustive);
    for (key, term) in candidates {
        let expected = mode.expected == Some(key);
        let mismatch = term.predicate.mismatch(&tokens);
        if mismatch.is_some() && !expected && (nested.is_empty() || result.envelope) {
            continue;
        }
        let event = s.by_key(key).expect("validated event");
        let t = &event.resolved(&s.plan.config, &s.plan.dicts).targets[target];
        if mode.current_only && t.current != term.version {
            continue;
        }
        if !result.envelope {
            result.envelope = nested.iter().any(|k| term.predicate.fields.contains(*k));
        }
        if let Some(field) = mismatch {
            if expected {
                result.expectation_issues.push(json!({"version":t.versioned.then_some(&term.version),"code":"identity","segments":[field]}));
            }
            continue;
        }
        let verdict = collect(key, t, term);
        if last_key != Some(key) {
            result.recognized += 1;
            last_key = Some(key);
        }
        result.expected_recognized |= expected;
        if verdict == Verdict::Valid {
            if last_valid != Some(key) {
                result.valid += 1;
                last_valid = Some(key);
            }
            result.current_valid |= t.current == term.version;
            result.expected_valid |= expected;
        }
        result.incomplete |= verdict == Verdict::Incomplete;
    }
    result
}

pub fn evaluate(
    s: &Snapshot,
    target: &str,
    hit: &Value,
    current_only: bool,
    expected: Option<&str>,
) -> Report {
    detailed(
        s,
        target,
        hit,
        Selection {
            current_only,
            expected,
            details: true,
            exhaustive: false,
        },
    )
}

fn detailed(s: &Snapshot, target: &str, hit: &Value, mode: Selection<'_>) -> Report {
    let mut matches = vec![];
    let mut result = visit(s, target, hit, mode, |key, t, term| {
        let shape = Shape::new(&s.plan, t, &t.versions[&term.version]);
        let (row, verdict) = validate::detailed(&s.plan, key, &shape, &term.predicate, hit);
        matches.push(row);
        verdict
    });
    let outcome = result.outcome();
    let expectation_met = mode
        .expected
        .map(|_| outcome == "matched" && result.expected_valid);
    if result.expected_recognized {
        result.expectation_issues.clear();
    } else if mode.expected.is_some() && result.expectation_issues.is_empty() {
        result
            .expectation_issues
            .push(json!({"code":"uncoveredTarget","segments":[]}));
    }
    Report {
        target: target.into(),
        current_only: mode.current_only,
        outcome,
        recognized_keys: result.recognized,
        valid_keys: result.valid,
        historical_only: result.valid > 0 && !result.current_valid,
        matches,
        expectation_met,
        expectation_issues: result.expectation_issues,
        hint: result.envelope.then_some(
            "Nested fields resemble plan fields. Supply the logical object without a tracker envelope.",
        ),
    }
}
impl Report {
    pub fn success(&self) -> bool {
        self.outcome == "matched" && self.expectation_met != Some(false)
    }
    #[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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
