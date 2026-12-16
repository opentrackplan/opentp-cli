use super::{Log, Options, prepare};
use crate::{
    config::files,
    diagnostics::{report, stdout},
    import::{self, Problem, Proposal},
};
use serde::Serialize;
use std::{collections::HashSet, fs};

#[derive(Serialize)]
struct ImportReport<'a> {
    #[serde(flatten)]
    result: &'a Proposal,
    written: bool,
}
fn location(problem: &Problem) -> String {
    if problem.document == 0 {
        return problem.path.clone();
    }
    let mut at = format!("document {}", problem.document);
    if let Some(key) = &problem.key {
        at.push_str(&format!(" ({key})"))
    }
    if !problem.path.is_empty() {
        at.push(' ');
        at.push_str(&problem.path)
    }
    at
}

pub(super) fn run(o: &Options, log: Log) -> Result<u8, String> {
    let mut plan = prepare(o, log)?;
    let file = files::absolute(o.import_file.as_deref().ok_or("Missing import file")?);
    let source =
        fs::read_to_string(&file).map_err(|e| format!("Cannot read {}: {e}", file.display()))?;
    plan.load(log)?;
    let result = import::propose(&plan, &source, o.force, &o.fail_on)?;
    let mut written = false;
    if result.errors.is_empty() && !o.dry_run {
        if let Err(e) = import::write(&plan, &result) {
            log.error(e);
            if o.json {
                report(&ImportReport {
                    result: &result,
                    written: false,
                })?
            }
            return Ok(1);
        }
        written = true
    }
    if o.json {
        report(&ImportReport {
            result: &result,
            written,
        })?;
        return Ok(u8::from(!result.errors.is_empty()));
    }
    for (symbol, entries) in [("✗", &result.errors), ("⚠", &result.warnings)] {
        for problem in entries {
            eprintln!("  {symbol} {}: {}", location(problem), problem.message)
        }
    }
    if !result.errors.is_empty() {
        let ids: HashSet<_> = result.errors.iter().map(|p| p.document).collect();
        let detail = if ids.contains(&0) {
            String::new()
        } else {
            format!(" in {} of {} document(s)", ids.len(), result.documents)
        };
        eprintln!(
            "✗ Nothing imported: {} error(s){detail}",
            result.errors.len()
        );
        return Ok(1);
    }
    let mut out = String::new();
    let mut created = 0;
    for event in &result.events {
        let symbol = if event.replaces {
            "~"
        } else {
            created += 1;
            "+"
        };
        out.push_str(&format!("  {symbol} {}  {}\n", event.file, event.key));
    }
    let verb = if o.dry_run {
        "Dry run: would write"
    } else {
        "✓ Wrote"
    };
    let n = result.events.len();
    out.push_str(&format!(
        "{verb} {n} event(s): {created} new, {} replaced\n",
        n - created
    ));
    stdout(&out)?;
    Ok(0)
}
