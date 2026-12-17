//! Borrow a single resolved payload without copying the inherited plan.
use super::{Fields, Target, Version, effective};
use crate::{
    config::plan::Plan,
    model::entries,
    validation::fields::{deprecated, presence},
};
use serde_json::{Value, json};

pub struct Shape<'a> {
    pub version: &'a Version,
    pub target: &'a Target,
    pub fields: Fields<'a>,
    pub deprecated: bool,
}
impl<'a> Shape<'a> {
    pub fn new(plan: &'a Plan, target: &'a Target, version: &'a Version) -> Self {
        Self {
            version,
            target,
            fields: effective(version, &plan.bases[&target.target], &plan.dicts),
            deprecated: version.meta.as_ref().is_some_and(deprecated),
        }
    }
    pub fn id(&self) -> Option<&'a str> {
        self.target.versioned.then_some(&self.version.key)
    }
    pub fn current(&self) -> bool {
        self.target.current == self.version.key
    }
    pub fn required(&self, field: &Value) -> bool {
        field["required"] == true || presence(field, !self.deprecated).is_some()
    }
    pub fn projected(&self, field: &Value, plan: &Plan) -> Value {
        let mut out = json!({"type":field["type"], "required":self.required(field)});
        for (k, v) in entries(field) {
            if !matches!(k.as_str(), "required" | "type" | "policy") {
                out[k] = v.clone();
            }
        }
        expand_dictionary(&mut out, plan);
        if out["items"].is_object() {
            expand_dictionary(&mut out["items"], plan);
        }
        out
    }
}
fn expand_dictionary(field: &mut Value, plan: &Plan) {
    if let Some(name) = field["dict"].as_str()
        && let Some(values) = plan.dicts.get(name)
    {
        field.as_object_mut().unwrap().remove("dict");
        field["enum"] = json!(values);
    }
}
