//! Source-preserving migrations. November requires explicit selection on older plans.
mod analysis;
mod config;
mod december;
mod definitions;
mod edit;
mod presence;
mod report;
mod review;
pub use review::Review;
mod scan;
mod settings;
mod webhooks;
pub use report::{Mode, Outcome};

pub fn cli_range(version: &str) -> String {
    let mut parts = version
        .split('.')
        .map(|s| s.parse::<usize>().unwrap_or_default());
    let major = parts.next().unwrap_or_default();
    let minor = parts.next().unwrap_or_default();
    if major == 0 {
        format!(">=0.{minor} <0.{}", minor + 1)
    } else {
        format!(">={major}.{minor} <{}", major + 1)
    }
}
mod verify;
use crate::{
    JANUARY_VERSION as JAN, NOVEMBER_VERSION as NOV, SEPTEMBER_VERSION as SEP, SPEC_VERSION as DEC,
    config::{TOOL_FILES, files, settings as cli},
};
pub use report::{Change, Finding, PresenceChange, Summary};
use report::{Findings, MERGE_KEY};
use scan::{File, inside, rel};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use verify::Proposed;

enum Failure {
    Usage(String),
    Errors(Vec<Finding>),
}
impl From<Finding> for Failure {
    fn from(e: Finding) -> Self {
        Self::Errors(vec![e])
    }
}
pub fn migrate(root: &Path, cli_config: Option<&Path>, mode: Mode) -> Outcome {
    migrate_reviewed(root, cli_config, mode, false)
}

pub fn migrate_reviewed(
    root: &Path,
    cli_config: Option<&Path>,
    mode: Mode,
    accept_required_values: bool,
) -> Outcome {
    migrate_to(root, cli_config, mode, accept_required_values, false)
}

pub fn migrate_to(
    root: &Path,
    cli_config: Option<&Path>,
    mode: Mode,
    accept_required_values: bool,
    to_november: bool,
) -> Outcome {
    execute(
        root,
        cli_config,
        mode,
        accept_required_values,
        if to_november {
            Route::November
        } else {
            Route::September
        },
        definitions::event,
        |changes| {
            if to_november {
                verify::write_checked(changes, Some(&files::absolute(root)), |_| Ok(()))
            } else {
                verify::write(changes)
            }
        },
    )
}

#[derive(Clone, Copy)]
enum Route<'a> {
    September,
    November,
    December(Option<&'a str>),
}

pub fn migrate_december(
    root: &Path,
    cli_config: Option<&Path>,
    mode: Mode,
    accept: bool,
    preview: Option<&str>,
) -> Outcome {
    let mut result = execute(
        root,
        cli_config,
        mode,
        accept,
        Route::December(preview),
        definitions::event,
        |_| unreachable!("December has its own final writer"),
    );
    result.summary.to = DEC;
    if let Some(review) = &mut result.review
        && result.summary.from != DEC
    {
        review.steps.push(serde_json::json!({"from":NOV,"to":DEC}));
    }
    for line in &mut result.summary.next_steps {
        *line = line.replace("--to 2026-11", "--to 2026-12")
    }
    result
}
type EditFile = fn(
    &File,
    &serde_json::Value,
    &analysis::View,
    &webhooks::Webhooks,
    &mut Findings,
) -> Result<(String, report::Notes), Finding>;
#[cfg(test)]
fn migrate_with(
    root: &Path,
    cli_config: Option<&Path>,
    mode: Mode,
    accept_required_values: bool,
    edit_file: EditFile,
    write: impl FnOnce(&[Proposed]) -> Result<(), Finding>,
) -> Outcome {
    execute(
        root,
        cli_config,
        mode,
        accept_required_values,
        Route::September,
        edit_file,
        write,
    )
}

