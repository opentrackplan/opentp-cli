use crate::{
    diagnostics::{Issue, supplement},
    model::{array, display, entries, path},
    transforms::template,
    validation::{
        constraints::PORTABLE,
        document::{WEBHOOK, Walk, check_regex, invalid_id},
        schema::{self, File, valid_id},
    },
};
use serde_json::Value;
use std::collections::HashSet;

fn meta(field: &Value, at: &str, out: &mut Vec<Issue>, pattern: bool) {
    if pattern {
        check_regex(&field["pattern"], &path(at, "pattern"), out)
    }
    if field.get("enum").is_some() && field.get("dict").is_some() {
        out.push(Issue::new(at, "enum and dict cannot be used together"))
    }
}
fn taxonomy(fields: &Value, out: &mut Vec<Issue>) {
    let at = "spec.events.taxonomy";
    if !fields.is_object() {
        out.push(Issue::new(at, "Expected a mapping of taxonomy fields"));
        return;
    }
    for (name, def) in entries(fields) {
        let at = path(at, name);
        if !def.is_object() {
            out.push(Issue::new(at, "Field definition must be a mapping"));
            continue;
        }
        meta(def, &at, out, true);
        if let Some(t) = def.get("template") {
            out.extend(
                template::problems(t)
                    .into_iter()
                    .map(|msg| Issue::new(path(&at, "template"), msg)),
            );
        }
        let fragments = &def["fragments"];
        if !fragments.is_null() && !fragments.is_object() {
            out.push(Issue::new(
                path(&at, "fragments"),
                "Expected a mapping of fragment definitions",
            ));
        }
        for (k, v) in entries(fragments) {
            let at = format!("{at}.fragments.{k}");
            if !v.is_object() {
                out.push(Issue::new(at, "Field definition must be a mapping"));
                continue;
            }
            meta(v, &at, out, true)
        }
    }
}
fn targets(spec: &Value, out: &mut Vec<Issue>, profile: crate::Spec) {
    let targets = &spec["events"]["payload"]["targets"];
    let all = array(&targets["all"]);
    let mut ids = HashSet::new();
    if all.is_empty() || all.iter().any(|t| !t.is_string()) {
        out.push(Issue::new(
            "spec.events.payload.targets.all",
            "targets.all must be a non-empty list of target ids",
        ))
    }
    for (i, t) in all.iter().enumerate() {
        let id = display(t);
        if id.is_empty() {
            out.push(Issue::new(
                format!("spec.events.payload.targets.all[{i}]"),
                "A target id must not be empty",
            ))
        } else if ids.contains(&id) {
            out.push(Issue::new(
                format!("spec.events.payload.targets.all[{i}]"),
                format!("Duplicate target id '{id}'"),
            ))
        }
        ids.insert(id);
    }
    for (group, members) in entries(targets).filter(|(k, _)| *k != "all") {
        let at = format!("spec.events.payload.targets.{group}");
        if profile != crate::Spec::September && ids.contains(group) {
            out.push(
                Issue::new(
                    &at,
                    format!(
                        "Selector '{group}' is also a target ID in spec.events.payload.targets.all"
                    ),
                )
                .with_rule("nameCollision"),
            );
        }
        if !members.is_array() {
            out.push(Issue::new(at, "Target group must be a list of target ids"));
            continue;
        }
        for m in array(members) {
            if !m.as_str().is_some_and(|s| ids.contains(s)) {
                out.push(Issue::new(&at,format!("Unknown target '{}' in group '{group}'. Group members must be listed in spec.events.payload.targets.all.",display(m))))
            }
        }
    }
    for (id, _) in entries(&spec["targets"]) {
        if id != "all" && !ids.contains(id) {
            out.push(Issue::new(format!("spec.targets.{id}"),format!("Unknown target '{id}'. Keys of spec.targets must be 'all' or listed in spec.events.payload.targets.all.")))
        }
    }
}
fn checks(definitions: &Value, out: &mut Vec<Issue>) {
    if !definitions.is_null() && !definitions.is_object() {
        out.push(Issue::new(
            "spec.checks",
            "Expected a mapping of check ids to check definitions",
        ))
    }
    for (id, def) in entries(definitions) {
        let at = format!("spec.checks.{id}");
        if id == "webhook" {
            out.push(Issue::new(at, WEBHOOK));
            continue;
        }
        if !valid_id(id) {
            out.push(Issue::new(&at, invalid_id(id)))
        }
        if !def.is_object() {
            out.push(Issue::new(
                at,
                "A portable check must be a mapping of keywords",
            ));
            continue;
        }
        if !PORTABLE.iter().any(|kw| def.get(*kw).is_some()) {
            out.push(Issue::new(
                &at,
                format!(
                    "A portable check needs at least one of: {}",
                    PORTABLE.join(", ")
                ),
            ))
        }
        check_regex(&def["pattern"], &path(&at, "pattern"), out)
    }
}
pub fn validate_config(config: &Value, walk: &Walk) -> Vec<Issue> {
    let spec = &config["spec"];
    let ev = &spec["events"];
    let mut out = walk.issues.clone();
    out.extend(walk.invalid_ids());
    out.extend(
        template::problems(&spec["paths"]["events"]["template"])
            .into_iter()
            .map(|msg| {
                Issue::new("spec.paths.events.template", msg)
                    .november_rule(crate::Spec::of(config), "template")
            }),
    );
    check_regex(&ev["key"]["pattern"], "spec.events.key.pattern", &mut out);
    taxonomy(&ev["taxonomy"], &mut out);
    if crate::Spec::of(config) != crate::Spec::September {
        templates(spec, &mut out);
    }
    targets(spec, &mut out, crate::Spec::of(config));
    checks(&spec["checks"], &mut out);
    let pii = &ev["pii"];
    for k in ["kind", "masker"] {
        meta(&pii[k], &format!("spec.events.pii.{k}"), &mut out, true)
    }
    for (k, v) in entries(&pii["schema"]) {
        meta(v, &format!("spec.events.pii.schema.{k}"), &mut out, false)
    }
    out.extend(
        crate::validation::fields::analyze_base(config, &Default::default())
            .into_iter()
            .filter(|p| !p.dictionary)
            .map(|p| Issue::new(p.path, p.message)),
    );
    if !walk.checked_structure {
        supplement(
            &mut out,
            schema::issues_in(crate::Spec::of(config), File::Plan, config),
        );
    }
    out
}
/// A composite contributes its fragments to the same flattened lookup used by
/// key generation, imports and search. Check all names before reading a file.
fn templates(spec: &Value, out: &mut Vec<Issue>) {
    let paths = &spec["paths"];
    if let (Some(events), Some(dicts)) = (
        paths["events"]["root"].as_str(),
        paths["dictionaries"]["root"].as_str(),
    ) {
        let base = std::path::Path::new(".");
        if super::files::join(base, events) == super::files::join(base, dicts) {
            out.push(
                Issue::new(
                    "spec.paths.dictionaries.root",
                    "Event and dictionary roots must be distinct",
                )
                .with_rule("nameCollision"),
            );
        }
    }
    let fields = &spec["events"]["taxonomy"];
    let mut owners: std::collections::BTreeMap<_, Vec<String>> = Default::default();
    for (name, def) in entries(fields) {
        let at = format!("spec.events.taxonomy.{name}");
        owners.entry(name).or_default().push(at.clone());
        for (frag, _) in entries(&def["fragments"]) {
            owners
                .entry(frag)
                .or_default()
                .push(format!("{at}.fragments.{frag}"));
        }
        if def.get("template").is_some() {
            placeholders(
                &def["template"],
                &def["fragments"],
                &format!("{at}.template"),
                false,
                out,
            );
        }
    }
    for (name, mut paths) in owners.into_iter().filter(|(_, paths)| paths.len() > 1) {
        paths.sort();
        out.push(
            Issue::new(
                &paths[1],
                format!(
                    "Taxonomy name '{name}' has multiple owners: {}",
                    paths.join(", ")
                ),
            )
            .with_rule("fragmentCollision"),
        );
    }
    placeholders(
        &spec["paths"]["events"]["template"],
        fields,
        "spec.paths.events.template",
        true,
        out,
    );
}

