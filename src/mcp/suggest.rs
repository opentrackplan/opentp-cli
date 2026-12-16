//! Build a draft using the same path parser, key generator, policy and
//! constraint checks as validation. Missing policy values remain placeholders.
use super::{Snapshot, validate};
use crate::{
    config::plan::Plan,
    model::{Object, display, entries, text},
    parser::{Document, yaml},
    resolver::layers::BaseField,
    transforms::template::{self, Part},
    validation::draft,
};
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::collections::HashMap;

fn placeholder(base: &BaseField) -> Value {
    let fixed = base.policy.as_deref() == Some("fixed") && !base.fixed_after_policy;
    let restricted = base.policy.as_deref() == Some("restricted") && !base.restricted_after_policy;
    if !fixed && !restricted {
        return json!({});
    }
    if let Some(value) = base.field.get("value") {
        return json!({"value":value});
    }
    if base.field["type"] == "array" {
        return json!({"value":["<...>"]});
    }
    if fixed {
        json!({"value":"<...>"})
    } else {
        json!({"enum":["<...>"]})
    }
}
fn payload(p: &Plan) -> Value {
    let mut targets = json!({});
    let mut names = IndexSet::new();
    for (id, base) in &p.bases {
        let mut fields = json!({});
        for (k, v) in &base.fields {
            if v.policy.is_some() {
                fields[k] = placeholder(v);
                names.insert(k);
            }
        }
        targets[id] = json!({"schema":fields});
    }
    let mut shared = json!({});
    for name in names {
        let field = entries(&targets)
            .find_map(|(_, v)| v["schema"].get(name))
            .expect("field with policy");
        for (id, base) in &p.bases {
            if let Some(written) = targets[id]["schema"].get(name) {
                if written != field {
                    return targets;
                }
            } else {
                let Some(b) = base.fields.get(name) else {
                    return targets;
                };
                if entries(field).next().is_some()
                    && ["value", "enum", "dict"]
                        .iter()
                        .any(|k| b.field.get(*k).is_some())
                {
                    return targets;
                }
            }
        }
        shared[name] = field.clone()
    }
    json!({"schema":shared})
}
fn requirements(p: &Plan) -> Value {
    let mut fields = Object::new();
    for (id, base) in &p.bases {
        for (name, b) in &base.fields {
            let required = b.common && b.field["required"] == true;
            if b.policy.is_none() && !required {
                continue;
            }
            if let Some(v) = fields.get_mut(name) {
                v["targets"]
                    .as_array_mut()
                    .expect("target ids")
                    .push(json!(id));
                continue;
            }
            let f = &b.field;
            let mut item = json!({"name":name,"type":f["type"],"targets":[id]});
            if let Some(policy) = &b.policy {
                item["policy"] = json!(policy)
            }
            if required {
                item["required"] = true.into()
            }
            if !text(&f["title"]).is_empty() {
                item["title"] = f["title"].clone()
            }
            if f["enum"].is_array() {
                item["enum"] = f["enum"].clone()
            }
            if f["dict"].is_string() {
                item["dict"] = f["dict"].clone()
            }
            fields.insert(name.clone(), item);
        }
    }
    Value::Array(fields.into_iter().map(|(_, v)| v).collect())
}
fn path(p: &Plan, names: &[String], input: &Value, problems: &mut Vec<String>) -> Option<String> {
    for name in names {
        let value = display(&input[name]);
        if value.contains(['/', '\\']) || matches!(value.as_str(), "." | "..") {
            problems.push(format!("'{name}' is part of the file path, so its value cannot contain '/' or '\\' or be '.' or '..'"));
            return None;
        }
    }
    let candidate = template::parts(p.template())
        .ok()?
        .into_iter()
        .map(|part| match part {
            Part::Literal(s) => s,
            Part::Variable(name, _) => display(&input[&name]),
        })
        .collect::<String>();
    let read = p.taxonomy.template.as_ref()?.extract(&candidate);
    for name in names {
        let written = display(&input[name]);
        let actual = read.as_ref().and_then(|v| v[name].as_str());
        if actual != Some(&written) {
            problems.push(format!("The file path '{candidate}' would be read back with {name} = '{}' instead of '{written}': template '{}' is ambiguous for these values",actual.unwrap_or("(no match)"),p.template()));
            return None;
        }
    }
    Some(candidate)
}
pub fn suggest(s: &Snapshot, input: &Value) -> Result<Value, String> {
    let p = &s.plan;
    validate::require_template(p)?;
    let names = &p
        .taxonomy
        .template
        .as_ref()
        .ok_or("Events path not configured in opentp.yaml")?
        .variables;
    let mut problems = vec![];
    let mut owners = HashMap::new();
    for (field, def) in entries(p.defs()) {
        for (name, _) in entries(&def["fragments"]) {
            owners.insert(name, field);
        }
    }
    let mut taxonomy = json!({});
    for (name, v) in entries(input) {
        if p.defs().get(name).is_some() {
            if !names.contains(name) {
                taxonomy[name] = v.clone()
            }
        } else if let Some(&field) = owners.get(name) {
            problems.push(format!(
                "'{name}' is a fragment of '{field}': set '{field}' instead (template '{}')",
                text(&p.defs()[field]["template"])
            ));
        } else {
            problems.push(format!("'{name}' is not a taxonomy field in opentp.yaml"));
        }
    }
    let empty = |name: &str| input.get(name).is_none_or(|v| display(v).trim().is_empty());
    let mut missing = names.iter().filter(|k| empty(k)).collect::<IndexSet<_>>();
    let relative = if missing.is_empty() {
        path(p, names, input, &mut problems)
    } else {
        None
    };
    for (name, v) in entries(p.defs()) {
        if v["required"] == true && empty(name) {
            missing.insert(name);
        }
    }
    let mut doc = json!({"opentp":p.config["opentp"],"event":{"key":"","taxonomy":taxonomy,"payload":payload(p)}});
    let mut key = None;
    let mut note = None;
    let mut errors = vec![];
    if let Some(name) = &relative {
        let rel = validate::relative(p, name)?;
        let d = Document {
            value: doc.clone(),
            merges: vec![],
            root: None,
        };
        match draft::load(p, &rel, d) {
            Some(Ok(mut e)) => {
                key = e.expected.clone();
                if p.taxonomy.key.is_none() {
                    note=Some("Key generation is not configured or not usable (keygen in opentp.cli.yaml): choose a key that follows spec.events.key".to_owned());
                } else if let Some(reason) = &e.key_error {
                    note = Some(format!("The key could not be generated: {reason}"));
                }
                e.key = key.as_deref().unwrap_or("TODO").to_owned();
                e.doc["event"]["key"] = json!(e.key);
                doc["event"]["key"] = json!(e.key);
                errors = validate::check(s, &e, false).errors;
            }
            Some(Err(issue)) => problems.push(issue.message),
            None => (),
        }
    }
    if doc["event"]["key"] == "" {
        doc["event"]["key"] = "TODO".into()
    }
    let file = relative.as_ref().map(|name| draft::project_file(p, name));
    let info = relative.as_ref().map(|name| validate::status(p, name));
    let mut result = json!({"file":file,"key":key});
    if let Some(note) = note {
        result["keyNote"] = note.into()
    }
    result["missingTaxonomy"] = json!(missing);
    result["problems"] = json!(problems);
    result["existingFile"] = if info.as_ref().is_some_and(|i| i.state != "not-found") {
        json!(file)
    } else {
        Value::Null
    };
    if let Some(reason) = info.and_then(|i| i.reason) {
        result["existingFileProblem"] = reason.into()
    }
    result["keyUsedBy"] = json!(
        key.as_deref()
            .and_then(|k| s.by_key(k))
            .map(|e| draft::project_file(p, &e.path))
    );
    result["requiredPayloadFields"] = requirements(p);
    result["skeleton"] = yaml::stringify(&doc).into();
    result["skeletonErrors"] = Value::Array(errors);
    result["next"]="Fill in the payload (and any missing taxonomy), write the file, then call validate_event_draft or validate_plan.".into();
    Ok(result)
}
