//! Collect diagnostics and references once at their written paths. Values and
//! user-named maps may contain keys that would be reserved elsewhere.
use super::schema::{event_path, valid_id};
use crate::{
    checks::pattern,
    diagnostics::Issue,
    model::{entries, path},
    parser::Document,
};
use serde::Serialize;
use serde_json::Value;

pub const MERGE: &str =
    "YAML merge keys (<<) are not supported: write the keys out or use an alias";
pub const EXCLUSIVE: &str = "Field can have only one of: enum, dict, or value";
pub const POLICY_EVENT: &str =
    "policy is set on catalog and common fields in opentp.yaml, not in events";
pub const REMOVED: &str = "x-opentp was removed in 2026-09: move checks to 'checks', keygen to opentp.cli.yaml 'keygen', delete 'role'";
pub const REMOVED_REQUIRED: &str =
    "valueRequired was removed in 2026-09: set 'policy' on the catalog or common field";
pub const WEBHOOK: &str = "Webhook checks are bound in opentp.cli.yaml (checks.bindings.<id>.webhook); refer to them by id";

#[derive(Clone, Debug, Serialize)]
pub struct CheckRef {
    pub path: String,
    pub id: String,
    pub params: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct DictRef {
    pub path: String,
    pub dict: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}
#[derive(Default, Debug, Clone)]
pub struct Walk {
    pub(crate) checked_structure: bool,
    pub issues: Vec<Issue>,
    pub checks: Vec<CheckRef>,
    pub dicts: Vec<DictRef>,
    event: bool,
}
pub fn invalid_id(id: &str) -> String {
    format!(
        "Invalid check id '{id}': it must start with a letter and contain only letters, digits, '_', '.' or '-'"
    )
}
pub fn check_regex(value: &Value, at: &str, out: &mut Vec<Issue>) {
    if let Some(p) = value.as_str()
        && let Err(reason) = pattern::check(p, "u")
    {
        out.push(Issue::new(
            at,
            format!("Invalid regex: SyntaxError: {reason}"),
        ))
    }
}

impl Walk {
    pub fn new(doc: &Document, event: bool) -> Self {
        let mut walk = Self {
            event,
            ..Self::default()
        };
        for at in &doc.merges {
            walk.issues
                .push(Issue::new(if event { event_path(at) } else { at }, MERGE))
        }
        walk.visit(&doc.value, "", None);
        walk
    }
    fn definition(&mut self, def: &Value, at: &str, payload: bool) {
        if payload
            && ["value", "enum", "dict"]
                .iter()
                .filter(|k| def.get(**k).is_some())
                .count()
                > 1
        {
            self.issues.push(Issue::new(at, EXCLUSIVE));
        }
        check_regex(&def["pattern"], &path(at, "pattern"), &mut self.issues);
    }
    fn target(&mut self, v: &Value, at: &str) {
        if !v["schema"].is_object() && v["current"].is_string() {
            for (k, def) in entries(v) {
                if k != "current" && def.is_object() {
                    self.visit(def, &path(at, k), None)
                }
            }
        } else {
            self.visit(v, at, None)
        }
    }
    fn visit(&mut self, v: &Value, at: &str, field: Option<&str>) {
        if let Some(arr) = v.as_array() {
            for (i, item) in arr.iter().enumerate() {
                self.visit(item, &format!("{at}[{i}]"), field)
            }
        }
        for (k, v) in entries(v) {
            let mut p = path(at, k);
            if self.event && at == "event" && matches!(k.as_str(), "payload" | "taxonomy") {
                p = k.clone()
            }
            match k.as_str() {
                "x-opentp" => self.issues.push(Issue::new(p, REMOVED)),
                "valueRequired" => self.issues.push(Issue::new(p, REMOVED_REQUIRED)),
                "enum" if v.as_array().is_some_and(Vec::is_empty) => self
                    .issues
                    .push(Issue::new(p, "enum must have at least one value")),
                "value" | "example" | "enum" | "values" => (),
                _ if k.starts_with("x-") => (),
                "checks" if p != "spec.checks" => {
                    for (id, params) in entries(v) {
                        self.checks.push(CheckRef {
                            path: p.clone(),
                            id: id.clone(),
                            params: params.clone(),
                            field: field.map(str::to_owned),
                        })
                    }
                }
                "schema" => {
                    let payload = p != "spec.events.pii.schema";
                    for (name, def) in entries(v) {
                        let child = path(&p, name);
                        if !def.is_object() {
                            self.issues.push(Issue::new(child,if payload{"Field definition must be a mapping (write {} to list the field)"}else{"Field definition must be a mapping"}));
                            continue;
                        }
                        self.definition(def, &child, payload);
                        if def["items"].is_object() {
                            self.definition(&def["items"], &path(&child, "items"), payload)
                        }
                        if self.event && def.get("policy").is_some() {
                            self.issues
                                .push(Issue::new(path(&child, "policy"), POLICY_EVENT))
                        }
                        self.visit(def, &child, Some(name))
                    }
                }
                "taxonomy" | "fragments" | "targets" | "checks" => {
                    for (name, def) in entries(v) {
                        self.visit(def, &path(&p, name), field)
                    }
                }
                "payload" if self.event && p == "payload" => {
                    if v["schema"].is_object() || v["current"].is_string() || !v.is_object() {
                        self.target(v, &p)
                    } else {
                        for (k, value) in entries(v) {
                            self.target(value, &path(&p, k))
                        }
                    }
                }
                _ => {
                    if k == "dict" && (field.is_some() || !at.is_empty()) {
                        self.dicts.push(DictRef {
                            path: p.clone(),
                            dict: v.clone(),
                            field: field.map(str::to_owned),
                        });
                    }
                    self.visit(v, &p, field)
                }
            }
        }
    }
    pub fn invalid_ids(&self) -> impl Iterator<Item = Issue> + '_ {
        self.checks
            .iter()
            .filter(|r| !valid_id(&r.id))
            .map(|r| Issue::new(path(&r.path, &r.id), invalid_id(&r.id)))
    }
}
