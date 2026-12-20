//! Preflight every proposed YAML file and validate the resulting in-memory plan.
//! Reads use the proposed contents even when a file has another symlink name.
//! No key rewriting, webhooks or overlap comparisons run. November also
//! validates the local key generator and tracker settings.
use super::{
    edit,
    report::{Finding, Findings, MERGE_KEY},
    scan::{File, rel},
};
use crate::{
    VERSION,
    config::{
        self, files,
        plan::Plan,
        settings::{self, LABEL, Severity},
    },
    diagnostics::Log,
    parser::{self, Document},
    validation::Validator,
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

pub struct Proposed<'a> {
    pub path: &'a Path,
    pub rel: &'a str,
    pub original: Option<&'a File>,
    pub text: String,
    pub settings: bool,
}
impl<'a> Proposed<'a> {
    pub fn edit(file: &'a File, text: String) -> Self {
        Self {
            path: &file.abs,
            rel: &file.rel,
            original: Some(file),
            settings: false,
            text,
        }
    }
    fn check(&self) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        if let Some(old) = self.original {
            if fs::canonicalize(self.path)? != old.real
                || fs::read(self.path)? != old.source.as_bytes()
            {
                return Err(Error::other("file changed since it was read"));
            }
            if fs::metadata(self.path)?.permissions().readonly() {
                return Err(Error::new(ErrorKind::PermissionDenied, "file is read-only"));
            }
        } else if self.path.symlink_metadata().is_ok() {
            return Err(Error::new(
                ErrorKind::AlreadyExists,
                "file appeared during migration",
            ));
        }
        Ok(())
    }
}
pub fn write(changes: &[Proposed]) -> Result<(), Finding> {
    write_with(changes, |_| Ok(()))
}

fn rollback<'a>(prior: &'a [Proposed], root: Option<&Path>) -> Vec<&'a str> {
    let mut failed = vec![];
    // Keep the new settings as a recovery source if a concurrent edit
    // prevents restoring an event containing its former binding.
    for change in prior
        .iter()
        .rev()
        .filter(|c| !c.settings)
        .chain(prior.iter().filter(|c| c.settings))
    {
        if change.settings && !failed.is_empty() {
            failed.push(change.rel);
            continue;
        }
        if root.is_some_and(|r| {
            super::scan::linked(r, change.path) || super::scan::multiple_links(change.path)
        }) {
            failed.push(change.rel);
            continue;
        }
        let Some(old) = change.original else {
            // Only a new settings file can be created. Preserve any concurrent edit.
            if !change.settings
                || fs::read(change.path).ok().as_deref() != Some(change.text.as_bytes())
                || fs::remove_file(change.path).is_err()
            {
                failed.push(change.rel);
            }
            continue;
        };
        if fs::canonicalize(change.path).ok().as_ref() != Some(&old.real)
            || parser::write::checked(
                change.path,
                Some(change.text.as_bytes()),
                old.source.as_bytes(),
            )
            .is_err()
        {
            failed.push(change.rel);
        }
    }
    failed
}
pub(super) fn write_with(
    changes: &[Proposed],
    before_write: impl FnMut(usize) -> std::io::Result<()>,
) -> Result<(), Finding> {
    write_checked(changes, None, before_write)
}

pub(super) fn write_checked(
    changes: &[Proposed],
    root: Option<&Path>,
    mut before_write: impl FnMut(usize) -> std::io::Result<()>,
) -> Result<(), Finding> {
    let check_destination = |item: &Proposed| {
        if root.is_some_and(|r| {
            super::scan::linked(r, item.path) || super::scan::multiple_links(item.path)
        }) {
            return Err(std::io::Error::other(
                "unsafe or shared migration destination",
            ));
        }
        item.check()
    };
    for item in changes {
        check_destination(item)
            .map_err(|e| Finding::new(item.rel, "", format!("Cannot migrate this file ({e})")))?;
    }
    // A changed settings file can be the sole remaining copy of a webhook.
    // Stage it before the first event is replaced. Its name is recognizable
    // for recovery even if the OS terminates us without running destructors.
    let mut settings = changes
        .iter()
        .find(|c| c.settings)
        .map(|c| {
            parser::write::Prepared::new(
                c.path,
                c.original.map(|f| f.source.as_bytes()),
                c.text.as_bytes(),
                ".opentp-migrate-settings-",
            )
            .map_err(|e| {
                Finding::new(
                    c.rel,
                    "",
                    format!("Cannot stage the migrated settings ({e})"),
                )
            })
        })
        .transpose()?;
    for (i, item) in changes.iter().enumerate() {
        let result = before_write(i).and_then(|_| {
            if root.is_some() {
                check_destination(item)?;
            }
            if item.settings {
                settings
                    .as_mut()
                    .expect("one staged settings file")
                    .commit()?;
                // Recovery now uses the installed file, not a consumed staging path.
                settings = None;
                Ok(())
            } else {
                let before = item.original.map(|file| file.source.as_bytes());
                parser::write::checked(item.path, before, item.text.as_bytes())
            }
        });
        if let Err(e) = result {
            // September can resume under its old header. November rejects
            // mixed headers, so also restore settings if the last write fails.
            let prior = &changes[..i];
            let message = if root.is_none() && prior.iter().any(|c| c.settings) {
                "the migrated files and settings are in place, run opentp migrate again".into()
            } else {
                let failed = rollback(prior, root);
                if failed.is_empty() {
                    "no migration changes were kept".into()
                } else {
                    let mut reason = format!(
                        "could not restore {}, review these files before retrying",
                        failed.join(", ")
                    );
                    // A concurrent edit can prevent rollback. Keep the staged
                    // bindings when an event no longer holds the original hook.
                    if let Some(staged) = settings.take() {
                        match staged.keep() {
                            Ok(path) => reason.push_str(&format!(
                                ". Recover settings from {}",
                                files::quoted(&path)
                            )),
                            Err(e) => reason
                                .push_str(&format!(". Could not keep the staged settings ({e})")),
                        }
                    }
                    reason
                }
            };
            return Err(Finding::new(
                item.rel,
                "",
                format!("Cannot write this file ({e}): {message}"),
            ));
        }
    }
    Ok(())
}
fn lines(error: &str) -> impl Iterator<Item = &str> {
    error
        .split("\n✗ ")
        .map(|s| s.strip_prefix("opentp.cli.yaml: ").unwrap_or(s))
}

