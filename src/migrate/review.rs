//! Explicit November upgrades keep source, intermediate and destination separate.
//! Only the final text reaches the writer. Unknown inputs are never re-labelled.
use super::{
    Change, File, Finding, Findings, Mode, Outcome, Proposed, edit, rel,
    scan::{self, Scan},
    settings::pin_warning,
    verify,
};
use crate::{
    JANUARY_VERSION as JAN, NOVEMBER_VERSION as NOV, SEPTEMBER_VERSION as SEP,
    config::plan::Plan,
    model::{Event, entries},
    parser::{
        self, Kind,
        edit::{Edit, apply},
    },
    resolver::{self, effective, layers::restriction},
    validation::{fields::deprecated, ignore::payload_field},
};
use saphyr_parser::ScalarStyle;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub(super) steps: Vec<Value>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub(crate) december: Option<super::december::Review>,
    pub(super) inventory: Vec<Input>,
    pub semantic_changes: Vec<Finding>,
    pub blockers: Vec<Finding>,
    exceptions: Vec<Value>,
    skipped_checks: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) recovery: Option<String>,
}

pub(super) fn blocked(mode: Mode, from: &'static str, errors: Vec<Finding>) -> Outcome {
    let mut out = Outcome::failed(mode, errors);
    out.summary.from = from;
    out.summary.to = NOV;
    out.summary.ready = Some(false);
    let mut review = Review::for_version(from);
    review.blockers.clone_from(&out.errors);
    out.review = Some(review);
    finalize(out)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Input {
    pub(super) file: String,
    pub(super) status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) source_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) proposed_sha256: Option<String>,
}

pub(super) fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

pub(super) struct Inputs<'a> {
    pub route: super::Route<'a>,
    pub root: &'a Path,
    pub config: &'a File,
    pub cli: Option<&'a File>,
    pub cli_path: &'a Path,
    pub docs: &'a [File],
}

