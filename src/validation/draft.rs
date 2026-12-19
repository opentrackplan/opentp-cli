//! Drafts share parsing, taxonomy, tracker and validation rules with files.
//! Draft checks always stay local.
use crate::{
    config::{files, plan::Plan, settings::Severity},
    diagnostics::Issue,
    model::Event,
    parser::Document,
    validation::{Validator, overlap::OverlapIndex},
};

pub fn relative(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['/', '\\'])
        && !(name.as_bytes()[0].is_ascii_alphabetic() && name.as_bytes().get(1) == Some(&b':'))
        && !name.split(['/', '\\']).any(|s| s == "..")
}
pub fn prefix(plan: &Plan) -> String {
    let base = files::absolute(&plan.root);
    let events = files::absolute(&plan.events_dir());
    files::slash(&files::relative(&base, &events))
}
pub fn project_file(plan: &Plan, relative: &str) -> String {
    let root = prefix(plan);
    if root.is_empty() {
        relative.into()
    } else {
        format!("{root}/{relative}")
    }
}
pub fn event_path(plan: &Plan, file: &str) -> String {
    let norm = file.replace('\\', "/");
    let norm = norm.strip_prefix("./").unwrap_or(&norm);
    let root = prefix(plan);
    if !root.is_empty()
        && let Some(s) = norm.strip_prefix(&format!("{root}/"))
    {
        return s.into();
    }
    norm.into()
}
pub fn load(plan: &Plan, path: &str, doc: Document) -> Option<Result<Event, Issue>> {
    let values = plan.taxonomy.template.as_ref()?.extract(path)?;
    Some(plan.event(
        path,
        &files::absolute(&plan.events_dir().join(path)),
        doc,
        &values,
    ))
}
pub fn validate(
    plan: &Plan,
    events: &[Event],
    fail_on: &[String],
    index: Option<&OverlapIndex>,
) -> (Vec<Issue>, Vec<String>) {
    let validator = Validator::new(plan, fail_on, false);
    let mut issues = validator.validate(events);
    if validator.overlap != Severity::Off {
        let loaded;
        let index = match index {
            Some(index) => index,
            None => {
                // The batch is already validated against itself. None of the
                // old versions at replaced paths survive in the resulting plan.
                let replaced: std::collections::HashSet<_> =
                    events.iter().map(|e| &e.path).collect();
                loaded = OverlapIndex::new(
                    plan.events.iter().filter(|e| !replaced.contains(&e.path)),
                    &plan.config,
                    &plan.bases,
                    &plan.dicts,
                );
                &loaded
            }
        };
        for event in events {
            issues.extend(index.draft(
                event,
                &plan.config,
                &plan.bases,
                &plan.dicts,
                validator.overlap == Severity::Error,
            ))
        }
    }
    (issues, validator.checks.skipped_ids())
}