fn execute(
    root: &Path,
    cli_config: Option<&Path>,
    mode: Mode,
    accept_required_values: bool,
    route: Route<'_>,
    edit_file: EditFile,
    write: impl FnOnce(&[Proposed]) -> Result<(), Finding>,
) -> Outcome {
    let root = files::absolute(root);
    match run(
        &root,
        cli_config,
        mode,
        accept_required_values,
        route,
        edit_file,
        write,
    ) {
        Ok(result) => result,
        Err(Failure::Usage(msg)) => Outcome::usage(mode, msg),
        Err(Failure::Errors(errors)) if !matches!(route, Route::September) => {
            review::blocked(mode, "unknown", errors)
        }
        Err(Failure::Errors(errors)) => Outcome::failed(mode, errors),
    }
}
fn read_settings(
    path: &Path,
    name: &str,
    errors: &mut Vec<Finding>,
) -> Result<Option<File>, Failure> {
    if !path.exists() {
        return Ok(None);
    }
    let file = match File::read(path.into(), name.into()) {
        Ok(file) => file,
        Err(e) => {
            errors.push(e);
            return Ok(None);
        }
    };
    if file.data().get("plan").is_some() {
        return Err(Failure::Usage(
            "migrate edits the plan repository; run it there (opentp.cli.yaml has plan:)".into(),
        ));
    }
    cli::check_shape(&file.doc, cli::LABEL).map_err(Failure::Usage)?;
    Ok(Some(file))
}
fn read_config(root: &Path, errors: &mut Vec<Finding>) -> Result<Option<File>, Failure> {
    let mut names = TOOL_FILES[..2].iter().filter(|s| root.join(s).exists());
    let Some(&name) = names.next() else {
        return Err(Failure::Usage(format!(
            "opentp.yaml not found in {}",
            root.display()
        )));
    };
    if names.next().is_some() {
        return Err(Failure::Usage(format!(
            "Both opentp.yaml and opentp.yml exist in {}; keep one",
            root.display()
        )));
    }
    let mut file = match File::read(root.join(name), name.into()) {
        Ok(file) => file,
        Err(e) => {
            errors.push(e);
            return Ok(None);
        }
    };
    file.kind = "other";
    if !file.data().is_object() {
        return Err(Failure::Usage(format!(
            "{name}: expected a mapping with 'opentp', 'info' and 'spec'"
        )));
    }
    match file.version() {
        "" => Err(Failure::Usage(format!(
            "{name}: missing required field: opentp"
        ))),
        JAN | SEP | NOV | DEC => Ok(Some(file)),
        v => Err(Failure::Usage(format!(
            "This plan uses OpenTrackPlan {v}. Use opentp migrate for {JAN} to {SEP}, --to {NOV} from {JAN} or {SEP}, or --to {DEC} from {JAN}, {SEP} or {NOV}."
        ))),
    }
}
fn dictionary_types(docs: &[File], dir: Option<&Path>) -> HashMap<String, String> {
    let mut types = HashMap::new();
    if let Some(dir) = dir {
        for d in docs
            .iter()
            .filter(|f| f.kind == "dictionary" && inside(Some(dir), &f.abs))
        {
            if let Some(t) = analysis::dictionary_type(d.data()) {
                types
                    .entry(rel(dir, &d.abs.with_extension("")))
                    .or_insert(t);
            }
        }
    }
    types
}
fn select<'a>(
    docs: &'a [File],
    hooks: &mut webhooks::Webhooks,
    findings: &mut Findings,
) -> (Vec<&'a File>, Vec<&'a File>) {
    let mut events = vec![];
    let mut pending = vec![];
    for file in docs {
        let version = file.version();
        if file.kind == "other" {
            if version == JAN {
                let msg = if file.data().get("event").is_some() && file.data().get("dict").is_some()
                {
                    "Has opentp: 2026-01 and both an event and a dict key: not migrated"
                } else {
                    "Has opentp: 2026-01 but no event or dict key: not migrated"
                };
                findings.warn(&file.rel, "", msg);
            }
            continue;
        }
        match version {
            JAN => pending.push(file),
            SEP => hooks.reserve(file.data()),
            v => {
                findings.warn(
                    &file.rel,
                    "opentp",
                    format!("opentp: {v} is not {JAN}: not migrated"),
                );
                continue;
            }
        }
        if file.kind == "event" {
            events.push(file)
        }
    }
    (events, pending)
}

