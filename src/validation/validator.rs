use super::{
    constraints::matches_format,
    document::{DictRef, invalid_id},
    fields::analyze_base,
    ignore::Ignores,
    overlap::OverlapIndex,
    schema::valid_id,
};
use crate::config::tracker;
use crate::{
    checks::{Checks, UNMATCHED_EVENT_PATH, pattern},
    config::{
        file_version,
        plan::Plan,
        settings::{Severity, severity},
        validate::validate_config,
    },
    diagnostics::{Issue, within},
    model::{Event, display, text},
};
use std::collections::HashMap;

pub struct Validator<'a> {
    pub plan: &'a Plan,
    pub checks: Checks<'a>,
    pub(super) contracts: super::contract::Cache,
    pub key_checks: bool,
    pub(crate) locations: bool,
    pub unknown: Severity,
    pub overlap: Severity,
    pub unmatched_event_path: Severity,
    pub tracker: tracker::Resolution,
}
impl<'a> Validator<'a> {
    pub fn new(plan: &'a Plan, fail_on: &[String], webhooks: bool) -> Self {
        let mut checks = Checks::new(
            &plan.spec()["checks"],
            &plan.settings["checks"]["bindings"],
            webhooks,
        );
        checks.plan_webhooks = &plan.plan_webhooks;
        Self {
            plan,
            checks,
            contracts: Default::default(),
            tracker: tracker::resolve(
                &plan.settings["tracker"],
                &plan.config,
                &plan.tracker_origin,
            ),
            key_checks: plan.pinned.is_none(),
            locations: false,
            unknown: severity(&plan.settings, fail_on, "unknownCheck"),
            overlap: severity(&plan.settings, fail_on, "overlap"),
            unmatched_event_path: severity(&plan.settings, fail_on, UNMATCHED_EVENT_PATH),
        }
    }
    fn dictionary(&self, r: &DictRef) -> Option<Issue> {
        if r.dict
            .as_str()
            .is_some_and(|s| self.plan.dicts.contains_key(s))
        {
            return None;
        }
        Some(
            Issue::new(
                &r.path,
                format!("Unknown dictionary '{}'", display(&r.dict)),
            )
            .november_rule(self.plan.profile(), "dictionaryMissing"),
        )
    }
    pub fn configuration(&self) -> Vec<Issue> {
        self.configuration_for(&[])
    }
    fn configuration_for(&self, drafts: &[Event]) -> Vec<Issue> {
        let p = self.plan;
        let mut out = validate_config(&p.config, &p.walk)
            .into_iter()
            .map(|e| e.at("opentp.yaml"))
            .collect::<Vec<_>>();
        for def in p.types.declarations.values() {
            let mut issues = vec![];
            self.contract(&def.field, "", &[], &mut issues);
            for mut issue in issues {
                issue.path = issue.path.trim_start_matches('.').to_string();
                out.push(issue.at(&def.file))
            }
        }
        out.extend(
            p.keygen_errors
                .iter()
                .map(|e| e.clone().at("opentp.cli.yaml")),
        );
        out.extend(self.tracker.problems.iter().map(tracker::Problem::issue));
        if p.settings["tracker"]["events"].is_object() {
            let replaced: std::collections::HashSet<_> = drafts.iter().map(|e| &e.path).collect();
            let effective = p
                .events
                .iter()
                .filter(|e| !replaced.contains(&e.path))
                .chain(drafts);
            out.extend(tracker::event_problems(p, effective, &p.tracker_origin));
        }
        let mut plan_issues: Vec<_> = p
            .walk
            .dicts
            .iter()
            .filter_map(|r| self.dictionary(r))
            .collect();
        plan_issues.extend(
            analyze_base(&p.config, &p.dicts)
                .into_iter()
                .filter(|e| e.dictionary)
                .map(|e| Issue::new(e.path, e.message)),
        );
        self.check_base(&mut plan_issues);
        self.declarations(&mut plan_issues);
        plan_issues.extend(self.checks.shadow_warnings());
        plan_issues.extend(
            p.walk
                .checks
                .iter()
                .filter(|r| valid_id(&r.id))
                .filter_map(|r| self.checks.classify(r, self.unknown)),
        );
        out.extend(plan_issues.into_iter().map(|e| e.at("opentp.yaml")));
        out
    }
    fn key(&self, e: &Event, out: &mut Vec<Issue>) {
        let key = &e.key;
        let mut err = |message: String| out.push(Issue::new("event.key", message));
        if key.trim().is_empty() {
            err("Missing required field: event.key".into());
            return;
        }
        let def = &self.plan.spec()["events"]["key"];
        let len = key.chars().count() as u64;
        if let Some(min) = crate::model::numbers::count(&def["minLength"])
            && len < min
        {
            err(format!("Key length must be >= {min}"))
        }
        if let Some(max) = crate::model::numbers::count(&def["maxLength"])
            && len > max
        {
            err(format!("Key length must be <= {max}"))
        }
        if let Some(pat) = def["pattern"].as_str() {
            match pattern::matches(pat, "u", key) {
                Ok(false) => err(format!("Key does not match pattern {}", def["pattern"])),
                Err(e) if e == pattern::LIMIT => err(e),
                // Syntax errors are reported once on the plan definition.
                _ => {}
            }
        }
        if let Some(fmt) = def["format"].as_str()
            && !matches_format(fmt, key)
        {
            err(format!("Value is not a valid {fmt}"))
        }
        if self.plan.keygen().is_object() {
            if let Some(expected) = &e.expected {
                if expected != key {
                    err(format!("Key mismatch: got '{key}', expected '{expected}'"))
                }
            } else if let Some(reason) = &e.key_error {
                err(format!("Cannot generate the expected key: {reason}"))
            }
        }
    }
    pub fn event(&self, e: &Event) -> Vec<Issue> {
        let november = self.plan.profile() != crate::Spec::September;
        let ig = Ignores::new(e);
        let mut out = e.walk.issues.clone();
        for r in &e.walk.checks {
            if !valid_id(&r.id) {
                out.push(Issue::new(
                    format!("{}.{}", r.path, r.id),
                    invalid_id(&r.id),
                ))
            } else {
                let portable = november && self.checks.kind(&r.id) == crate::checks::Kind::Portable;
                if (portable || !ig.ignored(&r.path, r.field.as_deref()))
                    && let Some(issue) = self.checks.classify(r, self.unknown)
                {
                    out.push(if portable {
                        issue.with_rule("portableParameters")
                    } else {
                        issue
                    })
                }
            }
        }
        for r in &e.walk.dicts {
            if (november || !ig.ignored(&r.path, r.field.as_deref()))
                && let Some(issue) = self.dictionary(r)
            {
                out.push(issue)
            }
        }
        if november || !ig.paths.contains("opentp") {
            if !e.doc["opentp"].is_string() {
                out.push(Issue::new("opentp", "Missing required field: opentp"))
            } else if e.version() != text(&self.plan.config["opentp"]) {
                out.push(Issue::new(
                    "opentp",
                    file_version(
                        e.version(),
                        self.plan.pinned.is_some(),
                        self.plan.profile().version(),
                    ),
                ))
            }
        }
        if self.key_checks && !ig.paths.contains("key") {
            self.key(e, &mut out)
        }
        self.taxonomy(e, &ig, &mut out);
        let paths = self.payload(e, &ig, &mut out);
        let known = out.len();
        for problem in &e.structure {
            let path = &problem.path;
            if !november
                && (matches!(path.as_str(), "opentp" | "event.key") || !ig.show_structure(path))
            {
                continue;
            }
            if !out[..known]
                .iter()
                .filter(|p| p.is_error())
                .map(|p| &p.path)
                .chain(paths.iter().filter(|_| !november))
                .any(|p| within(path, p) || within(p, path))
            {
                out.push(problem.clone())
            }
        }
        for issue in &mut out {
            if issue.origin.is_none() {
                issue.origin = Some(Box::new(crate::diagnostics::Origin::Event));
            }
            issue.event.clone_from(&e.path)
        }
        out
    }
    pub fn validate(&self, events: &[Event]) -> Vec<Issue> {
        let mut out = if std::ptr::eq(events, self.plan.events.as_slice()) {
            self.configuration()
        } else {
            self.configuration_for(events)
        };
        if self.plan.profile() != crate::Spec::September {
            let replaced: std::collections::HashSet<_> = events.iter().map(|e| &e.path).collect();
            let all = self
                .plan
                .events
                .iter()
                .filter(|e| !replaced.contains(&e.path))
                .chain(events);
            out.extend(super::history::issues(all, false));
        } else {
            let mut keys = HashMap::new();
            for e in events.iter().filter(|e| !e.key.trim().is_empty()) {
                if let Some(prev) = keys.get(&e.key) {
                    out.push(
                        Issue::new(
                            "event.key",
                            format!("Duplicate event key '{}' (already used in '{prev}')", e.key),
                        )
                        .for_event(&e.path),
                    )
                } else {
                    keys.insert(&e.key, &e.path);
                }
            }
        }
        for e in events {
            out.extend(self.event(e))
        }
        if self.tracker.binding.is_object() {
            for e in events {
                out.extend(tracker::path_errors(self.plan, e, &self.tracker.binding))
            }
        }
        if self.overlap != Severity::Off {
            let p = self.plan;
            let index = OverlapIndex::new(events, &p.config, &p.bases, &p.dicts);
            out.extend(index.all(self.overlap == Severity::Error))
        }
        out
    }
    pub fn all(&self) -> Vec<Issue> {
        let mut out = self.plan.dict_errors.clone();
        out.extend_from_slice(&self.plan.event_errors);
        if self.unmatched_event_path != Severity::Off && !self.plan.unmatched_event_paths.is_empty()
        {
            let template = self.plan.template();
            let reason = if self
                .plan
                .taxonomy
                .template
                .as_ref()
                .is_some_and(|m| m.variables.is_empty())
            {
                format!(
                    "spec.paths.events.template {template:?} needs at least one {{field}} placeholder to load events"
                )
            } else {
                format!("Path does not match spec.paths.events.template {template:?}")
            };
            let mut issue = Issue::new("", reason).with_rule(UNMATCHED_EVENT_PATH);
            if self.unmatched_event_path == Severity::Warning {
                issue = issue.warning();
            }
            out.extend(
                self.plan
                    .unmatched_event_paths
                    .iter()
                    .map(|path| issue.clone().for_event(path)),
            );
        }
        out.extend(self.validate(&self.plan.events));
        out
    }
}
