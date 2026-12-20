//! Value validation after event recognition. The sink decides whether to
//! collect paths or only update a verdict. It never receives evidence values.
use super::{constraints::failures, schema::matches_type};
use crate::{
    Spec,
    checks::{Checks, Kind},
    config::plan::Plan,
    model::{Dictionaries, entries, numbers::count, text},
    resolver::{layers::allowed, types::Registry},
    transforms::template::{Matcher, capture},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

pub(crate) trait Sink {
    fn issue(
        &mut self,
        code: &'static str,
        fragment: Option<&str>,
        id: Option<&str>,
        skipped: bool,
    );
    fn key(&mut self, _: &str) {}
    fn index(&mut self, _: usize) {}
    fn pop(&mut self) {}
    fn extras(&mut self, _: usize) {}
    fn detailed(&self) -> bool {
        false
    }
    fn done(&self) -> bool;
}

struct Literal(Option<String>);
impl Sink for Literal {
    fn issue(&mut self, code: &'static str, fragment: Option<&str>, id: Option<&str>, _: bool) {
        if self.0.is_none() {
            self.0 = Some(match fragment.or(id) {
                Some(name) => format!("Invalid value for {name} ({code})"),
                None => format!("Invalid structured value ({code})"),
            });
        }
    }
    fn done(&self) -> bool {
        self.0.is_some()
    }
}

pub(crate) fn violation(
    value: &Value,
    field: &Value,
    domains: &Dictionaries,
    definitions: &Value,
    known_member: bool,
) -> Option<String> {
    let mut sink = Literal(None);
    let eval = Evaluator {
        domains,
        registry: None,
        checks: None,
        definitions,
    };
    eval.visit(field, value, true, known_member, &mut sink);
    sink.0
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn safe_example(
    value: &Value,
    field: &Value,
    domains: &Dictionaries,
    definitions: &Value,
    checks: &Checks,
) -> bool {
    let mut sink = Literal(None);
    Evaluator {
        domains,
        registry: None,
        definitions,
        checks: Some(checks),
    }
    .visit(field, value, true, false, &mut sink);
    sink.0.is_none()
}

/// Each payload template has one slot for the lifetime of the snapshot.
/// Only plan fields can allocate a slot. Hits never add entries or evict
/// another worker's matcher, and unrecognized hits never compile one.
#[derive(Default, Debug)]
pub(crate) struct Templates(HashMap<String, OnceLock<Option<Matcher>>>);
impl Templates {
    pub(crate) fn from_plan(plan: &Plan) -> Self {
        let mut pool = Self::default();
        pool.fields(&plan.spec()["events"]["payload"]["schema"]);
        for (_, target) in entries(&plan.spec()["targets"]) {
            pool.fields(&target["schema"]);
        }
        // A merged field inherits its template verbatim from a base layer
        // or a version. Named definitions have already been resolved here.
        for event in &plan.events {
            if let Some(resolved) = event.resolved.get() {
                for target in resolved.targets.values() {
                    for version in target.versions.values() {
                        pool.fields(&version.own_schema);
                    }
                }
            }
        }
        pool
    }

    fn fields(&mut self, schema: &Value) {
        for (_, field) in entries(schema) {
            self.field(field)
        }
    }

    fn field(&mut self, field: &Value) {
        if let Some(pattern) = field["template"].as_str()
            && !self.0.contains_key(pattern)
        {
            self.0.insert(pattern.to_owned(), OnceLock::new());
        }
        if let Some(child) = field.get("items") {
            self.field(child)
        }
        if let Some(properties) = field.get("properties") {
            self.fields(properties)
        }
    }
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize) {
        (
            self.0.len(),
            self.0.values().filter(|v| v.get().is_some()).count(),
        )
    }
}

fn extract(registry: Option<&Registry>, pattern: &str, input: &str) -> Option<Value> {
    let compile = || Matcher::compile(pattern, false, Spec::December).ok();
    if let Some(cell) = registry.and_then(|r| r.templates.0.get(pattern)) {
        return cell.get_or_init(compile).as_ref()?.extract(input);
    }
    // Schema validation can check many literals of the same type before
    // there is a snapshot. Retain only the most recent literal's pattern.
    thread_local! {
        static LAST: RefCell<Option<(String, Matcher)>> = const { RefCell::new(None) };
    }
    LAST.with_borrow_mut(|cache| {
        if let Some((key, matcher)) = cache
            && key == pattern
        {
            return matcher.extract(input);
        }
        cache
            .insert((pattern.to_owned(), compile()?))
            .1
            .extract(input)
    })
}
pub(crate) struct Evaluator<'a> {
    pub domains: &'a Dictionaries,
    pub registry: Option<&'a Registry>,
    pub checks: Option<&'a Checks<'a>>,
    pub definitions: &'a Value,
}
impl Evaluator<'_> {
    fn checks(&self, field: &Value, value: &Value, frag: Option<&str>, out: &mut impl Sink) {
        for (id, params) in entries(&field["checks"]) {
            if params == false || out.done() {
                continue;
            }
            if let Some(rule) = self.definitions.get(id) {
                if !failures(value, rule).is_empty() {
                    out.issue("check", frag, Some(id), false)
                }
            } else if let Some(checks) = self.checks {
                if matches!(checks.kind(id), Kind::Unknown | Kind::Reserved)
                    || checks.is_webhook(id)
                {
                    out.issue("check", frag, Some(id), true);
                } else if !checks
                    .run(value, &json!({(id):params}), &Value::Null)
                    .is_empty()
                {
                    out.issue("check", frag, Some(id), false)
                }
            }
        }
    }
    fn scalar(
        &self,
        field: &Value,
        value: &Value,
        frag: Option<&str>,
        identity: bool,
        out: &mut impl Sink,
    ) {
        if !matches_type(text(&field["type"]), value) {
            out.issue("type", frag, None, false);
            return;
        }
        if !identity
            && allowed(field, self.domains).is_some_and(|(values, name)| {
                match name.and_then(|id| self.registry?.membership.get(id)) {
                    Some(index) => !index.contains(value),
                    None => !values.contains(value),
                }
            })
        {
            out.issue("enum", frag, None, false);
        }
        for (code, _) in failures(value, field) {
            out.issue(code, frag, None, false);
            if out.done() {
                return;
            }
        }
        self.checks(field, value, frag, out);
    }
    /// Identity has already been checked only for top-level hit fields.
    pub fn visit(&self, f: &Value, v: &Value, required: bool, identity: bool, out: &mut impl Sink) {
        if v.is_null() {
            if required {
                out.issue("required", None, None, false)
            }
            return;
        }
        if !identity && f.get("value").is_some_and(|expected| expected != v) {
            out.issue("value", None, None, false);
            if out.done() {
                return;
            }
        }
        match text(&f["type"]) {
            "object" => {
                let Some(obj) = v.as_object() else {
                    out.issue("type", None, None, false);
                    return;
                };
                let props = &f["properties"];
                if out.detailed() {
                    out.extras(obj.keys().filter(|k| props.get(*k).is_none()).count())
                }
                for (key, child) in entries(props) {
                    out.key(key);
                    self.visit(
                        child,
                        &v[key],
                        child["required"] == true || child.get("value").is_some(),
                        false,
                        out,
                    );
                    out.pop();
                    if out.done() {
                        return;
                    }
                }
            }
            "array" => {
                let Some(values) = v.as_array() else {
                    out.issue("type", None, None, false);
                    return;
                };
                if count(&f["minItems"]).is_some_and(|n| (values.len() as u64) < n) {
                    out.issue("minItems", None, None, false)
                }
                if count(&f["maxItems"]).is_some_and(|n| (values.len() as u64) > n) {
                    out.issue("maxItems", None, None, false)
                }
                if f["uniqueItems"] == true
                    && values.iter().collect::<HashSet<_>>().len() != values.len()
                {
                    out.issue("uniqueItems", None, None, false)
                }
                let item = &f["items"];
                for (i, child) in values.iter().enumerate() {
                    if out.done() {
                        return;
                    }
                    out.index(i);
                    if child.is_null() {
                        out.issue("type", None, None, false)
                    } else {
                        self.visit(item, child, true, false, out);
                        if f.get("checks").is_some() {
                            self.checks(f, child, None, out)
                        }
                    }
                    out.pop()
                }
            }
            _ => {
                self.scalar(f, v, None, identity, out);
                if out.done() {
                    return;
                }
                if let (Some(pattern), Some(input)) = (f["template"].as_str(), v.as_str()) {
                    let Some(parts) = extract(self.registry, pattern, input) else {
                        out.issue("template", None, None, false);
                        return;
                    };
                    for (name, def) in entries(&f["fragments"]) {
                        let Some(raw) = parts[name].as_str() else {
                            out.issue("template", None, None, false);
                            return;
                        };
                        let typed = capture(raw, text(&def["type"]), Spec::December);
                        self.scalar(def, &typed, Some(name), false, out);
                        if out.done() {
                            return;
                        }
                    }
                }
            }
        }
    }
}