pub(crate) fn placeholders(
    value: &Value,
    defs: &Value,
    at: &str,
    filename: bool,
    out: &mut Vec<Issue>,
) {
    use template::Part;
    let Some(s) = value.as_str() else { return };
    let Ok(parts) = template::parts(s) else {
        return;
    };
    let mut error = |message: String| out.push(Issue::new(at, message).with_rule("template"));
    if filename
        && (!s.ends_with(".yaml") && !s.ends_with(".yml")
            || s.starts_with('/')
            || s.split('/').any(|p| matches!(p, "" | "." | ".."))
            || s.contains('\\'))
    {
        error(
            "Use a relative path with '/' separators and a lowercase .yaml or .yml suffix".into(),
        );
    }
    if s.split('{')
        .skip(1)
        .any(|p| p.split('}').next().is_some_and(|s| s.contains('|')))
    {
        error("A placeholder must contain only its name".into());
    }
    let mut previous = false;
    let mut any = false;
    for part in parts {
        match part {
            Part::Variable(name, _) => {
                if previous {
                    error("Adjacent placeholders need a literal separator".into());
                }
                if defs.get(&name).is_none() {
                    error(format!(
                        "Undeclared {} placeholder '{{{name}}}'",
                        if filename { "taxonomy" } else { "fragment" }
                    ));
                }
                previous = true;
                any = true;
            }
            Part::Literal(lit) => {
                if lit.contains('}') {
                    error("Unmatched '}' in template".into());
                }
                previous = false;
            }
        }
    }
    if !any {
        error("A template needs at least one declared placeholder".into());
    }
}
