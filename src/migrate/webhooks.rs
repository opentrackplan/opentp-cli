//! Assign deterministic identifiers to legacy webhooks. Identical configurations
//! share one binding even if their YAML keys were written in different orders.
use super::{
    edit,
    report::{Finding, Findings},
    scan::File,
};
use crate::{
    model::{entries, path},
    parser::{Node, Pair},
    validation::schema::settings::webhook_problems,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const KEYS: &[&str] = &["url", "method", "headers", "timeout", "retries", "cache"];
pub struct Binding<'a> {
    pub id: String,
    pub file: &'a File,
    pub pair: &'a Pair,
    pub config: Value,
    pub normalized: bool,
}

#[derive(Default)]
pub struct Webhooks<'a> {
    pub added: Vec<Binding<'a>>,
    pub dropped: Vec<Finding>,
    by_config: HashMap<Value, String>,
    ids: HashMap<&'a str, HashMap<usize, String>>,
    sources: HashMap<String, Vec<(&'a str, String)>>,
    taken: HashSet<String>,
    next: usize,
}
impl<'a> Webhooks<'a> {
    pub fn new(existing: Option<&File>) -> Self {
        let mut hooks = Self {
            next: 1,
            ..Default::default()
        };
        if let Some(existing) = existing {
            for (id, binding) in entries(&existing.data()["checks"]["bindings"]) {
                hooks.taken.insert(id.clone());
                let config = binding
                    .get("webhook")
                    .cloned()
                    .unwrap_or_else(|| json!({"__binding":binding}));
                hooks.by_config.insert(config, id.clone());
            }
        }
        hooks
    }
    pub fn references(&self, existing: Option<&File>) -> Vec<String> {
        let mut ids: Vec<_> = self
            .taken
            .iter()
            .filter(|id| {
                !existing.is_some_and(|f| f.data()["checks"]["bindings"].get(*id).is_some())
            })
            .cloned()
            .collect();
        ids.sort();
        ids
    }
    pub fn reserve(&mut self, data: &Value) {
        for (k, v) in entries(data) {
            if k == "checks" {
                self.taken.extend(
                    entries(v)
                        .filter(|(k, _)| k.starts_with("webhook-"))
                        .map(|(k, _)| k.to_owned()),
                );
            }
            self.reserve(v);
        }
        if let Some(items) = data.as_array() {
            for item in items {
                self.reserve(item)
            }
        }
    }
    pub fn id(&self, file: &str, pair: &Pair) -> Option<&str> {
        self.ids
            .get(file)?
            .get(&pair.key.range.start)
            .map(String::as_str)
    }
    pub fn collect(&mut self, file: &'a File) {
        self.visit(file, file.root(), file.data(), "");
    }
    fn visit(&mut self, file: &'a File, node: &'a Node, data: &Value, at: &str) {
        for p in node.pairs() {
            let name = &p.name;
            let child = path(at, name);
            let d = &data[name];
            if name == "x-opentp"
                && let Some(checks) = edit::resolve(file.root(), &p.value).get("checks")
                && let Some(hook) = edit::resolve(file.root(), checks).pair("webhook")
                && d["checks"]["webhook"].is_object()
            {
                let display = if file.kind == "event" {
                    child.strip_prefix("event.").unwrap_or(&child)
                } else {
                    &child
                };
                self.assign(
                    file,
                    hook,
                    &d["checks"]["webhook"],
                    format!("{display}.checks.webhook"),
                );
            }
            self.visit(file, &p.value, d, &child);
        }
        for (i, item) in node.items().iter().enumerate() {
            self.visit(file, item, &data[i], &format!("{at}[{i}]"))
        }
    }
    fn assign(&mut self, file: &'a File, pair: &'a Pair, written: &Value, at: String) {
        if let Some(id) = self.id(&file.rel, pair) {
            self.sources
                .entry(id.to_owned())
                .or_default()
                .push((&file.rel, at));
            return;
        }
        let mut config = json!({});
        for (k, v) in entries(written) {
            if !KEYS.contains(&k.as_str()) {
                self.dropped.push(file.error(&format!("{at}.{k}"),format!("Unknown webhook setting '{k}': not copied to the binding in opentp.cli.yaml (a webhook binding takes url, method, headers, timeout, retries and cache)")));
                continue;
            }
            if k == "method"
                && let Some(s) = v.as_str()
            {
                let method = s.to_ascii_uppercase();
                if matches!(method.as_str(), "GET" | "POST" | "PUT") {
                    config[k] = method.into();
                    continue;
                }
            }
            config[k] = v.clone()
        }
        let id = if let Some(id) = self.by_config.get(&config) {
            id.clone()
        } else {
            let id = loop {
                let id = format!("webhook-{}", self.next);
                self.next += 1;
                if self.taken.insert(id.clone()) {
                    break id;
                }
            };
            self.by_config.insert(config.clone(), id.clone());
            self.added.push(Binding {
                id: id.clone(),
                file,
                pair,
                normalized: config != *written,
                config,
            });
            id
        };
        self.sources
            .entry(id.clone())
            .or_default()
            .push((&file.rel, at));
        self.ids
            .entry(&file.rel)
            .or_default()
            .insert(pair.key.range.start, id);
    }
    pub fn problems(&self) -> Vec<Finding> {
        let mut errors = vec![];
        for binding in &self.added {
            let issues = webhook_problems(&binding.config);
            for (file, at) in &self.sources[&binding.id] {
                for problem in &issues {
                    errors.push(Finding::new(file,at,format!("Cannot become a webhook binding in opentp.cli.yaml ({problem}): fix the webhook configuration here and run opentp migrate again")));
                }
            }
        }
        errors
    }
    pub fn warn(&self, findings: &mut Findings) {
        findings.warnings.extend_from_slice(&self.dropped)
    }
}