impl<'a> Inputs<'a> {
    pub(super) fn files(&self) -> impl Iterator<Item = &'a File> {
        self.docs
            .iter()
            .chain(self.cli)
            .chain(std::iter::once(self.config))
    }

    pub fn inspect(&self, scan: &Scan, out: &mut Outcome) {
        let version = match self.config.version() {
            JAN => JAN,
            SEP => SEP,
            _ => NOV,
        };
        out.summary.from = version;
        out.summary.to = NOV;
        out.summary.ready = Some(false);
        if let Some(warning) = self.cli.and_then(pin_warning) {
            out.warnings.push(warning);
        }
        let mut review = Review::for_version(version);
        for (path, reason) in &scan.excluded {
            review.inventory.push(Input {
                file: path.clone(),
                status: reason,
                source_sha256: None,
                proposed_sha256: None,
            });
        }
        let mut seen = HashSet::new();
        #[cfg(windows)]
        let mut identities = HashSet::new();
        for file in self.files() {
            let status = if file.abs == self.config.abs {
                "config"
            } else if file.abs == self.cli_path {
                "cli-config"
            } else {
                file.kind
            };
            let sha = digest(&file.source);
            review.inventory.push(Input {
                file: file.rel.clone(),
                status,
                source_sha256: Some(sha.clone()),
                proposed_sha256: Some(sha),
            });
            if scan::linked(self.root, &file.abs)
                || scan::multiple_links(&file.abs)
                || !seen.insert(&file.real)
            {
                review.blockers.push(file.error(
                    "",
                    "Unsafe or shared destination. Use an ordinary file inside the plan.",
                ));
            }
            #[cfg(windows)]
            match same_file::Handle::from_path(&file.abs) {
                Ok(id) => {
                    if !identities.insert(id) {
                        review
                            .blockers
                            .push(file.error("", "Multiple inputs share the same file."));
                    }
                }
                Err(e) => review
                    .blockers
                    .push(file.error("", format!("Cannot verify file identity: {e}"))),
            }
            if file.version() != version {
                review.blockers.push(file.error(
                    "opentp",
                    format!(
                        "Expected an explicit '{version}' header, found '{}'. \
                         For an interrupted migration restore the original inputs together before retrying.",
                        file.version()
                    ),
                ));
            }
            if status == "other" {
                review
                    .blockers
                    .push(file.error("", "Expected an event or dictionary document."));
            }
            if (version != NOV || matches!(self.route, super::Route::December(_)))
                && file
                    .doc
                    .root
                    .as_ref()
                    .and_then(|n| n.get("opentp"))
                    .is_some_and(|node| {
                        node.anchor != 0
                            || !matches!(
                                node.kind,
                                Kind::Scalar(
                                    ScalarStyle::Plain
                                        | ScalarStyle::SingleQuoted
                                        | ScalarStyle::DoubleQuoted
                                )
                            )
                    })
            {
                review.blockers.push(file.error(
                    "opentp",
                    "Use a plain or quoted scalar header without an anchor or alias. \
                     Other fields must not change with it.",
                ));
            }
            for line in file.source.lines().take_while(|line| {
                line.trim().is_empty()
                    || line
                        .trim_start_matches('\u{feff}')
                        .trim_start()
                        .starts_with('#')
            }) {
                if !matches!(self.route, super::Route::December(_))
                    && line.contains("$schema=")
                    && line.contains("opentp.dev/schemas/")
                    && !line.contains("/schemas/cli/")
                    && !line.contains("/schemas/2026-11/")
                {
                    out.warnings.push(file.error(
                        "",
                        "Schema modeline retained. Review the URL and pin the editor to /schemas/2026-11/.",
                    ));
                }
            }
        }
        review.inventory.sort_by(|a, b| a.file.cmp(&b.file));
        review.blockers.extend_from_slice(&scan.errors);
        out.review = Some(review);
    }

    /// Check the immutable September snapshot before editing its headers.
    fn verify(
        &self,
        changes: &[Proposed],
        findings: &mut Findings,
        review: &mut Review,
    ) -> Option<Plan> {
        match verify::verify(
            self.root,
            self.config,
            self.cli,
            self.cli_path,
            changes,
            findings,
        ) {
            Ok(plan) => Some(plan),
            Err(errors) => {
                review.blockers.extend(errors);
                None
            }
        }
    }

    fn advance(&self, out: &mut Outcome, changes: &mut Vec<Proposed<'a>>) -> Result<(), Finding> {
        let mut already = HashSet::new();
        for change in changes.iter_mut() {
            change.text = header(change.rel, &change.text)?;
            already.insert(change.path);
        }
        for item in out.changed.iter_mut().chain(&mut out.created) {
            item.changes.push(format!("opentp: {SEP} -> {NOV}"));
        }
        for file in self.files() {
            if already.contains(file.abs.as_path()) {
                continue;
            }
            let text = header(&file.rel, &file.source)?;
            let settings = file.abs == self.cli_path;
            let kind = if settings {
                "cli-config"
            } else if file.abs == self.config.abs {
                "config"
            } else {
                file.kind
            };
            out.changed.push(Change {
                file: file.rel.clone(),
                kind,
                outside_roots: false,
                changes: vec![format!("opentp: {SEP} -> {NOV}")],
            });
            changes.push(Proposed {
                settings,
                ..Proposed::edit(file, text)
            });
        }
        changes.sort_by_key(|c| (c.path == self.config.abs, c.settings, c.rel));
        let inventory = &mut out.review.as_mut().unwrap().inventory;
        let edits = changes
            .iter()
            .map(|c| (c.rel, digest(&c.text)))
            .collect::<HashMap<_, _>>();
        for entry in inventory.iter_mut() {
            if let Some(hash) = edits.get(entry.file.as_str()) {
                entry.proposed_sha256 = Some(hash.clone());
            }
        }
        for created in &out.created {
            inventory.push(Input {
                file: created.file.clone(),
                status: "cli-config",
                source_sha256: None,
                proposed_sha256: edits.get(created.file.as_str()).cloned(),
            });
        }
        inventory.sort_by(|a, b| a.file.cmp(&b.file));
        Ok(())
    }

    pub fn finish(
        &self,
        mut out: Outcome,
        mut changes: Vec<Proposed<'a>>,
        mut findings: Findings,
        accept: bool,
        write: impl FnOnce(&[Proposed]) -> Result<(), Finding>,
    ) -> Outcome {
        let complete = self.config.version() == NOV;
        let source = if complete {
            None
        } else {
            self.verify(&changes, &mut findings, out.review.as_mut().unwrap())
        };
        if !complete && let Err(error) = self.advance(&mut out, &mut changes) {
            out.review.as_mut().unwrap().blockers.push(error);
            changes.clear();
            out.changed.clear();
            out.created.clear();
        }
        let review = out.review.as_mut().unwrap();
        let mut verified = None;
        if (complete || !changes.is_empty())
            && let Some(plan) = self.verify(&changes, &mut findings, review)
        {
            review.audit(&plan);
            if let Some(source) = source {
                review.compare(&source, &plan);
            }
            if self.config.version() == JAN {
                review.january(self, &plan);
            }
            verified = Some(plan);
        }
        out.warnings.extend(findings.warnings);
        review.blockers.extend(findings.blockers);
        review.semantic_changes.extend(findings.review);
        for finding in findings.manual {
            if !out.manual.contains(&finding) {
                out.manual.push(finding);
            }
        }
        review.blockers.extend_from_slice(&out.manual);
        for change in &out.presence_changes {
            review.semantic_changes.push(Finding::new(
                &change.file,
                &change.path,
                format!(
                    "Optional constant becomes required on {}",
                    change.targets.join(", ")
                ),
            ));
        }
        if !accept && !out.presence_changes.is_empty() {
            review.blockers.push(self.config.error(
                "",
                "Resolve the reported changes in presence or include \
                 --accept-required-values after reviewing every affected field.",
            ));
        }
        if self.config.version() == JAN {
            for warning in &out.warnings {
                if warning.path.starts_with("spec.") && !review.blockers.contains(warning) {
                    review.blockers.push(warning.clone());
                }
            }
            if !out.summary.catalog.slots.is_empty() {
                review.blockers.push(self.config.error(
                    "spec.events.payload.schema",
                    "Review inferred slot families in a separate September migration before upgrading.",
                ));
            }
        }
        if let super::Route::December(expected) = self.route {
            return super::december::finish(self, out, &changes, verified, accept, expected);
        }
        let ready = review.blockers.is_empty();
        out.summary.ready = Some(ready);
        if !ready {
            out.exit_code = 1;
        } else if out.summary.mode == Mode::Write && !changes.is_empty() {
            if let Err(problem) = write(&changes) {
                out.exit_code = 1;
                out.write_error = true;
                out.summary.ready = Some(false);
                out.errors.push(problem);
                review.recovery = Some(
                    "Compare files with the inventory digests. Preserve any concurrent edits and \
                     staged settings. Restore the original snapshot as a unit before retrying."
                        .into(),
                );
            } else {
                out.summary.written = true;
            }
        }
        finalize(out)
    }
}

