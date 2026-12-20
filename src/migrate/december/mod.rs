//! Project the reviewed November result directly into December. The only
//! filesystem changes are the final, separately checked publication.
use super::{
    Change, DEC, File, Finding, Mode, Outcome, Proposed, Route, rel,
    review::{self, Inputs, digest},
    scan,
};
use crate::{
    VERSION,
    config::{
        files,
        plan::Plan,
        settings::{self, Severity},
    },
    model::entries,
    parser::{self, write::FileId},
    resolver::{self, types::Documents},
    validation::Validator,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

mod convert;
mod publish;

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Review {
    #[serde(rename = "fileMap")]
    pub files: Vec<Mapping>,
    types: BTreeMap<String, Vec<Value>>,
    pub api_changes: Vec<Finding>,
    pub preview_id: String,
}
#[derive(Debug, Serialize)]
pub(crate) struct Mapping {
    pub source: String,
    pub destination: String,
}
struct Item {
    source: String,
    destination: String,
    from: PathBuf,
    to: PathBuf,
    before: Option<String>,
    after: String,
    kind: &'static str,
    identity: Option<FileId>,
    permissions: Option<fs::Permissions>,
}
fn preview(from: &str, accept: bool, files: &[Item], extra: &[review::Input]) -> String {
    let inventory = files
        .iter()
        .map(|f| {
            json!([
                f.source,
                f.destination,
                f.before.as_deref().map(digest),
                digest(&f.after)
            ])
        })
        .collect::<Vec<_>>();
    format!(
        "v1-{}",
        digest(&json!([VERSION, from, DEC, accept, inventory, extra]).to_string())
    )
}
fn validate(plan: &Plan, errors: &mut Vec<Finding>) {
    let mut validator = Validator::new(plan, &[], false);
    validator.overlap = Severity::Off;
    validator.unmatched_event_path = Severity::Off;
    for message in validator.checks.binding_problems() {
        errors.push(Finding::new("opentp.cli.yaml", "", message))
    }
    for issue in validator.all().into_iter().filter(|e| e.is_error()) {
        let path = if plan.events.iter().any(|e| e.path == issue.event) {
            rel(&plan.root, &plan.events_dir().join(&issue.event))
        } else {
            issue.event
        };
        errors.push(Finding::new(&path, &issue.path, issue.message))
    }
}
pub(super) fn current(
    root: &Path,
    config: &File,
    cli: Option<&File>,
    path: &Path,
    mode: Mode,
    route: Route<'_>,
) -> Outcome {
    let mut out = Outcome::empty(mode);
    out.summary.to = DEC;
    out.summary.from = DEC;
    let mut report = review::Review::default();
    let mut findings = super::Findings::default();
    if scan::linked(root, &config.abs) || scan::multiple_links(&config.abs) {
        report
            .blockers
            .push(config.error("", "Unsafe or linked plan file"));
    }
    if let Ok(plan) = super::verify::verify(root, config, cli, path, &[], &mut findings)
        .map_err(|e| report.blockers.extend(e))
    {
        report.audit(&plan);
        let mut names = vec![config.abs.clone()];
        names.extend(cli.map(|c| c.abs.clone()));
        names.extend(plan.events.iter().map(|e| e.file.clone()));
        names.extend(plan.types.declarations.values().map(|d| root.join(&d.file)));
        names.sort();
        names.dedup();
        for path in names {
            let name = rel(root, &path);
            if scan::linked(root, &path) || scan::multiple_links(&path) {
                report
                    .blockers
                    .push(Finding::new(&name, "", "Unsafe or linked source"));
                continue;
            }
            match fs::read_to_string(&path) {
                Ok(s) => {
                    let hash = digest(&s);
                    report.inventory.push(review::Input {
                        file: name,
                        status: "current",
                        source_sha256: Some(hash.clone()),
                        proposed_sha256: Some(hash),
                    })
                }
                Err(e) => report.blockers.push(Finding::new(&name, "", e.to_string())),
            }
        }
    }
    report.blockers.extend(findings.manual);
    let id = preview(DEC, false, &[], &report.inventory);
    if let Route::December(Some(expected)) = route
        && expected != id
    {
        report
            .blockers
            .push(config.error("", "Stale previewId. Repeat the migration preview."));
    }
    report.december = Some(Review {
        preview_id: id,
        ..Default::default()
    });
    out.summary.ready = Some(report.blockers.is_empty());
    out.review = Some(report);
    review::finalize(out)
}

fn parents(plan: &Plan, errors: &mut Vec<Finding>) -> BTreeMap<String, String> {
    let mut relationships = BTreeMap::new();
    let mut check = |first: &Value, next: &Value, at: &str| {
        for (f, n) in [(first, next), (&first["items"], &next["items"])] {
            if let Some(id) = n["dict"].as_str() {
                if plan.dict_types.get(id).is_some_and(|t| t == "integer")
                    && (n["type"] == "number" || f["type"] == "number")
                {
                    errors.push(Finding::new("opentp.yaml",at,format!("Integer dictionary '{id}' is used as number. Create a number domain explicitly to preserve the client API.")));
                }
                if let Some(base) = f["dict"].as_str().filter(|s| *s != id)
                    && let Some(previous) = relationships.insert(id.into(), base.to_string())
                    && previous != base
                {
                    errors.push(Finding::new("opentp.yaml",at,format!("'{id}' has incompatible parents '{previous}' and '{base}'. Choose an inline subset or separate types.")));
                }
            }
        }
    };
    for base in plan.bases.values() {
        let mut before = BTreeMap::new();
        for site in &base.sites {
            let first = before
                .insert(&site.name, &site.merged)
                .unwrap_or(&Value::Null);
            check(first, &site.written, &site.path)
        }
    }
    for event in plan.view().events() {
        for target in event.targets() {
            for shape in target.versions() {
                for (name, item) in shape.fields {
                    if let Some(written) = item.event {
                        check(
                            item.base.map(|b| &b.field).unwrap_or(&Value::Null),
                            written,
                            &format!("{}.{name}", event.event.path),
                        )
                    }
                }
            }
        }
    }
    for (name, def) in entries(plan.defs()).chain(entries(&plan.spec()["events"]["pii"]["schema"]))
    {
        check(&Value::Null, def, name);
        for (_, fragment) in entries(&def["fragments"]) {
            check(&Value::Null, fragment, name)
        }
    }
    relationships
}

fn proposed(inputs: &Inputs, items: &[Item], blockers: &mut Vec<Finding>) -> Result<Plan, Finding> {
    let mut docs = Documents::new();
    let mut root = None;
    let mut cli = json!({});
    let mut events = vec![];
    let mut types_dir = PathBuf::new();
    for item in items {
        let file = &item.destination;
        let doc = parser::parse(&item.after).map_err(|e| Finding::new(file, "", e))?;
        match item.kind {
            "config" => {
                crate::config::check_plan(&doc.value, None)
                    .map_err(|e| Finding::new(file, "", e))?;
                types_dir = files::join(
                    inputs.root,
                    doc.value["spec"]["paths"]["types"]["root"]
                        .as_str()
                        .unwrap_or("/types"),
                );
                root = Some(doc)
            }
            "cli-config" => {
                settings::check_shape(&doc, file)
                    .and_then(|_| settings::check(&doc.value, Some(DEC), VERSION, false))
                    .map_err(|e| Finding::new(file, "", e))?;
                cli = doc.value
            }
            "event" => events.push((item, doc)),
            _ => (),
        }
    }
    for item in items.iter().filter(|i| i.kind == "type") {
        let name = rel(&types_dir, &item.to.with_extension(""));
        let doc = parser::parse(&item.after).map_err(|e| Finding::new(&item.destination, "", e))?;
        if docs
            .insert(name, (item.destination.clone(), doc.value))
            .is_some()
        {
            return Err(Finding::new(&item.destination, "", "Duplicate type ID"));
        }
    }
    let mut p = Plan::from_documents(
        inputs.root,
        root.ok_or_else(|| inputs.config.error("", "Missing proposed plan"))?,
        cli,
        Some(inputs.cli_path.to_owned()),
        None,
    );
    p.install_types(docs);
    p.bases = resolver::bases(&p.config, &p.dicts);
    if files::absolute(&p.events_dir()) == files::absolute(&p.types_dir()) {
        blockers.push(inputs.config.error(
            "spec.paths.types.root",
            "Event and type roots must be distinct",
        ))
    }
    for (item, doc) in events {
        let name = rel(&p.events_dir(), &item.to);
        let Some(vars) = p.taxonomy.template.as_ref().and_then(|t| t.extract(&name)) else {
            blockers.push(Finding::new(
                &item.destination,
                "",
                "Event no longer matches the path template",
            ));
            continue;
        };
        match p.event(&name, &item.to, doc, &vars) {
            Ok(e) => p.events.push(e),
            Err(e) => blockers.push(Finding::new(&item.destination, &e.path, e.message)),
        }
    }
    validate(&p, blockers);
    Ok(p)
}

fn logical(f: &mut Value) {
    if let Some(map) = f.as_object_mut() {
        map.retain(|k, _| {
            !matches!(k.as_str(), "typeId" | "title" | "description") && !k.starts_with("x-")
        });
        if let Some(item) = map.get_mut("items") {
            logical(item)
        }
    }
}
fn compare(old: &Plan, new: &Plan, review: &mut Review, errors: &mut Vec<Finding>) {
    let updated = new
        .view()
        .events()
        .map(|e| (e.event.path.as_str(), e))
        .collect::<BTreeMap<_, _>>();
    if old.events.len() != new.events.len() {
        errors.push(Finding::new(
            "opentp.yaml",
            "spec.paths.events",
            "Event inventory changed",
        ))
    }
    for event in old.view().events() {
        let file = rel(&old.root, &event.event.file);
        let Some(now) = updated.get(event.event.path.as_str()) else {
            errors.push(Finding::new(&file, "", "Event was lost"));
            continue;
        };
        if event.event.taxonomy != now.event.taxonomy
            || event.event.key != now.event.key
            || event.event.expected != now.event.expected
            || event.resolved.targets.len() != now.resolved.targets.len()
        {
            errors.push(Finding::new(
                &file,
                "",
                "Key, taxonomy or target set changed",
            ))
        }
        for target in event.targets() {
            let Some(after) = now.target(target.id()) else {
                errors.push(Finding::new(&file, "payload", "Target no longer covered"));
                continue;
            };
            for shape in target.versions() {
                let Some(next) = after.version(&shape.version.key) else {
                    errors.push(Finding::new(&file, "payload", "Version was lost"));
                    continue;
                };
                if next.current() != shape.current() || next.fields.len() != shape.fields.len() {
                    errors.push(Finding::new(
                        &file,
                        "payload",
                        "Version selection or field set changed",
                    ))
                }
                for (&name, rule) in &shape.fields {
                    let at = format!(
                        "payload.{}.{}.schema.{name}",
                        target.id(),
                        shape.version.key
                    );
                    let Some(final_rule) = next.fields.get(name) else {
                        errors.push(Finding::new(&file, &at, "Field was lost"));
                        continue;
                    };
                    let mut a = shape.projected(&rule.field, old);
                    let mut b = next.projected(&final_rule.field, new);
                    if let Some(id) = b["typeId"]
                        .as_str()
                        .or_else(|| b["items"]["typeId"].as_str())
                        && b.get("value").is_none()
                        && next.current()
                    {
                        review.api_changes.push(Finding::new(
                            &file,
                            &at,
                            format!(
                                "{} on {} now uses shared type '{id}'. Rebuild generated clients.",
                                now.event.key,
                                target.id()
                            ),
                        ))
                    }
                    logical(&mut a);
                    logical(&mut b);
                    if a != b {
                        errors.push(Finding::new(&file,&at,"Effective contract changed. Review the domain, presence, identity or inherited constraints."))
                    }
                }
            }
        }
    }
}

fn destinations(inputs: &Inputs, dir: &Path, source: Option<&Path>, errors: &mut Vec<Finding>) {
    if scan::linked(inputs.root, dir) || !dir.starts_with(inputs.root) {
        errors.push(inputs.config.error(
            "spec.paths.types.root",
            "The type root must be a local directory without links",
        ));
        return;
    }
    if source == Some(dir) {
        return;
    }
    if dir.exists() {
        match fs::read_dir(dir).map(|mut v| v.next().is_none()) {
            Ok(true) => (),
            _ => errors.push(inputs.config.error(
                "spec.paths.types.root",
                "The destination types root is occupied. Choose a distinct empty directory.",
            )),
        }
    }
}

pub(super) fn finish(
    inputs: &Inputs,
    mut out: Outcome,
    changes: &[Proposed],
    verified: Option<Plan>,
    accept: bool,
    expected: Option<&str>,
) -> Outcome {
    let Some(plan) = verified else {
        return review::finalize(out);
    };
    let root = inputs.root;
    let report = out.review.as_mut().unwrap();
    let mut next = Review::default();
    let errors = &mut report.blockers;
    let parents = parents(&plan, errors);
    let old = plan.dictionaries_dir();
    let conventional = old.as_deref() == Some(&root.join("dictionaries"));
    let dir = if conventional {
        root.join("types")
    } else {
        old.clone().unwrap_or_else(|| root.join("types"))
    };
    destinations(inputs, &dir, old.as_deref(), errors);
    let mut converted = vec![];
    let mut paths = BTreeSet::new();
    // Index the earlier steps once. Repeated linear scans are especially
    // expensive for a January upgrade with a change on every document.
    let existing = out
        .changed
        .iter()
        .chain(&out.created)
        .enumerate()
        .map(|(index, c)| (c.file.clone(), index))
        .collect::<BTreeMap<_, _>>();
    let previous_count = out.changed.len();
    let mut inventory = report
        .inventory
        .iter_mut()
        .map(|e| (e.file.clone(), e))
        .collect::<BTreeMap<_, _>>();
    let mut convert = |abs: &Path,
                       name: &str,
                       kind: &'static str,
                       source: Option<&File>,
                       text: &str|
     -> Result<(), Finding> {
        let file = File::parse(abs.to_owned(), name.to_owned(), text.to_owned())?;
        let mut to = abs.to_owned();
        let mut parent = None;
        if kind == "type" {
            let from = old
                .as_deref()
                .ok_or_else(|| file.error("", "Dictionary root not declared"))?;
            let sub = abs
                .strip_prefix(from)
                .map_err(|_| file.error("", "Dictionary lies outside its root"))?;
            let id = files::slash(&sub.with_extension(""));
            if !resolver::types::valid_id(&id) {
                return Err(file.error("type", format!("Reserved or unsafe type ID '{id}'")));
            }
            parent = parents.get(&id);
            next.types.entry(id).or_default();
            to = dir.join(sub)
        } else if kind == "event" && dir.starts_with(plan.events_dir()) && abs.starts_with(&dir) {
            return Err(file.error("", "This event would become a type file"));
        }
        let destination = rel(root, &to);
        if !paths.insert(resolver::types::portable_id(&destination)) {
            return Err(file.error("", "Portable destination collision"));
        }
        let after = convert::convert(
            &file,
            kind,
            conventional,
            parent,
            &mut next.types,
            &mut out.warnings,
        )?;
        let item = Item {
            source: name.to_owned(),
            destination: destination.clone(),
            from: abs.to_owned(),
            to,
            before: source.map(|f| f.source.clone()),
            after,
            kind,
            identity: source.and_then(|f| f.identity),
            permissions: source.and_then(|f| f.permissions.clone()),
        };
        publish::check(root, &item).map_err(|e| file.error("", e.to_string()))?;
        next.files.push(Mapping {
            source: name.to_owned(),
            destination: destination.clone(),
        });
        let note = if name == destination {
            format!("Convert {kind} to {DEC}")
        } else {
            format!("Move dictionary to {destination} and convert to a named type")
        };
        if let Some(&index) = existing.get(name) {
            let change = if index < previous_count {
                &mut out.changed[index]
            } else {
                &mut out.created[index - previous_count]
            };
            change.changes.push(note)
        } else {
            out.changed.push(Change {
                file: name.to_owned(),
                kind,
                outside_roots: false,
                changes: vec![note],
            })
        }
        if let Some(entry) = inventory.get_mut(name) {
            entry.proposed_sha256 = Some(digest(&item.after))
        }
        converted.push(item);
        Ok(())
    };
    let by_name = changes
        .iter()
        .map(|c| (c.path, c))
        .collect::<BTreeMap<_, _>>();
    for file in inputs.files() {
        let kind = if file.abs == inputs.config.abs {
            "config"
        } else if file.abs == inputs.cli_path {
            "cli-config"
        } else if file.kind == "dictionary" {
            "type"
        } else {
            "event"
        };
        let content = by_name
            .get(file.abs.as_path())
            .map_or(file.source.as_str(), |v| &v.text);
        if let Err(e) = convert(&file.abs, &file.rel, kind, Some(file), content) {
            errors.push(e)
        }
    }
    for change in changes.iter().filter(|c| c.original.is_none()) {
        if let Err(e) = convert(change.path, change.rel, "cli-config", None, &change.text) {
            errors.push(e)
        }
    }
    next.files.sort_by(|a, b| a.source.cmp(&b.source));
    converted.sort_by(|a, b| {
        let order = |s: &str| match s {
            "type" => 0,
            "cli-config" => 1,
            "event" => 2,
            _ => 3,
        };
        order(a.kind)
            .cmp(&order(b.kind))
            .then(a.destination.cmp(&b.destination))
    });
    if let Some(cli) = inputs.cli
        && let Some(pin) = cli.data()["cli"].as_str()
        && node_semver::Range::parse(pin)
            .ok()
            .and_then(|r| r.min_version())
            .is_some_and(|v| v < node_semver::Version::parse("0.18.0").unwrap())
    {
        out.warnings.push(cli.error(
            "cli",
            format!("The preserved range '{pin}' admits readers older than 0.18.0. Update the CLI and application pins together."),
        ))
    }
    if converted.len()
        == inputs.files().count() + changes.iter().filter(|c| c.original.is_none()).count()
    {
        match proposed(inputs, &converted, errors) {
            Ok(new) => compare(&plan, &new, &mut next, errors),
            Err(e) => errors.push(e),
        }
    }
    next.preview_id = preview(out.summary.from, accept, &converted, &report.inventory);
    if expected.is_some_and(|id| id != next.preview_id) {
        errors.push(
            inputs
                .config
                .error("", "Stale previewId. Review --dry-run --json again."),
        )
    }
    let mut seen = BTreeSet::new();
    errors.retain(|e| seen.insert((e.file.clone(), e.path.clone(), e.message.clone())));
    out.summary.ready = Some(errors.is_empty());
    if errors.is_empty() && out.summary.mode == Mode::Write {
        match publish::write(root, &converted, |_| Ok(())) {
            Ok(()) => out.summary.written = true,
            Err(e) => {
                out.errors.push(e);
                out.summary.ready = Some(false);
                out.write_error = true;
                report.recovery = Some(
                    "Compare the reported file map and digests before recovering. Keep concurrent edits and restore the reviewed snapshot together.".into(),
                );
            }
        }
    }
    report.december = Some(next);
    review::finalize(out)
}
