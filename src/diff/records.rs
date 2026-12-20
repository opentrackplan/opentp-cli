//! Declarations can change without altering a single event. Conversely an
//! unchanged event can have a different contract through a type dependency.
use super::{Changes, Impact};
use crate::{
    config::plan::Plan,
    model::{Event, entries},
    resolver::{
        Shape,
        origin::{self, Source},
    },
    snapshot::Snapshot,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn names<'a>(a: &'a Value, b: &'a Value) -> BTreeSet<&'a str> {
    entries(a)
        .chain(entries(b))
        .map(|(k, _)| k.as_str())
        .collect()
}
fn only_labels(a: &Value, b: &Value) -> bool {
    names(a, b).iter().all(|&key| {
        a[key] == b[key]
            || match key {
                "title" | "description" | "example" => true,
                "properties" | "fragments" => names(&a[key], &b[key]).iter().all(|&k| {
                    a[key][k].is_object()
                        && b[key][k].is_object()
                        && only_labels(&a[key][k], &b[key][k])
                }),
                "items" => only_labels(&a[key], &b[key]),
                _ => false,
            }
    })
}
pub(super) fn declarations(out: &mut Changes, plans: [&Plan; 2]) {
    for name in plans
        .iter()
        .flat_map(|p| p.types.declarations.keys())
        .collect::<BTreeSet<_>>()
    {
        let defs = plans.map(|p| p.types.declarations.get(name));
        let [a, b] = defs.map(|v| v.map_or(&Value::Null, |d| &d.source));
        if a == b {
            continue;
        }
        let keys = names(a, b)
            .into_iter()
            .filter(|k| a[*k] != b[*k])
            .collect::<Vec<_>>();
        let docs = only_labels(a, b);
        let kind = if a.is_null() {
            "typeAdded"
        } else if b.is_null() {
            "typeRemoved"
        } else {
            "typeChanged"
        };
        let sources = defs.map(|side| {
            side.map(|d| {
                let key = keys
                    .iter()
                    .copied()
                    .find(|k| d.source.get(*k).is_some())
                    .unwrap_or("type");
                Source::new(d.file.clone(), &[key])
            })
        });
        out.add(
            kind,
            if docs { "documentation" } else { "declaration" },
            &["declaration"],
            json!({"typeId":name,"keywords":keys}),
            sources,
            None,
        );
    }
}

pub(super) struct Nested<'a> {
    pub snapshots: [&'a Snapshot; 2],
    pub events: [&'a Event; 2],
    pub shapes: &'a [Shape<'a>; 2],
    pub field: &'a str,
    pub sensitive: bool,
    pub impact: &'a Impact,
}

fn policy(
    k: &str,
    a: &Value,
    b: &Value,
    fragment: bool,
) -> (&'static str, &'static [&'static str]) {
    let before = &a[k];
    let after = &b[k];
    match k {
        "title" | "description" | "example" => ("documentation", &["documentation"]),
        "pii" => ("review", &["privacy"]),
        "name" | "typeId" if !fragment => ("breaking", &["generatedApi"]),
        "typeId" => ("declaration", &[]),
        "type" | "value" if fragment => ("breaking", &["validation"]),
        "type" | "value" => ("breaking", &["producer", "generatedApi"]),
        "enum" => {
            let wider = after.is_null()
                || before.as_array().is_some_and(|values| {
                    let allowed = crate::model::array(after)
                        .iter()
                        .collect::<std::collections::HashSet<_>>();
                    values.iter().all(|v| allowed.contains(v))
                });
            (
                if wider { "compatible" } else { "breaking" },
                if fragment {
                    &["validation"]
                } else {
                    &["producer", "generatedApi"]
                },
            )
        }
        "required" if !fragment => (
            if after == true {
                "breaking"
            } else {
                "compatible"
            },
            &["producer", "generatedApi"],
        ),
        "minimum" | "maximum" | "minItems" | "maxItems" | "minLength" | "maxLength"
        | "exclusiveMinimum" | "exclusiveMaximum" | "uniqueItems" => {
            let tighter = if k == "uniqueItems" {
                after == true
            } else {
                after.as_f64().is_some_and(|b| {
                    before.as_f64().is_none_or(|a| {
                        if k.to_ascii_lowercase().contains("max") {
                            b < a
                        } else {
                            b > a
                        }
                    })
                })
            };
            (
                if tighter { "breaking" } else { "compatible" },
                &["validation"],
            )
        }
        _ => ("review", &["validation"]),
    }
}

impl Nested<'_> {
    fn sources(&self, path: &[String], k: &str) -> [Option<Source>; 2] {
        std::array::from_fn(|i| {
            Some(origin::nested(
                &self.snapshots[i].plan,
                self.events[i],
                &self.shapes[i],
                self.field,
                path,
                k,
            ))
        })
    }
    fn details(&self, path: &[String], k: &str) -> Value {
        let mut segments = vec![json!(self.field)];
        let mut parts = path.iter();
        while let Some(step) = parts.next() {
            match step.as_str() {
                "items" => segments.push(json!({"each":true})),
                "fragments" => segments.push(json!({"fragment":parts.next()})),
                _ => segments.push(json!(parts.next())),
            }
        }
        json!({"field":self.field,"segments":segments,"keyword":k})
    }
    pub fn compare(&self, out: &mut Changes, a: &Value, b: &Value, path: &mut Vec<String>) {
        if !path.is_empty() {
            let mut steps = path.iter();
            let mut fragment = false;
            while let Some(step) = steps.next() {
                if step == "fragments" {
                    fragment = true;
                    break;
                }
                if step == "properties" {
                    steps.next();
                }
            }
            for k in names(a, b) {
                if matches!(k, "items" | "properties" | "fragments") || a[k] == b[k] {
                    continue;
                }
                let (category, effects) = policy(k, a, b, fragment);
                let mut details = self.details(path, k);
                if self.sensitive {
                    details["redacted"] = json!(true)
                } else {
                    details["before"] = a[k].clone();
                    details["after"] = b[k].clone()
                }
                out.add(
                    "memberChanged",
                    category,
                    effects,
                    details,
                    self.sources(path, k),
                    Some(self.impact),
                );
            }
            if !(path.len() == 1 && path[0] == "items") {
                for id in names(&a["checks"], &b["checks"]) {
                    if a["checks"][id] == false && b["checks"][id] == false {
                        continue;
                    }
                    let rules = self.snapshots.map(|s| &s.plan.spec()["checks"][id]);
                    let bindings = self
                        .snapshots
                        .map(|s| &s.plan.settings["checks"]["bindings"][id]);
                    if rules[0] != rules[1] || rules[0].is_null() && bindings[0] != bindings[1] {
                        let mut details = self.details(path, "checks");
                        details["check"] = json!(id);
                        out.add(
                            "checkDefinition",
                            "review",
                            &["validation"],
                            details,
                            std::array::from_fn(|i| {
                                Some(if rules[i].is_null() {
                                    Source::settings(
                                        &self.snapshots[i].plan,
                                        &["checks", "bindings", id],
                                    )
                                } else {
                                    Source::root(&self.snapshots[i].plan, &["spec", "checks", id])
                                })
                            }),
                            Some(self.impact),
                        );
                    }
                }
            }
        }
        if a["items"].is_object() && b["items"].is_object() {
            path.push("items".into());
            self.compare(out, &a["items"], &b["items"], path);
            path.pop();
        }
        for group in ["properties", "fragments"] {
            for key in names(&a[group], &b[group]) {
                let (left, right) = (&a[group][key], &b[group][key]);
                path.extend([group.into(), key.into()]);
                if left.is_null() || right.is_null() {
                    let new = left.is_null();
                    let mut sources = self.sources(path, "");
                    sources[usize::from(!new)] = None;
                    let category = if group == "fragments" {
                        "review"
                    } else if !new || right["required"] == true {
                        "breaking"
                    } else {
                        "compatible"
                    };
                    let effects: &[&str] = if group == "fragments" {
                        &["validation"]
                    } else {
                        &["producer", "generatedApi"]
                    };
                    out.add(
                        if new { "memberAdded" } else { "memberRemoved" },
                        category,
                        effects,
                        self.details(path, group),
                        sources,
                        Some(self.impact),
                    )
                } else {
                    self.compare(out, left, right, path)
                }
                path.truncate(path.len() - 2);
            }
        }
    }
}