pub(super) fn finalize(mut out: Outcome) -> Outcome {
    out.finish();
    if out.summary.ready != Some(true) {
        out.exit_code = 1;
        out.nothing_to_migrate = false;
    }
    out.summary.next_steps = if let Some(message) =
        out.review.as_ref().and_then(|r| r.recovery.as_ref())
    {
        vec![message.clone()]
    } else if out.exit_code == 1 && out.summary.ready == Some(false) {
        vec!["Resolve blockers on a disposable copy, then repeat the preview.".into()]
    } else if out.nothing_to_migrate {
        vec![]
    } else {
        vec![
            format!(
                "Run \"opentp validate\" and \"opentp migrate --to {NOV} --check\" on the upgraded plan."
            ),
            format!(
                "Use compatible CLI pins in the plan and its applications (for example \"{}\"). Review OPENTP_VERSION, CI images and editor schema URLs in the same change.",
                super::cli_range(crate::VERSION)
            ),
        ]
    };
    out
}

fn header(file: &str, source: &str) -> Result<String, Finding> {
    let fail = |message: &str| Finding::new(file, "opentp", message);
    let doc = parser::source(source).map_err(|e| fail(&e))?;
    let node = doc
        .root
        .as_ref()
        .and_then(|n| n.get("opentp"))
        .ok_or_else(|| fail("Missing required header"))?;
    if doc.value["opentp"] != SEP
        || node.anchor != 0
        || !matches!(
            node.kind,
            Kind::Scalar(
                ScalarStyle::Plain | ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted
            )
        )
    {
        return Err(fail(
            "Expected an independent September header before the final upgrade.",
        ));
    }
    let text = apply(
        source,
        &[Edit::new(node.range.clone(), edit::quoted_like(node, NOV))],
    )
    .map_err(|e| fail(&e))?;
    let mut expected = doc.value;
    expected["opentp"] = NOV.into();
    if parser::parse(&text).map_err(|e| fail(&e))?.value != expected {
        return Err(fail(
            "Updating the header would change another value. Use an independent scalar header.",
        ));
    }
    Ok(text)
}
fn by_path(plan: &Plan) -> HashMap<&str, &Event> {
    plan.events
        .iter()
        .map(|event| (event.path.as_str(), event))
        .collect()
}

