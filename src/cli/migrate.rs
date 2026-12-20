use super::Options;
use crate::{
    diagnostics::{Log, report, stdout},
    migrate::{self, Change, Finding, Mode, Outcome, PresenceChange, Summary},
};
use indexmap::IndexMap;
use serde::Serialize;

#[derive(Serialize)]
struct Document<'a> {
    changed: &'a [Change],
    created: &'a [Change],
    warnings: &'a [Finding],
    #[serde(
        rename = "presenceChanges",
        skip_serializing_if = "<[PresenceChange]>::is_empty"
    )]
    presence_changes: &'a [PresenceChange],
    manual: &'a [Finding],
    summary: &'a Summary,
    #[serde(flatten)]
    review: Option<&'a migrate::Review>,
    #[serde(skip_serializing_if = "<[Finding]>::is_empty")]
    errors: &'a [Finding],
}

fn place(f: &Finding) -> String {
    if f.path.is_empty() {
        f.file.clone()
    } else {
        format!("{}: {}", f.file, f.path)
    }
}
fn grouped(list: &[Finding], log: Log, warn: bool, verbose: bool) {
    let mut groups = IndexMap::<&str, Vec<_>>::new();
    for item in list {
        groups.entry(&item.message).or_default().push(item)
    }
    let print = |s: String| if warn { log.warn(s) } else { log.error(s) };
    for (message, group) in groups {
        if group.len() == 1 {
            print(format!("{}: {message}", place(group[0])));
        } else {
            print(format!("{message} ({} places)", group.len()));
            let limit = if verbose { group.len() } else { 10 };
            for item in group.iter().take(limit) {
                eprintln!("    {}", place(item))
            }
            if group.len() > limit {
                eprintln!("    ... and {} more", group.len() - limit)
            }
        }
    }
}
fn human(out: &Outcome, log: Log, verbose: bool) -> Result<(), String> {
    if !out.presence_changes.is_empty() {
        log.warn("Optional values in 2026-01 that become required in 2026-09:");
        for change in &out.presence_changes {
            eprintln!(
                "    {}: {} ({})",
                change.file,
                change.path,
                change.targets.join(", ")
            );
        }
        if out.summary.mode != Mode::Write {
            log.warn("Writing these changes requires --accept-required-values or a correction in the source plan.");
        }
    }
    if let Some(review) = &out.review {
        if let Some(ref december) = review.december {
            log.info(format!("Review ID: {}", december.preview_id));
            for item in &december.files {
                log.info(format!("{} -> {}", item.source, item.destination))
            }
            for item in &december.api_changes {
                log.warn(format!("{}: {}", item.file, item.message))
            }
        }
        for delta in &review.semantic_changes {
            log.warn(format!("{}: {}", place(delta), delta.message));
        }
        if !review.blockers.is_empty() {
            grouped(&out.warnings, log, true, verbose);
            grouped(&review.blockers, log, false, true);
            log.error("Migration blocked. Resolve these findings and repeat the preview. No files were written.");
            return Ok(());
        }
    }
    if !out.errors.is_empty() {
        grouped(&out.warnings, log, true, verbose);
        log.error(if out.write_error {
            "Migration could not be completed:"
        } else {
            "Nothing was migrated (no file was written):"
        });
        for e in &out.errors {
            eprintln!("    {}: {}", place(e), e.message)
        }
        if let Some(recovery) = out.review.as_ref().and_then(|r| r.recovery.as_deref()) {
            log.error(recovery);
        }
        return Ok(());
    }
    let changes = out.changed.iter().chain(&out.created);
    let list = changes
        .clone()
        .map(|c| format!("{}\n", c.file))
        .collect::<String>();
    stdout(&list)?;
    if verbose {
        for c in changes {
            let outside = if c.outside_roots {
                " outsideRoots=true"
            } else {
                ""
            };
            log.debug(format!(
                "{} changes={}{outside}",
                c.file,
                serde_json::json!(c.changes)
            ));
        }
    }
    grouped(&out.warnings, log, true, verbose);
    let s = &out.summary;
    if out.nothing_to_migrate {
        log.info(format!("✓ Nothing to migrate: the plan is on {}", s.to));
        return Ok(());
    }
    let outside = out
        .changed
        .iter()
        .filter(|c| c.outside_roots)
        .map(|c| c.file.as_str())
        .collect::<Vec<_>>();
    if !outside.is_empty() {
        log.info(format!(
            "Migrated outside the events and dictionaries roots: {}",
            outside.join(", ")
        ))
    }
    if s.moved_base_fields > 0 {
        log.info(format!(
            "{} base fields moved to spec.targets.all.schema (still part of every event)",
            s.moved_base_fields
        ))
    }
    if s.catalog.fields > 0 {
        let slots = if s.catalog.slots.is_empty() {
            String::new()
        } else {
            format!(
                " (added to complete slot families: {})",
                s.catalog.slots.join(", ")
            )
        };
        log.info(format!(
            "{} fields in the catalog spec.events.payload.schema{slots}",
            s.catalog.fields
        ));
    }
    if !s.webhook_bindings.is_empty() {
        log.info(format!(
            "Webhook checks bound in opentp.cli.yaml: {}",
            s.webhook_bindings.join(", ")
        ))
    }
    if s.manual > 0 {
        log.error(format!(
            "{} problems to fix by hand (opentp validate will report them):",
            s.manual
        ));
        grouped(&out.manual, log, false, verbose);
    }
    let counts = format!(
        "changed={} created={} warnings={} manual={}",
        s.changed, s.created, s.warnings, s.manual
    );
    match s.mode {
        Mode::Check => {
            log.error(format!(
                "Migration to {} needed (run opentp migrate{}) {counts}",
                s.to,
                if out.review.is_some() {
                    " --to 2026-11"
                } else {
                    ""
                }
            ));
            return Ok(());
        }
        Mode::DryRun => log.info(format!(
            "✓ Dry run (nothing written): migration to {} {counts}",
            s.to
        )),
        Mode::Write => log.info(format!("✓ Migrated to {} {counts}", s.to)),
    }
    eprintln!("Next steps:");
    for (i, step) in s.next_steps.iter().enumerate() {
        eprintln!("  {}. {step}", i + 1)
    }
    Ok(())
}
pub fn run(o: &Options, log: Log) -> Result<u8, String> {
    let mode = if o.check {
        Mode::Check
    } else if o.dry_run {
        Mode::DryRun
    } else {
        Mode::Write
    };
    if o.expect_preview.is_some() && !o.to_december {
        return Err("--expect-preview requires migrate --to 2026-12".into());
    }
    let out = if o.to_december {
        migrate::migrate_december(
            &o.root,
            o.cli_config.as_deref(),
            mode,
            o.accept_required_values,
            o.expect_preview.as_deref(),
        )
    } else {
        migrate::migrate_to(
            &o.root,
            o.cli_config.as_deref(),
            mode,
            o.accept_required_values,
            o.to_november,
        )
    };
    if let Some(message) = &out.usage_error {
        for line in message.lines() {
            log.error(line)
        }
    } else if o.json {
        report(&Document {
            changed: &out.changed,
            created: &out.created,
            warnings: &out.warnings,
            presence_changes: &out.presence_changes,
            manual: &out.manual,
            summary: &out.summary,
            review: out.review.as_ref(),
            errors: &out.errors,
        })?;
    } else {
        human(&out, log, o.verbose)?
    }
    Ok(out.exit_code)
}
