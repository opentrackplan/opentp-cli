//! Portable checks for 2026-11. This pass only consults the resolved plan.
//! Local bindings, severity settings and event exceptions cannot alter the result.
use super::{Validator, constraints::portable, fields};
use crate::{
    config::plan::Plan,
    diagnostics::Issue,
    model::{Dictionaries, entries, text},
    resolver::layers::allowed,
};
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap};

fn enabled<'a>(
    checks: &'a Value,
    definitions: &'a Value,
) -> impl Iterator<Item = (&'a str, &'a Value)> {
    entries(checks).filter_map(|(id, value)| {
        (value == true)
            .then(|| definitions.get(id).map(|d| (id.as_str(), d)))
            .flatten()
    })
}

fn check_scalar(value: &Value, checks: &Value, definitions: &Value) -> Option<String> {
    enabled(checks, definitions).find_map(|(id, rule)| {
        portable(value, rule)
            .into_iter()
            .next()
            .map(|message| format!("{message} (spec.checks.{id})"))
    })
}

fn violation(
    value: &Value,
    field: &Value,
    dicts: &Dictionaries,
    definitions: &Value,
    example: bool,
) -> Option<String> {
    let issues = if example {
        fields::examples(value, field, dicts)
    } else {
        fields::value_problems(value, field, dicts)
    };
    if let Some(problem) = issues.first() {
        return Some(format!("{}{}", problem.message, problem.suffix));
    }
    if let Some(items) = value.as_array() {
        for (i, item) in items.iter().enumerate() {
            for rule in [field, &field["items"]] {
                if let Some(message) = check_scalar(item, &rule["checks"], definitions) {
                    return Some(format!("Item {i}: {message}"));
                }
            }
        }
        None
    } else {
        check_scalar(value, &field["checks"], definitions)
    }
}

/// Preserve a bad example written here so the validator can point at it.
/// Only the derived copy of an earlier example can disappear.
pub(crate) fn prune_example(
    field: &mut Value,
    own: &Value,
    dicts: &Dictionaries,
    definitions: &Value,
) {
    if own.get("example").is_none()
        && let Some(example) = field.get("example")
        && violation(example, field, dicts, definitions, true).is_some()
        && let Some(map) = field.as_object_mut()
    {
        map.shift_remove("example");
    }
}

/// A field may have a bound at the declaration and several in portable checks.
/// Only equal keyword names in the field itself were replaced by layer merge.
fn empty_interval(ty: &str, field: &Value, parent: &Value, definitions: &Value) -> Option<String> {
    let bounds: &[(&str, bool, bool)] = match ty {
        "number" | "integer" => &[
            ("minimum", true, false),
            ("exclusiveMinimum", true, true),
            ("maximum", false, false),
            ("exclusiveMaximum", false, true),
        ],
        "string" => &[("minLength", true, false), ("maxLength", false, false)],
        "array" => &[("minItems", true, false), ("maxItems", false, false)],
        _ => return None,
    };
    let mut low = (f64::NEG_INFINITY, false, "", "");
    let mut high = (f64::INFINITY, false, "", "");
    for (id, rule) in std::iter::once(("", field))
        .chain(enabled(&field["checks"], definitions))
        .chain(enabled(parent, definitions))
    {
        for &(name, lower, exclusive) in bounds {
            let Some(number) = rule[name].as_f64() else {
                continue;
            };
            let bound = if lower { &mut low } else { &mut high };
            if (if lower {
                number > bound.0
            } else {
                number < bound.0
            }) || (number == bound.0 && exclusive)
            {
                *bound = (number, exclusive, name, id);
            }
        }
    }
    let lower = if low.1 {
        low.0.floor() + 1.
    } else {
        low.0.ceil()
    };
    let upper = if high.1 {
        high.0.ceil() - 1.
    } else {
        high.0.floor()
    };
    if low.0 > high.0
        || (low.0 == high.0 && (low.1 || high.1))
        || (ty == "integer" && lower > upper)
    {
        let label = |(n, _, name, id): (f64, bool, &str, &str)| {
            if id.is_empty() {
                format!("{name}={n}")
            } else {
                format!("spec.checks.{id}.{name}={n}")
            }
        };
        return Some(format!(
            "Empty {ty} interval between {} and {}",
            label(low),
            label(high)
        ));
    }
    None
}

#[derive(Clone, Debug)]
struct Failure {
    rule: &'static str,
    suffix: String,
    message: String,
}

/// A cache belongs to one immutable plan, so a dictionary name identifies one
/// exact sequence of typed values. The effective constraints are part of the key.
#[derive(Default)]
pub(super) struct Cache(RefCell<HashMap<(Value, Value), Vec<Failure>>>);