fn label(target: &str, t: &resolver::Target, k: &str) -> String {
    if t.versioned {
        format!("payload.{target}.{k}.schema")
    } else {
        format!("payload.{target}.schema")
    }
}

impl Review {
    fn for_version(version: &str) -> Self {
        let mut review = Self::default();
        if version == JAN {
            review.steps.push(json!({"from":JAN,"to":SEP}));
        }
        if matches!(version, JAN | SEP) {
            review.steps.push(json!({"from":SEP,"to":NOV}));
        }
        review
    }

    fn compare(&mut self, old: &Plan, new: &Plan) {
        let events = by_path(new);
        if old.events.len() != new.events.len()
            || old.dicts != new.dicts
            || old.dict_types != new.dict_types
        {
            self.blockers.push(Finding::new(
                "opentp.yaml",
                "spec.paths",
                "The event or dictionary inventory changed between profiles.",
            ));
        }
        for before in &old.events {
            let file = rel(&old.root, &before.file);
            let Some(after) = events.get(before.path.as_str()) else {
                self.blockers.push(Finding::new(
                    &file,
                    "",
                    "The event would disappear from the plan.",
                ));
                continue;
            };
            if before.key != after.key || before.taxonomy != after.taxonomy {
                self.blockers.push(Finding::new(
                    &file,
                    "taxonomy",
                    "The key or extracted taxonomy would change. \
                     Correct the path and body in the source plan.",
                ));
            }
            let left = before.resolved(&old.config, &old.dicts);
            let right = after.resolved(&new.config, &new.dicts);
            if left.covered != right.covered {
                self.blockers.push(Finding::new(
                    &file,
                    "payload",
                    "Expanded target coverage changed.",
                ));
            }
            for (id, a) in &left.targets {
                let Some(b) = right.targets.get(id) else {
                    continue;
                };
                if a.current != b.current
                    || a.aliases != b.aliases
                    || a.version_order != b.version_order
                {
                    self.blockers.push(Finding::new(
                        &file,
                        &format!("payload.{id}"),
                        "Resolved versions or aliases changed.",
                    ));
                    continue;
                }
                if a.versioned != b.versioned {
                    self.semantic_changes.push(Finding::new(
                        &file,
                        &format!("payload.{id}"),
                        "Named version metadata is now visible in exports. \
                         Review consumers of the former unversioned representation.",
                    ));
                }
                for (k, v) in a.versions.iter() {
                    let prefix = label(id, b, k);
                    let old_fields = effective(v, &old.bases[id], &old.dicts);
                    let new_fields = effective(&b.versions[k], &new.bases[id], &new.dicts);
                    if old_fields.len() != new_fields.len()
                        || old_fields.keys().any(|name| !new_fields.contains_key(name))
                    {
                        self.blockers.push(Finding::new(
                            &file,
                            &prefix,
                            "The effective field set would change.",
                        ));
                        continue;
                    }
                    for (name, item) in old_fields {
                        let mut field = item.field;
                        let next = &new_fields[name].field;
                        if field == *next {
                            continue;
                        }
                        let at = format!("{prefix}.{name}");
                        if field.get("example").is_some() && next.get("example").is_none() {
                            if let Some(map) = field.to_mut().as_object_mut() {
                                map.remove("example");
                            }
                            self.semantic_changes.push(Finding::new(
                                &file,
                                &format!("{at}.example"),
                                "An inherited example no longer fits. \
                                 Its source is retained and the effective result omits it.",
                            ));
                        }
                        if field != *next {
                            self.blockers.push(Finding::new(
                                &file,
                                &at,
                                "The effective field would change. Reconcile this definition before upgrading.",
                            ));
                        }
                    }
                }
            }
        }
    }

