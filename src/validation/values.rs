use super::{
    Validator,
    fields::{self, always, code_name, deprecated, presence, unknown_field},
    ignore::Ignores,
};
use crate::{
    diagnostics::Issue,
    model::{Event, array, entries},
    resolver::{
        Effective, UNVERSIONED, effective,
        layers::{Base, BaseField, restriction},
    },
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn push(out: &mut Vec<Issue>, at: &str, problems: Vec<fields::Problem>) {
    out.extend(
        problems
            .into_iter()
            .map(|p| Issue::new(format!("{at}{}", p.suffix), p.message)),
    )
}
fn needs_policy(b: &BaseField, written: Option<&Value>) -> Option<&'static str> {
    let policy = b.policy.as_deref()?;
    let Some(w) = written else {
        return Some("every event must list it");
    };
    match policy {
        "restricted" if !b.restricted_after_policy && restriction(w).is_none() => {
            Some(if b.field["type"] == "array" {
                "every event must restrict it with a value (enum and dict are not allowed on arrays)"
            } else {
                "every event must restrict it with value, enum or dict"
            })
        }
        "fixed" if !b.fixed_after_policy && w.get("value").is_none() => {
            Some("every event must set its value")
        }
        _ => None,
    }
}
fn named_by_event(entry: &Effective<'_>) -> bool {
    entry
        .event
        .is_some_and(|v| v.get("name").is_some() || entry.base.is_none_or(|b| !b.common))
}
struct Site<'a> {
    name: &'a str,
    at: &'a str,
    written: &'a Value,
    field: &'a Value,
    event: Option<&'a Event>,
    example: bool,
}
impl Validator<'_> {
    pub(super) fn run_checks(
        &self,
        value: &Value,
        checks: &Value,
        name: &str,
        key: &str,
        at: &str,
        out: &mut Vec<Issue>,
    ) {
        if !checks.as_object().is_some_and(|m| !m.is_empty()) {
            return;
        }
        let mut run = |v: &Value, path: &str| {
            let ctx = json!({"fieldName":name,"eventKey":key,"fieldPath":path});
            for result in self.checks.run(v, checks, &ctx) {
                let msg = result["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Validation failed");
                out.push(Issue::new(path, msg));
            }
        };
        if let Some(items) = value.as_array() {
            for (i, item) in items.iter().enumerate() {
                run(item, &format!("{at}[{i}]"))
            }
        } else {
            run(value, at)
        }
    }
    pub(super) fn check_base(&self, out: &mut Vec<Issue>) {
        let mut seen = HashSet::new();
        let all = Base::new(&self.plan.config, "all", &Default::default());
        for base in std::iter::once(&all).chain(self.plan.bases.values()) {
            for s in &base.sites {
                if !seen.insert(&s.path) {
                    continue;
                }
                self.check_site(
                    Site {
                        name: &s.name,
                        at: &s.path,
                        written: &s.written,
                        field: &s.merged,
                        event: None,
                        example: true,
                    },
                    out,
                );
            }
        }
    }
    fn check_site(&self, site: Site<'_>, out: &mut Vec<Issue>) {
        let Site {
            name,
            at,
            written: w,
            field: f,
            event,
            example,
        } = site;
        let key = event.map_or("", |e| e.key.as_str());
        let dicts = &self.plan.dicts;
        let checks = &f["checks"];
        let item_checks = &f["items"]["checks"];
        if w.get("value").is_some() {
            let path = format!("{at}.value");
            let value = &f["value"];
            if event.is_some() {
                push(out, &path, fields::value_problems(value, f, dicts))
            }
            self.run_checks(value, checks, name, key, &path, out);
            if value.is_array() {
                self.run_checks(value, item_checks, name, key, &path, out)
            }
        } else if event.is_some() && f.get("value").is_some() && w["checks"].is_object() {
            self.run_checks(
                &f["value"],
                &w["checks"],
                name,
                key,
                &format!("{at}.value"),
                out,
            );
        }
        for (def, merged, prefix) in [(w, f, ""), (&w["items"], &f["items"], ".items")] {
            let members = array(&def["enum"]);
            if members.is_empty() || (prefix.is_empty() && f["type"] == "array") {
                continue;
            }
            let portable = self.checks.portable_only(&merged["checks"]);
            for (i, value) in members.iter().enumerate() {
                let path = format!("{at}{prefix}.enum[{i}]");
                if event.is_some() {
                    push(out, &path, fields::value_problems(value, merged, dicts))
                }
                self.run_checks(value, &portable, name, key, &path, out)
            }
        }
        if example && let Some(value) = w.get("example") {
            let path = format!("{at}.example");
            if event.is_some() {
                push(out, &path, fields::examples(value, f, dicts))
            }
            self.run_checks(
                value,
                &self.checks.portable_only(checks),
                name,
                key,
                &path,
                out,
            );
            if value.is_array() {
                self.run_checks(
                    value,
                    &self.checks.portable_only(item_checks),
                    name,
                    key,
                    &path,
                    out,
                )
            }
        }
        let pii = &self.plan.spec()["events"]["pii"];
        if w["pii"].is_object() && f["pii"].is_object() && pii.is_object() {
            if event.is_some() {
                push(
                    out,
                    at,
                    fields::pii_problems(&f["pii"], pii, true, Some(&w["pii"]), dicts),
                )
            }
            for (k, _) in entries(&w["pii"]) {
                let def = if matches!(k.as_str(), "kind" | "masker") {
                    &pii[k]
                } else {
                    &pii["schema"][k]
                };
                if let Some(value) = f["pii"].get(k) {
                    self.run_checks(
                        value,
                        &def["checks"],
                        &format!("{name}.pii.{k}"),
                        key,
                        &format!("{at}.pii.{k}"),
                        out,
                    )
                }
            }
        }
    }
    pub(super) fn payload(&self, e: &Event, ig: &Ignores<'_>, out: &mut Vec<Issue>) -> Vec<String> {
        let p = self.plan;
        let resolved = e.resolved(&p.config, &p.dicts);
        out.extend_from_slice(&resolved.issues);
        let mut written_paths = vec![];
        let mut once = HashSet::new();
        for (target, t) in &resolved.targets {
            let base = &p.bases[target];
            for (k, v) in t.versions.iter() {
                let prefix = if k == UNVERSIONED {
                    format!("payload.{target}.schema")
                } else {
                    format!("payload.{target}.{k}.schema")
                };
                let start = out.len();
                let exempt = v.meta.as_ref().is_some_and(deprecated);
                let fields = effective(&v.schema, base, &p.dicts);
                for (&name, entry) in &fields {
                    let Some(w) = entry.event else { continue };
                    let at = format!("{prefix}.{name}");
                    if entry.base.is_none() {
                        out.push(Issue::new(
                            at,
                            unknown_field(name, target, base.fields.keys().map(String::as_str)),
                        ));
                        continue;
                    }
                    let ignored = ig.fields.contains(name);
                    let mut weakened = false;
                    for problem in &entry.problems {
                        if ignored && problem.rule == "narrowing" {
                            continue;
                        }
                        weakened |= problem.rule == "required";
                        let path = if problem.keyword.is_empty() {
                            at.clone()
                        } else {
                            format!("{at}.{}", problem.keyword)
                        };
                        out.push(Issue::new(path, &problem.message))
                    }
                    let own = v.own_schema.get(name);
                    if let Some(own) = own {
                        for problem in fields::unknown_keywords(own)
                            .into_iter()
                            .chain(fields::typed_keywords(name, own, &entry.field))
                        {
                            let path = format!("{}.{name}{}", v.written_path, problem.suffix);
                            if once.insert((path.clone(), problem.message.clone())) {
                                out.push(Issue::new(path, problem.message))
                            }
                        }
                    }
                    if w["required"] == false
                        && !weakened
                        && let Some(reason) = presence(&entry.field, !exempt)
                    {
                        out.push(Issue::new(&at, always(name, reason)))
                    }
                    if !ignored {
                        self.check_site(
                            Site {
                                name,
                                at: &at,
                                written: w,
                                field: &entry.field,
                                event: Some(e),
                                example: own.is_some_and(|def| def.get("example").is_some()),
                            },
                            out,
                        );
                    }
                }
                if !exempt {
                    for (name, b) in &base.fields {
                        if ig.fields.contains(name.as_str()) {
                            continue;
                        }
                        if let Some(policy) = &b.policy
                            && let Some(need) = needs_policy(b, v.schema.get(name))
                        {
                            out.push(Issue::new(
                                format!("{prefix}.{name}"),
                                format!("Field '{name}' has policy '{policy}': {need}"),
                            ))
                        }
                    }
                }
                let mut names: HashMap<&str, &str> = HashMap::new();
                for (&name, entry) in &fields {
                    if entry.base.is_none() {
                        continue;
                    }
                    let code = code_name(name, &entry.field);
                    if let Some(&first) = names.get(code) {
                        let at = if named_by_event(entry) {
                            name
                        } else if named_by_event(&fields[first]) {
                            first
                        } else {
                            continue;
                        };
                        if !ig.fields.contains(at) {
                            out.push(Issue::new(
                                format!("{prefix}.{at}"),
                                fields::code_conflict(code, first, name),
                            ))
                        }
                    } else {
                        names.insert(code, name);
                    }
                }
                if !e.structure.is_empty() && prefix != v.written_path {
                    for i in &out[start..] {
                        if let Some(rest) = i.path.strip_prefix(&prefix)
                            && rest.starts_with('.')
                        {
                            written_paths.push(format!("{}{rest}", v.written_path))
                        }
                    }
                }
            }
        }
        written_paths
    }
}