fn analyze(field: &Value, parent: &Value, plan: &Plan) -> Vec<Failure> {
    let ty = text(&field["type"]);
    let definitions = &plan.spec()["checks"];
    let mut out = vec![];
    let mut fail = |rule, suffix: String, message: String| {
        out.push(Failure {
            rule,
            suffix,
            message,
        })
    };
    if let Some(message) = empty_interval(ty, field, parent, definitions) {
        fail("interval", String::new(), message);
    }
    if let Some(name) = field["dict"].as_str() {
        if let Some(declared) = plan.dict_types.get(name) {
            if !ty.is_empty() && declared != ty && !(declared == "integer" && ty == "number") {
                fail(
                    "dictionaryType",
                    ".dict".into(),
                    format!(
                        "Field type '{ty}' cannot use dictionary '{name}' with dict.type '{declared}'"
                    ),
                );
                return out;
            }
        } else {
            // The declaration walk reports a missing reference once at the
            // source, including unused declarations and ignored event fields.
            return out;
        }
    }
    if let Some(value) = field.get("value")
        && let Some(message) = violation(value, field, &plan.dicts, definitions, false)
    {
        fail("finiteSet", ".value".into(), message);
    }
    if let Some((choices, dict)) = allowed(field, &plan.dicts) {
        for (i, value) in choices.iter().enumerate() {
            if let Some(message) = violation(value, field, &plan.dicts, definitions, false)
                .or_else(|| check_scalar(value, parent, definitions))
            {
                if let Some(name) = dict {
                    fail(
                        "finiteSet",
                        ".dict".into(),
                        format!("Dictionary '{name}', dict.values[{i}]: {message}"),
                    );
                } else {
                    fail("finiteSet", format!(".enum[{i}]"), message);
                }
            }
        }
    }
    if let Some(value) = field.get("example")
        && let Some(message) = violation(value, field, &plan.dicts, definitions, true)
    {
        fail("example", ".example".into(), message);
    }
    out
}

impl Validator<'_> {
    pub(super) fn contract(&self, field: &Value, at: &str, origins: &[&str], out: &mut Vec<Issue>) {
        if self.plan.profile() != crate::Spec::November {
            return;
        }
        for (rule, parent, suffix) in [
            (field, &Value::Null, ""),
            (&field["items"], &field["checks"], ".items"),
        ] {
            if !rule.is_object() {
                continue;
            }
            let failures = if rule["dict"].is_string() {
                let key = (rule.clone(), parent.clone());
                self.contracts
                    .0
                    .borrow_mut()
                    .entry(key)
                    .or_insert_with(|| analyze(rule, parent, self.plan))
                    .clone()
            } else {
                analyze(rule, parent, self.plan)
            };
            for failure in failures {
                let path = format!("{at}{suffix}{}", failure.suffix);
                let mut message = failure.message;
                if !origins.is_empty() {
                    message.push_str(&format!(" (from {})", origins.join(", ")));
                }
                out.push(Issue::new(path, message).with_rule(failure.rule));
            }
        }
    }

    pub(super) fn declarations(&self, out: &mut Vec<Issue>) {
        if self.plan.profile() != crate::Spec::November {
            return;
        }
        let ev = &self.plan.spec()["events"];
        for (name, def) in entries(&ev["taxonomy"]) {
            let at = format!("spec.events.taxonomy.{name}");
            self.contract(def, &at, &[], out);
            for (frag, rule) in entries(&def["fragments"]) {
                self.contract(rule, &format!("{at}.fragments.{frag}"), &[], out);
            }
        }
        for key in ["kind", "masker"] {
            if let Some(def) = ev["pii"][key].as_object() {
                let mut rule = Value::Object(def.clone());
                rule["type"] = "string".into();
                self.contract(&rule, &format!("spec.events.pii.{key}"), &[], out);
            }
        }
        for (name, def) in entries(&ev["pii"]["schema"]) {
            self.contract(def, &format!("spec.events.pii.schema.{name}"), &[], out);
        }
        // Check the declarations even when no event selects a given target.
        let mut seen = std::collections::HashSet::new();
        for base in self.plan.bases.values() {
            for site in &base.sites {
                if seen.insert(&site.path) {
                    let origins = base.fields[&site.name]
                        .sites
                        .iter()
                        .take_while(|path| *path != &site.path)
                        .map(String::as_str)
                        .collect::<Vec<_>>();
                    self.contract(&site.merged, &site.path, &origins, out);
                }
            }
        }
    }
}