fn run(
    root: &Path,
    explicit: Option<&Path>,
    mode: Mode,
    accept_required_values: bool,
    route: Route<'_>,
    edit_file: EditFile,
    write: impl FnOnce(&[Proposed]) -> Result<(), Finding>,
) -> Result<Outcome, Failure> {
    let mut result = Outcome::empty(mode);
    let mut errors = vec![];
    let cli_path = cli::find(root, explicit)
        .map_err(Failure::Usage)?
        .unwrap_or_else(|| root.join(cli::LABEL));
    let cli_rel = rel(root, &cli_path);
    // The header determines whether to reject linked settings before reading
    // them. Give an application's plan: binding priority over a missing root.
    let config = read_config(root, &mut errors);
    let november = !matches!(route, Route::September)
        || matches!(&config, Ok(Some(f)) if matches!(f.version(),NOV|DEC));
    let cli = if november && (scan::linked(root, &cli_path) || scan::multiple_links(&cli_path)) {
        errors.push(Finding::new(
            &cli_rel,
            "",
            "The selected settings must be an ordinary file inside the plan.",
        ));
        None
    } else {
        read_settings(&cli_path, &cli_rel, &mut errors)?
    };
    let config = config?;
    let from = match config.as_ref().map(File::version) {
        Some(JAN) => JAN,
        Some(SEP) => SEP,
        Some(NOV) => NOV,
        Some(DEC) => DEC,
        _ => "unknown",
    };
    let directory = |name: &str| -> Option<PathBuf> {
        Some(files::join(
            root,
            config.as_ref()?.data()["spec"]["paths"][name]["root"].as_str()?,
        ))
    };
    let events_path = directory("events");
    let dicts_path = directory("dictionaries");
    let events_dir = events_path.as_deref();
    let dicts_dir = dicts_path.as_deref();
    if let Some(dir) = events_dir
        && dir.symlink_metadata().is_err()
        && let Some(file) = &config
    {
        errors.push(file.error(
            "spec.paths.events.root",
            format!("Events directory not found: {}", dir.display()),
        ));
    }
    if november && !errors.is_empty() {
        return Ok(review::blocked(mode, from, errors));
    }
    let Some(config) = config.filter(|_| errors.is_empty()) else {
        return Err(Failure::Errors(errors));
    };
    if config.version() == DEC {
        if matches!(route, Route::November) {
            return Err(Failure::Usage(
                "A December plan cannot be downgraded to November".into(),
            ));
        }
        return Ok(december::current(
            root,
            &config,
            cli.as_ref(),
            &cli_path,
            mode,
            route,
        ));
    }
    let scan = scan::scan(root, &config, &cli_path, events_dir, dicts_dir, november);
    let inputs = review::Inputs {
        route,
        root,
        config: &config,
        cli: cli.as_ref(),
        cli_path: &cli_path,
        docs: &scan.docs,
    };
    if november {
        inputs.inspect(&scan, &mut result);
        if !result.review.as_ref().unwrap().blockers.is_empty() {
            result.warnings.extend(scan.warnings);
            return Ok(review::finalize(result));
        }
    } else if !scan.errors.is_empty() {
        return Err(Failure::Errors(scan.errors));
    }
    let mut findings = Findings {
        warnings: scan.warnings,
        ..Default::default()
    };
    if november && config.version() != JAN {
        return Ok(inputs.finish(result, vec![], findings, accept_required_values, write));
    }
    let mut hooks = webhooks::Webhooks::new(cli.as_ref());
    let previous = config.version() == JAN;
    if !previous {
        hooks.reserve(config.data())
    }
    let (events, pending) = select(&scan.docs, &mut hooks, &mut findings);
    if pending.is_empty() && !previous {
        result.warnings = findings.warnings;
        result.finish();
        return Ok(result);
    }
    let unbound = hooks.references(cli.as_ref());
    result.presence_changes = presence::changes(&config, &events, events_dir);
    let mut legacy_inputs = pending.clone();
    if previous {
        legacy_inputs.push(&config)
    }
    let mut sorted = legacy_inputs.clone();
    sorted.sort_by(|a, b| a.rel.cmp(&b.rel));
    for file in sorted {
        hooks.collect(file)
    }
    hooks.warn(&mut findings);
    if november {
        findings.blockers.extend_from_slice(&hooks.dropped);
    }
    let problems = hooks.problems();
    if !problems.is_empty() {
        return Err(Failure::Errors(problems));
    }
    for file in legacy_inputs {
        for place in &file.doc.merges {
            let path = match file.kind {
                "other" => analysis::moved(place),
                "event" => place.strip_prefix("event.").unwrap_or(place).to_owned(),
                _ => place.clone(),
            };
            findings.manual(&file.rel, &path, MERGE_KEY)
        }
    }
    let (view, converted) = if previous {
        let dicts = dictionary_types(&scan.docs, dicts_dir);
        let analysis = analysis::analyze(&config, &events, events_dir, &dicts, &mut findings);
        let converted = config::migrate(&config, &analysis, &hooks, &mut findings)?;
        result.summary.catalog.fields = analysis.fields.len();
        result.summary.catalog.slots = analysis.slots;
        result.summary.moved_base_fields = converted.moved;
        result.summary.keygen_moved = converted.keygen.is_some();
        (analysis.view, Some(converted))
    } else {
        (analysis::View::from_config(config.data()), None)
    };
    let mut changes = Vec::with_capacity(pending.len() + 2);
    for file in pending {
        let (text, notes) = edit_file(file, config.data(), &view, &hooks, &mut findings)?;
        if text != file.source {
            let dir = if file.kind == "event" {
                events_dir
            } else {
                dicts_dir
            };
            result.changed.push(Change::new(
                &file.rel,
                file.kind,
                !inside(dir, &file.abs),
                notes,
            ));
            changes.push(Proposed::edit(file, text));
        }
    }
    let keygen = converted.as_ref().and_then(|c| c.keygen.as_ref());
    if let Some((text, notes)) = settings::build(cli.as_ref(), keygen, &hooks.added)? {
        let change = Change::new(&cli_rel, "cli-config", false, notes);
        if cli.is_some() {
            result.changed.push(change)
        } else {
            result.created.push(change)
        }
        changes.push(Proposed {
            path: &cli_path,
            rel: &cli_rel,
            original: cli.as_ref(),
            settings: true,
            text,
        });
    }
    if let Some(c) = converted
        && c.text != config.source
    {
        result
            .changed
            .push(Change::new(&config.rel, "config", false, c.notes));
        changes.push(Proposed::edit(&config, c.text));
    }
    if november {
        for id in unbound {
            findings.manual(
                &cli_rel,
                &format!("checks.bindings.{id}"),
                "No webhook binding. Restore the original binding before upgrading.",
            );
        }
        result.summary.webhook_bindings = hooks.added.into_iter().map(|b| b.id).collect();
        return Ok(inputs.finish(result, changes, findings, accept_required_values, write));
    }
    verify::verify(
        root,
        &config,
        cli.as_ref(),
        &cli_path,
        &changes,
        &mut findings,
    )
    .map_err(Failure::Errors)?;
    for id in unbound {
        findings.manual.push(Finding::new(&cli_rel,&format!("checks.bindings.{id}"),format!("The plan refers to the check '{id}' but opentp.cli.yaml does not bind it (an interrupted earlier run?): add its webhook binding")));
    }
    result.warnings = findings.warnings;
    result.summary.webhook_bindings = hooks.added.into_iter().map(|b| b.id).collect();
    if !changes.is_empty() {
        result.manual = findings.manual;
        if mode == Mode::Write && !accept_required_values && !result.presence_changes.is_empty() {
            result.errors.push(config.error(
                "",
                "Optional values would become required. Review the listed fields with --dry-run. Adjust the plan or rerun with --accept-required-values to accept all listed changes.",
            ));
            result.exit_code = 1;
        } else if mode == Mode::Write {
            if let Err(error) = write(&changes) {
                return Ok(Outcome {
                    write_error: true,
                    ..Outcome::failed(mode, vec![error])
                });
            }
            result.summary.written = true;
        }
    }
    result.finish();
    Ok(result)
}

#[cfg(test)]
mod tests;
