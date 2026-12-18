//! The detailed path collects bounded, redacted issues. The aggregate path
//! only needs the verdict, so it never constructs JSON diagnostics.
use super::{ISSUE_LIMIT, Row};
use crate::{
    checks::{Checks, Kind},
    config::plan::Plan,
    model::{array, entries},
    resolver::Shape,
    validation::{fields::bounded_problems, overlap::Predicate},
};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Verdict {
    #[default]
    Valid,
    Incomplete,
    Invalid,
}
impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Incomplete => "incomplete",
            Self::Invalid => "invalid",
        }
    }
}

#[derive(Default)]
struct Assessment<'a> {
    row: Option<&'a mut Row>,
    verdict: Verdict,
}
impl Assessment<'_> {
    fn record(&mut self, skipped: bool, issue: impl FnOnce() -> Value) {
        if !skipped {
            self.verdict = Verdict::Invalid;
        } else if self.verdict == Verdict::Valid {
            self.verdict = Verdict::Incomplete;
        }
        let Some(row) = &mut self.row else { return };
        let list = if skipped {
            &mut row.skipped_checks
        } else {
            &mut row.issues
        };
        if list.len() < ISSUE_LIMIT {
            list.push(issue());
        } else {
            row.truncated = true;
        }
    }

    fn checks(
        &mut self,
        checks: &Checks<'_>,
        value: &Value,
        field: &Value,
        name: &str,
        index: Option<usize>,
    ) {
        let segments = || index.map_or_else(|| json!([name]), |i| json!([name, i]));
        for (id, params) in entries(&field["checks"]) {
            if params == false {
                continue;
            }
            if matches!(checks.kind(id), Kind::Unknown | Kind::Reserved) || checks.is_webhook(id) {
                self.record(true, || json!({"id":id,"segments":segments()}));
            } else if !checks
                .run(value, &json!({(id):params}), &Value::Null)
                .is_empty()
            {
                // Rule messages can contain submitted values. Never forward them.
                self.record(
                    false,
                    || json!({"code":"check","id":id,"segments":segments()}),
                );
            }
        }
    }
}

pub(crate) fn assess(
    plan: &Plan,
    shape: &Shape<'_>,
    hit: &Value,
    row: Option<&mut Row>,
) -> Verdict {
    let checks = Checks::new(
        &plan.spec()["checks"],
        &plan.settings["checks"]["bindings"],
        false,
    );
    let mut result = Assessment {
        row,
        ..Default::default()
    };
    for (&name, item) in &shape.fields {
        let field = &item.field;
        let v = &hit[name];
        if v.is_null() {
            if shape.required(field) {
                result.record(false, || json!({"code":"required","segments":[name]}));
            }
        } else {
            let limit = result
                .row
                .as_ref()
                .map_or(1, |r| ISSUE_LIMIT + 1 - r.issues.len());
            for problem in bounded_problems(v, field, &plan.dicts, limit) {
                result.record(false, || {
                    let mut segments = vec![json!(name)];
                    if let Some(i) = problem
                        .suffix
                        .strip_prefix('[')
                        .and_then(|s| s.strip_suffix(']'))
                        .and_then(|s| s.parse::<usize>().ok())
                    {
                        segments.push(json!(i));
                    }
                    json!({"code":problem.code,"segments":segments})
                });
                if result
                    .row
                    .as_ref()
                    .is_none_or(|r| r.issues.len() == ISSUE_LIMIT && r.truncated)
                {
                    break;
                }
            }
            if result.row.is_none() && result.verdict == Verdict::Invalid {
                break;
            }
            result.checks(&checks, v, field, name, None);
            if field["items"]["checks"].is_object() {
                for (i, item) in array(v).iter().enumerate().filter(|(_, v)| !v.is_null()) {
                    result.checks(&checks, item, &field["items"], name, Some(i));
                }
            }
        }
        if result.row.is_none() && result.verdict == Verdict::Invalid {
            break;
        }
    }
    result.verdict
}

/// Caller has established membership, including fixed values and allowed sets.
pub(super) fn detailed(
    plan: &Plan,
    key: &str,
    shape: &Shape<'_>,
    predicate: &Predicate,
    hit: &Value,
) -> (Row, Verdict) {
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
    let verdict = assess(plan, shape, hit, Some(&mut row));
    row.validation = verdict.label();
    (row, verdict)
}