    /// Check the January field set before its global catalog becomes common.
    /// The preceding converter reports conflicts and optional constants separately.
    fn january(&mut self, inputs: &Inputs, plan: &Plan) {
        let old = inputs.config.data();
        let spec = &old["spec"];
        let events = by_path(plan);
        let dir = plan.events_dir();
        for file in inputs.docs.iter().filter(|f| f.kind == "event") {
            let previous = &file.data()["event"];
            let Some(event) = events.get(rel(&dir, &file.abs).as_str()) else {
                self.blockers
                    .push(file.error("event", "January event missing after conversion."));
                continue;
            };
            let old_resolved = resolver::resolve(&previous["payload"], old, &plan.dicts);
            let new = event.resolved(&plan.config, &plan.dicts);
            if previous["key"] != event.key
                || old_resolved.covered != new.covered
                || !old_resolved.issues.is_empty()
            {
                self.blockers.push(file.error(
                    "payload",
                    "Cannot verify the original key, references and target coverage. \
                     Resolve the January source before upgrading.",
                ));
                continue;
            }
            for (id, t) in &old_resolved.targets {
                let Some(dest) = new.targets.get(id) else {
                    continue;
                };
                if t.current != dest.current
                    || t.aliases != dest.aliases
                    || t.version_order != dest.version_order
                {
                    self.blockers
                        .push(file.error("payload", "January version resolution would change."));
                    continue;
                }
                for (k, v) in t.versions.iter() {
                    let next = effective(&dest.versions[k], &plan.bases[id], &plan.dicts);
                    let layers = [
                        &spec["events"]["payload"]["schema"],
                        &spec["targets"]["all"]["schema"],
                        &spec["targets"][id]["schema"],
                        &v.schema,
                    ];
                    let names = layers
                        .iter()
                        .flat_map(|d| entries(d).map(|(key, _)| key.as_str()))
                        .collect::<HashSet<_>>();
                    let prefix = label(id, dest, k);
                    if names.len() != next.len() || next.keys().any(|name| !names.contains(name)) {
                        self.blockers.push(
                            file.error(&prefix, "The effective January field set would change."),
                        );
                    }
                    for (name, field) in next {
                        // January replaced items as one object and selected only
                        // the last value, enum or dict. September merges item
                        // constraints, so a valid result can still be stricter.
                        let choice = layers
                            .iter()
                            .rev()
                            .find_map(|layer| restriction(&layer[name]));
                        for keyword in [
                            "type",
                            "name",
                            "pattern",
                            "format",
                            "minLength",
                            "maxLength",
                            "minimum",
                            "maximum",
                            "exclusiveMinimum",
                            "exclusiveMaximum",
                            "multipleOf",
                            "items",
                            "minItems",
                            "maxItems",
                            "uniqueItems",
                        ]
                        .into_iter()
                        .chain(choice)
                        {
                            let Some(value) = layers
                                .iter()
                                .rev()
                                .find_map(|layer| layer[name].get(keyword))
                            else {
                                continue;
                            };
                            if &field.field[keyword] != value {
                                let message = if keyword == "items" {
                                    "January replaces the entire items definition. The new merge \
                                     would change the allowed array elements. Reconcile the base \
                                     and event items before upgrading."
                                } else {
                                    "The January definition would change. Review the converted \
                                     field on an isolated September copy."
                                };
                                self.blockers.push(
                                    file.error(&format!("{prefix}.{name}.{keyword}"), message),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn audit(&mut self, plan: &Plan) {
        use crate::checks::{Checks, Kind};
        let checks = Checks::new(
            &plan.spec()["checks"],
            &plan.settings["checks"]["bindings"],
            false,
        );
        for r in plan
            .walk
            .checks
            .iter()
            .chain(plan.events.iter().flat_map(|e| &e.walk.checks))
        {
            if r.params != false
                && (checks.is_webhook(&r.id) || checks.kind(&r.id) == Kind::Unknown)
            {
                self.skipped_checks.push(r.id.clone());
            }
        }
        self.skipped_checks.sort();
        self.skipped_checks.dedup();
        let keys = plan
            .events
            .iter()
            .map(|event| event.key.as_str())
            .collect::<HashSet<_>>();
        for event in &plan.events {
            let resolved = event.resolved(&plan.config, &plan.dicts);
            let file = rel(&plan.root, &event.file);
            for item in event.ignore() {
                let Some(path) = item["path"].as_str() else {
                    continue;
                };
                let mut coverage = Vec::new();
                if let Some(field) = payload_field(path) {
                    for (target, t) in &resolved.targets {
                        for (key, v) in t.versions.iter() {
                            let base = &plan.bases[target];
                            let inherited = base.fields.get(field);
                            let mut rules = vec![];
                            let definition = v.schema.get(field);
                            let mut tools = Vec::new();
                            if let Some(written) = definition {
                                if inherited.is_some_and(|b| {
                                    matches!(restriction(&b.field), Some("enum" | "dict"))
                                }) && restriction(written).is_some()
                                {
                                    rules.push("membership");
                                }
                                if inherited.is_some_and(|b| !b.common)
                                    || written.get("name").is_some()
                                {
                                    rules.push("codeName");
                                }
                                let resolved = effective(v, base, &plan.dicts);
                                let def = &resolved[field].field;
                                for checks_at in [&def["checks"], &def["items"]["checks"]] {
                                    for (name, value) in entries(checks_at) {
                                        if value != false && checks.kind(name) != Kind::Portable {
                                            tools.push(name.clone());
                                        }
                                    }
                                }
                                if !tools.is_empty() {
                                    tools.sort();
                                    tools.dedup();
                                    rules.push("fieldChecks");
                                }
                            }
                            if inherited.is_some_and(|b| b.policy.is_some())
                                && !v.meta.as_ref().is_some_and(deprecated)
                            {
                                rules.push("policy");
                            }
                            if !rules.is_empty() {
                                coverage.push(json!({
                                    "field":field,"target":target,"version":t.versioned.then_some(key),
                                    "rules":rules,"checks":tools
                                }));
                            }
                        }
                    }
                } else if matches!(path, "key" | "event.key") {
                    let mut rules = vec![];
                    if plan.spec()["events"]["key"].is_object() {
                        rules.push("keyNaming");
                    }
                    if plan.keygen().is_object() {
                        rules.push("keygen");
                    }
                    if !rules.is_empty() {
                        coverage.push(json!({"rules":rules}));
                    }
                } else if let Some(name) = path.strip_prefix("taxonomy.") {
                    if let Some(field) = plan.defs().get(name) {
                        let fragments = entries(&field["fragments"])
                            .map(|(k, _)| k)
                            .collect::<Vec<_>>();
                        coverage
                            .push(json!({"field":name,"rules":["taxonomy"],"fragments":fragments}));
                    } else if entries(plan.defs())
                        .any(|(_, def)| def["fragments"].get(name).is_some())
                    {
                        coverage.push(json!({"field":name,"rules":["taxonomy"]}));
                    }
                } else if (path == "overlap" && keys.len() > 1)
                    || path
                        .strip_prefix("overlap.")
                        .is_some_and(|other| other != event.key && keys.contains(other))
                {
                    coverage
                        .push(json!({"rules":["overlap"],"other":path.strip_prefix("overlap.")}));
                }
                let status = if path == "opentp" {
                    "obsolete"
                } else if coverage.is_empty() {
                    "unused"
                } else {
                    "active"
                };
                self.exceptions.push(json!({
                    "event":event.key,"file":file,"path":path,"reason":item["reason"],
                    "status":status,"coverage":coverage
                }));
            }
        }
    }
}