pub fn verify(
    root: &Path,
    config: &File,
    cli: Option<&File>,
    cli_abs: &Path,
    changes: &[Proposed],
    findings: &mut Findings,
) -> Result<Plan, Vec<Finding>> {
    let mut invalid = vec![];
    let mut proposed = HashMap::with_capacity(changes.len());
    let mut real = HashMap::with_capacity(changes.len());
    for (i, c) in changes.iter().enumerate() {
        match parser::parse(&c.text) {
            Err(e) => invalid.extend(edit::broken(c.rel, c.original, &c.text, &e)),
            Ok(doc) => {
                proposed.insert(c.path, (i, Some(doc)));
                if let Some(old) = c.original {
                    real.insert(old.real.as_path(), c.path);
                }
            }
        }
    }
    if !invalid.is_empty() {
        return Err(invalid);
    }
    let existing = |file: &File| Document {
        value: file.data().clone(),
        merges: file.doc.merges.clone(),
        root: None,
    };
    let doc = proposed
        .remove(config.abs.as_path())
        .and_then(|(_, doc)| doc)
        .unwrap_or_else(|| existing(config));
    if let Err(e) = config::check_plan(&doc.value, None) {
        return Err(vec![config.error(
            "",
            format!(
                "The migrated file cannot be loaded ({e}): fix it and run opentp migrate again"
            ),
        )]);
    }
    let cli_rel = rel(root, cli_abs);
    let mut options = json!({});
    if let Some(settings) = proposed
        .remove(cli_abs)
        .and_then(|(_, doc)| doc)
        .or_else(|| cli.map(existing))
    {
        if let Err(e) = settings::check_shape(&settings, LABEL) {
            return Err(lines(&e).map(|p|Finding::new(&cli_rel,"",format!("The migrated file is not valid ({p}): fix what migrate copies into it and run opentp migrate again"))).collect());
        }
        options = settings.value;
        if let Err(e) = settings::check(&options, doc.value["opentp"].as_str(), VERSION, false) {
            findings
                .manual
                .extend(lines(&e).map(|p| Finding::new(&cli_rel, "", p)));
        }
        if crate::Spec::of(&doc.value) == crate::Spec::September
            && let Some(map) = options.as_object_mut()
        {
            map.remove("tracker");
            map.remove("keygen");
        }
    }
    let mut plan = Plan::from_documents(root, doc, options, Some(cli_abs.to_owned()), None);
    let quiet = Log::new("fatal", false).expect("known level");
    plan.load_with(quiet, &mut |path| {
        let key = if proposed.contains_key(path) {
            Some(path)
        } else {
            fs::canonicalize(path)
                .ok()
                .and_then(|p| real.get(p.as_path()).copied())
        };
        if let Some((i, document)) = key.and_then(|k| proposed.get_mut(k)) {
            if let Some(doc) = document.take() {
                return Ok(doc);
            }
            return parser::parse(&changes[*i].text);
        }
        config::read(path)
    })
    .map_err(|e| vec![Finding::internal(&config.rel, e)])?;
    let events = plan.events_dir();
    let dicts = plan.dictionaries_dir();
    let mut validator = Validator::new(&plan, &[], false);
    validator.overlap = Severity::Off;
    validator.unmatched_event_path = Severity::Off;
    findings.manual.extend(
        validator
            .checks
            .binding_problems()
            .into_iter()
            .map(|m| Finding::new(&cli_rel, "", m)),
    );
    let merges: HashSet<_> = findings
        .manual
        .iter()
        .filter(|p| p.message == MERGE_KEY)
        .map(|p| p.file.clone())
        .collect();
    for issue in validator
        .all()
        .into_iter()
        .filter(|e| e.severity == "error")
    {
        let file = match issue.event.as_str() {
            "opentp.yaml" => config.rel.clone(),
            "opentp.cli.yaml" => cli_rel.clone(),
            path if plan.profile() == crate::Spec::December
                && root.join(path).starts_with(plan.types_dir()) =>
            {
                path.to_owned()
            }
            path => {
                if let Some(name) = path.strip_prefix("dictionaries/")
                    && let Some(dir) = &dicts
                {
                    rel(root, &dir.join(name))
                } else {
                    rel(root, &events.join(path))
                }
            }
        };
        if !merges.contains(&file) || !issue.path.ends_with("<<") {
            findings
                .manual
                .push(Finding::new(&file, &issue.path, issue.message))
        }
    }
    Ok(plan)
}
