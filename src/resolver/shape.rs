//! Borrow a single resolved payload without copying the inherited plan.
use super::{Fields, Target, Version, effective};
use crate::{
    config::plan::Plan,
    model::entries,
    validation::fields::{deprecated, presence},
};
use serde_json::{Value, json};

#[cfg(test)]
thread_local! {
    static VISITS: std::cell::RefCell<Option<Vec<(String, String)>>> = const { std::cell::RefCell::new(None) };
}

pub struct Shape<'a> {
    pub version: &'a Version,
    pub target: &'a Target,
    pub fields: Fields<'a>,
    pub deprecated: bool,
}
impl<'a> Shape<'a> {
    pub fn new(plan: &'a Plan, target: &'a Target, version: &'a Version) -> Self {
        #[cfg(test)]
        VISITS.with_borrow_mut(|v| {
            if let Some(v) = v {
                v.push((target.target.clone(), version.key.clone()));
            }
        });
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
        if plan.profile() == crate::Spec::December {
            project_children(&mut out, plan);
            return out;
        }
        expand_dictionary(&mut out, plan);
        if out["items"].is_object() {
            expand_dictionary(&mut out["items"], plan);
        }
        out
    }
}
/// Strip private merge metadata at the boundary, leaving only the effective
/// kind, nominal ID, visible metadata and concrete constraints.
pub(crate) fn project_children(field: &mut Value, plan: &Plan) {
    if !field.is_object() {
        return;
    }
    expand_dictionary(field, plan);
    let obj = field.as_object_mut().unwrap();
    for key in ["typeLimits", "typeParents", "titleFrom"] {
        obj.shift_remove(key);
    }
    if let Some(item) = obj.get_mut("items") {
        project_children(item, plan)
    }
    for k in ["properties", "fragments"] {
        if let Some(props) = obj.get_mut(k).and_then(Value::as_object_mut) {
            for (_, v) in props {
                if k == "properties" {
                    v["required"] = json!(v["required"] == true || v.get("value").is_some())
                }
                project_children(v, plan);
            }
        }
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

#[cfg(test)]
#[test]
fn client_runs_only_materialize_selected_current_payloads_after_validation() {
    use crate::{
        cli::{Command, Options},
        diagnostics::Log,
        mcp::Store,
    };
    let options = Options {
        command: Command::Mcp,
        root: "tests/clients/plan".into(),
        ..Default::default()
    };
    let (mut store, groups) = Store::start(&options, Log::new("fatal", false).unwrap()).unwrap();
    let snapshot = store.current().unwrap();
    for (run, target) in [(2, "web"), (3, "android"), (4, "ios")] {
        VISITS.with_borrow_mut(|v| *v = Some(Vec::new()));
        let result = snapshot
            .call(
                groups,
                "generate",
                &json!({"run":run,"keys":["auth::login"]}),
            )
            .unwrap();
        assert_eq!(result["eventCount"], 1);
        VISITS.with_borrow_mut(|items| {
            assert_eq!(
                items.take().unwrap(),
                [(target.to_string(), "v2".to_string())]
            )
        });
    }
}
