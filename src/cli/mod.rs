mod args;
mod fix;
mod generate;
mod import;
mod init;
mod migrate;
use crate::{
    SEPTEMBER_VERSION, SPEC_VERSION, VERSION,
    diagnostics::{Log, stdout},
};
pub use args::{Command, CoverageOptions, InitOptions, Options};

const HELP: &str = concat!(include_str!("help.txt"), "\n");

fn usage(message: &str) -> u8 {
    eprintln!(
        "✗ {message}\n{}\nRun 'opentp --help' for the list of commands and options.",
        HELP.lines()
            .find(|line| line.starts_with("Usage:"))
            .expect("usage")
    );
    2
}

pub fn run(args: Vec<String>) -> u8 {
    let options = match Options::from_env(args) {
        Ok(o) => o,
        Err(e) => return usage(&e),
    };
    let log = if matches!(options.command, Command::Help | Command::Version) {
        Log::default()
    } else {
        match Log::new(
            &std::env::var("OPENTP_LOG_LEVEL").unwrap_or_default(),
            options.verbose,
        ) {
            Ok(l) => l,
            Err(e) => return usage(&e),
        }
    };
    match execute(&options, log) {
        Ok(code) => code,
        Err(message) => {
            log.error(message);
            2
        }
    }
}
fn execute(options: &Options, log: Log) -> Result<u8, String> {
    match options.command {
        Command::Help => stdout(
            &HELP
                .replace("{version}", VERSION)
                .replace("{spec}", SPEC_VERSION),
        )?,
        Command::Version => stdout(&format!(
            "opentp v{VERSION} (spec {SPEC_VERSION})\nSchemas: https://opentp.dev/schemas/{SPEC_VERSION}\nAlso reads: 2026-11, {SEPTEMBER_VERSION}\n"
        ))?,
        Command::Validate | Command::Fix => return validate(options, log),
        Command::Coverage => return crate::coverage::run(options, log),
        Command::Match => return crate::matching::run(options, log),
        Command::Overlap => return crate::inspection::run(options, log),
        Command::Diff => return crate::diff::run(options, log),
        Command::Serve => return crate::serve::run(options, log),
        Command::Generate => return generate::run(options, log),
        Command::Import => return import::run(options, log),
        Command::Init => return init::run(options, log),
        Command::Migrate => return migrate::run(options, log),
        Command::Mcp => return crate::mcp::run(options, log),
    }
    Ok(0)
}
use crate::{
    config::{self, plan::Plan},
    diagnostics::{Issue, format, report},
    validation::Validator,
};
use serde::Serialize;

fn prepare(options: &Options, log: Log) -> Result<Plan, String> {
    let root = &options.root;
    let explicit = options.cli_config.as_deref();
    let writer = match options.command {
        Command::Fix => Some("fix"),
        Command::Import => Some("import"),
        Command::Migrate => Some("migrate"),
        _ => None,
    };
    let project = config::application::project_using(
        root,
        explicit,
        writer,
        log,
        config::load,
        options.offline,
    )?;
    let settings = &project.settings;
    if options.command == Command::Generate
        && options.generator.is_none()
        && crate::model::array(&settings.value["generate"]["run"]).is_empty()
    {
        return Err("generate needs a generator name or generate.run entries in opentp.cli.yaml (e.g. opentp generate json)".into());
    }
    if options.command == Command::Fix && !settings.value["keygen"].is_object() {
        return Err("fix needs keygen in opentp.cli.yaml (key generation is a tool setting: add a keygen section with template and transforms)".into());
    }
    let plan = Plan::from_project(project)?;
    if options.offline {
        crate::revision::confine(&plan)?;
    }
    Ok(plan)
}

pub fn open(options: &Options, log: Log) -> Result<Plan, String> {
    let mut plan = prepare(options, log)?;
    plan.load(log)?;
    Ok(plan)
}

#[derive(Serialize)]
struct ValidationReport<'a> {
    success: bool,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    offline: Option<OfflineReport>,
    events: usize,
    errors: Vec<&'a Issue>,
    warnings: Vec<&'a Issue>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OfflineReport {
    local_valid: bool,
    complete: bool,
    skipped_checks: Vec<serde_json::Value>,
}

fn validate(options: &Options, log: Log) -> Result<u8, String> {
    let (plan, mut sources) = crate::locations::capture(options.locations, || open(options, log));
    let mut plan = plan?;
    let mut blocked = Vec::new();
    if options.command == Command::Fix {
        let november = plan.profile() != crate::Spec::September;
        if november {
            let mut preflight = Validator::new(&plan, &[], false);
            preflight.key_checks = false;
            preflight.overlap = config::settings::Severity::Off;
            let invalid = preflight.all().iter().any(Issue::is_error);
            if !invalid {
                blocked = crate::validation::history::issues(plan.events.iter(), true);
            }
            if !invalid && blocked.is_empty() {
                fix::run(&mut plan, log);
                plan.load_events(log)?;
            } else {
                log.error(
                    "Event keys were not fixed. Resolve plan and event history errors first.",
                );
            }
        } else {
            fix::run(&mut plan, log);
        }
    }
    log.debug("Starting validation");
    let mut validator = Validator::new(&plan, &options.fail_on, !options.offline);
    validator.locations = options.locations;
    let mut results = validator.all();
    let skipped = validator.checks.skipped_ids();
    results.extend(blocked);
    let (errors, warnings): (Vec<_>, Vec<_>) = results.iter().partition(|e| e.is_error());
    let events = plan.events.len();
    let success = errors.is_empty() && skipped.is_empty();
    let offline = options.offline.then(|| OfflineReport {
        local_valid: errors.is_empty(),
        complete: skipped.is_empty(),
        skipped_checks: crate::checks::skipped_checks(&skipped),
    });
    if options.json {
        let result = ValidationReport {
            success,
            offline,
            events,
            errors,
            warnings,
        };
        if options.locations {
            let mut json = serde_json::to_value(&result).map_err(|e| e.to_string())?;
            sources.diagnostics(&plan, &mut json, &result.errors, &result.warnings);
            report(&json)?;
        } else {
            report(&result)?;
        }
    } else {
        for issues in [&errors, &warnings] {
            if !issues.is_empty() {
                stdout(&format!("{}\n", format::validation(issues)))?
            }
        }
        if !skipped.is_empty() {
            log.warn(format!("Validation incomplete. Skipped offline webhook checks ({}). Run 'opentp validate' only in a trusted environment.", skipped.join(", ")));
        }
        if success {
            let warning = if warnings.is_empty() {
                String::new()
            } else {
                format!(" warnings={}", warnings.len())
            };
            let summary = if warnings
                .iter()
                .any(|issue| issue.rule.as_deref() == Some(crate::checks::UNMATCHED_EVENT_PATH))
            {
                "Validation passed"
            } else {
                "All events are valid"
            };
            log.info(format!("✓ {summary}{warning} count={events}"))
        } else {
            log.error(format!(
                "Validation failed errorCount={} warningCount={} eventCount={events}",
                errors.len(),
                warnings.len()
            ))
        }
    }
    Ok(u8::from(!success))
}
