use super::{Log, Options, prepare};
use crate::{
    config::files,
    diagnostics::{report, stdout},
    import::{self, Failure, Problem, Proposal},
    revision::Signature,
};
use serde::Serialize;
use std::{collections::HashSet, fs};

#[derive(Serialize)]
struct ImportReport<'a> {
    #[serde(flatten)]
    result: &'a Proposal,
    written: bool,
    #[serde(rename = "writtenFiles")]
    written_files: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    failure: Option<&'a Failure>,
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
    let mut written_files = vec![];
    let mut result = Proposal::default();
    let mut failure = None;
    let guarded = o.expect_preview.is_some();
    let mut apply = || -> Result<(), String> {
        let file = files::absolute(o.import_file.as_deref().ok_or("Missing import file")?);
        let source = fs::read_to_string(&file)
            .map_err(|e| format!("Cannot read {}: {e}", file.display()))?;
        let initial = prepare(o, crate::snapshot::quiet())?;
        let capture = |p: &crate::config::plan::Plan| {
            Signature::capture(p, &o.root, o.cli_config.as_deref(), true)
        };
        let before = capture(&initial)?;
        let mut plan = prepare(o, log)?;
        crate::revision::confine(&plan)?;
        plan.load(log)?;
        result = import::preview(&plan, &source, o.force, &o.fail_on, &before.revision)?;
        let unchanged = || -> Result<bool, String> {
            Ok(capture(&plan)?.revision == before.revision
                && fs::read(&file).map_err(|e| e.to_string())? == source.as_bytes())
        };
        if (guarded && o.expect_preview != result.preview_id) || !unchanged()? {
            failure = Some(Failure::stale(
                "The plan, input or replacement decision changed",
            ));
        } else if result.errors.is_empty() && !o.dry_run {
            failure = import::publish(&plan, &result, &mut written_files, |i| {
                if i == 0 && !unchanged().map_err(Failure::stale)? {
                    return Err(Failure::stale("Inputs changed during staging"));
                }
                Ok(())
            })
            .err();
        }
        Ok(())
    };
    if let Err(e) = apply() {
        if !guarded {
            return Err(e);
        }
        failure = Some(Failure::stale(e));
    }
    if let Some(error) = &failure {
        if error.code == "stale_preview" {
            result.preview_id = None;
            log.error(format!(
                "Stale preview. {}. Review a new dry run before applying.",
                error.detail
            ));
        } else {
            log.error(format!(
                "Cannot import {}: {}",
                error.path.as_deref().unwrap_or("batch"),
                error.detail
            ));
        }
        if written_files.is_empty() {
            log.info("Nothing was written.");
        } else {
            log.error(format!("Already written: {}", written_files.join(", ")));
        }
    }
    let failed = failure.is_some() || !result.errors.is_empty();
    if o.json {
        report(&ImportReport {
            result: &result,
            written: !o.dry_run && !failed,
            written_files: &written_files,
            failure: failure.as_ref(),
        })?;
        return Ok(u8::from(failed));
    }
    if !result.skipped_checks.is_empty() {
        let ids = result
            .skipped_checks
            .iter()
            .filter_map(|s| s["id"].as_str())
            .collect::<Vec<_>>()
            .join(", ");
        log.warn(format!(
            "Local checks only. Skipped webhook checks ({ids})."
        ));
    }
    if failure.is_some() {
        return Ok(1);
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
