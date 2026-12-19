pub mod pattern;
pub mod rules;
#[cfg(not(target_arch = "wasm32"))]
pub mod webhook;

use crate::{
    config::settings::Severity,
    diagnostics::Issue,
    model::{entries, text},
    validation::{
        constraints::portable,
        document::{CheckRef, WEBHOOK},
    },
};
use indexmap::IndexSet;
use rules::{NAMES, builtin, fail};
use serde_json::Value;
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Reserved,
    Portable,
    Binding,
    Rule,
    Unknown,
}

pub const UNMATCHED_EVENT_PATH: &str = "unmatchedEventPath";
pub const TOOL_RULES: &[&str] = &["overlap", "unknownCheck", UNMATCHED_EVENT_PATH];

pub fn tool_rule(v: &Value) -> bool {
    TOOL_RULES.contains(&text(v))
}
pub fn unknown(id: &str) -> String {
    format!(
        "Unknown check '{id}': not in spec.checks, not a built-in check, not bound in opentp.cli.yaml"
    )
}
pub fn skipped_checks(ids: &[String]) -> Vec<Value> {
    ids.iter()
        .map(|id| serde_json::json!({"id":id, "reason":"webhook_offline"}))
        .collect()
}

pub struct Checks<'a> {
    spec: &'a Value,
    bindings: &'a Value,
    pub plan_webhooks: &'a [String],
    pub skipped: RefCell<IndexSet<String>>,
    #[cfg(not(target_arch = "wasm32"))]
    webhooks: bool,
    #[cfg(not(target_arch = "wasm32"))]
    client: webhook::Client,
}
impl<'a> Checks<'a> {
    pub fn new(spec: &'a Value, bindings: &'a Value, webhooks: bool) -> Self {
        #[cfg(target_arch = "wasm32")]
        let _ = webhooks;
        Self {
            spec,
            bindings,
            plan_webhooks: &[],
            skipped: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            webhooks,
            #[cfg(not(target_arch = "wasm32"))]
            client: Default::default(),
        }
    }
    pub fn skipped_ids(&self) -> Vec<String> {
        let mut ids: Vec<_> = self.skipped.borrow().iter().cloned().collect();
        ids.sort();
        ids
    }
    pub fn has(&self, id: &str) -> bool {
        NAMES.contains(&id)
    }
    pub fn kind(&self, id: &str) -> Kind {
        if id == "webhook" {
            return Kind::Reserved;
        }
        if self.spec.get(id).is_some() {
            return Kind::Portable;
        }
        if let Some(binding) = self.bindings.get(id) {
            if binding["rule"].as_str().is_some_and(|rule| !self.has(rule)) {
                return Kind::Unknown;
            }
            return Kind::Binding;
        }
        if self.has(id) {
            Kind::Rule
        } else {
            Kind::Unknown
        }
    }
    pub fn is_webhook(&self, id: &str) -> bool {
        self.kind(id) == Kind::Binding && self.bindings[id].get("webhook").is_some()
    }
    pub fn binding_problems(&self) -> Vec<String> {
        let mut out = vec![];
        for (id, binding) in entries(self.bindings) {
            let path = format!("checks.bindings.{id}");
            if id == "webhook" {
                out.push(format!(
                    "{path}: 'webhook' is reserved; give the binding another id"
                ));
                continue;
            }
            if self.has(id) {
                out.push(format!(
                    "{path}: '{id}' is already a built-in check; choose another id"
                ))
            }
            if self.spec.get(id).is_some() {
                out.push(format!(
                    "{path}: '{id}' is already defined in spec.checks (opentp.yaml)"
                ))
            }
            if let Some(rule) = binding["rule"].as_str() {
                if rule == "webhook" {
                    out.push(format!(
                        "{path}.rule: 'webhook' is not a rule; bind it as {{ webhook: {{ url }} }}"
                    ))
                } else if !self.has(rule) {
                    out.push(format!("{path}.rule: unknown rule '{rule}' (use a built-in check or a webhook binding)"))
                }
            }
        }
        out
    }
    pub fn classify(&self, r: &CheckRef, severity: Severity) -> Option<Issue> {
        if r.params == false {
            return None;
        }
        let id = &r.id;
        let path = format!("{}.{id}", r.path);
        match self.kind(id) {
            Kind::Reserved => Some(Issue::new(path, WEBHOOK)),
            Kind::Portable if !r.params.is_boolean() => Some(Issue::new(
                path,
                format!("Check '{id}' is defined in spec.checks: set it to true or false"),
            )),
            Kind::Unknown if severity != Severity::Off => {
                let msg = if self.plan_webhooks.contains(id) {
                    format!(
                        "Unknown check '{id}': its webhook binding comes from the plan repository's opentp.cli.yaml and is not run in an application repository"
                    )
                } else if let Some(rule) = self.bindings[id]["rule"].as_str() {
                    format!("Check '{id}' is bound to rule '{rule}', which is not a built-in check")
                } else {
                    unknown(id)
                };
                let issue = Issue::new(path, msg).with_rule("unknownCheck");
                Some(if severity == Severity::Error {
                    issue
                } else {
                    issue.warning()
                })
            }
            _ => None,
        }
    }
    pub fn shadow_warnings(&self) -> Vec<Issue> {
        entries(self.spec)
            .filter(|(k, _)| *k != "webhook" && self.has(k))
            .map(|(k, _)| {
                Issue::new(
                    format!("spec.checks.{k}"),
                    format!("spec.checks.{k} shadows the tool check '{k}'"),
                )
                .at("opentp.yaml")
                .warning()
            })
            .collect()
    }
    pub fn portable_only(&self, checks: &Value) -> Value {
        Value::Object(
            entries(checks)
                .filter(|(k, _)| self.kind(k) == Kind::Portable)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        )
    }
    pub fn run(&self, value: &Value, checks: &Value, ctx: &Value) -> Vec<Value> {
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
        let mut results = vec![];
        for (id, params) in entries(checks) {
            if params == false {
                continue;
            }
            let result = match self.kind(id) {
                Kind::Unknown | Kind::Reserved => continue,
                Kind::Portable => {
                    if params != true {
                        continue;
                    }
                    let problems = portable(value, &self.spec[id]);
                    if problems.is_empty() {
                        continue;
                    }
                    fail(
                        "PORTABLE_CHECK_FAILED",
                        problems
                            .into_iter()
                            .map(|p| format!("{p} (check '{id}')"))
                            .collect::<Vec<_>>()
                            .join("; "),
                    )
                }
                Kind::Binding if self.is_webhook(id) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if self.webhooks {
                        self.client
                            .call(value, &self.bindings[id]["webhook"], ctx, params)
                    } else {
                        self.skipped.borrow_mut().insert(id.clone());
                        continue;
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        self.skipped.borrow_mut().insert(id.clone());
                        continue;
                    }
                }
                kind => {
                    let (name, params) = if kind == Kind::Binding {
                        let b = &self.bindings[id];
                        (
                            text(&b["rule"]),
                            if params == true { &b["params"] } else { params },
                        )
                    } else {
                        (id.as_str(), params)
                    };
                    builtin(name, value, params)
                }
            };
            if result["valid"] != true {
                results.push(result)
            }
        }
        results
    }
}
