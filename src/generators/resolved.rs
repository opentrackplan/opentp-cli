//! Current schemas for embedding. Templates continue to receive the authoring view.
use super::Context;
use crate::model::{entries, js_order};
use serde_json::{Value, json};
use std::collections::BTreeSet;

impl Context<'_> {
    /// Preflight the expanded document before allocating its event array.
    /// Count a referenced domain at each use, but measure it only once.
    pub(super) fn check_expansion(&self, full: bool) -> Result<(), String> {
        let p = self.plan;
        let mut budget = Budget::new(p);
        if full {
            for (_, d) in p.view().types() {
                budget.field(&d.field)?;
                budget.spend(size(&d.source))?;
            }
        }
        for &event in self.events {
            budget.spend(size(event.raw()) + size(&event.taxonomy))?;
            for target in p.view().event(event).targets() {
                if !full
                    && self.options["target"]
                        .as_str()
                        .is_some_and(|id| id != target.id())
                {
                    continue;
                }
                let mut check = |shape: crate::resolver::Shape<'_>| {
                    for f in shape.fields.values() {
                        budget.field(&f.field)?;
                    }
                    Ok::<_, String>(())
                };
                if full {
                    for shape in target.versions() {
                        check(shape)?
                    }
                } else {
                    check(target.current()?)?
                }
            }
        }
        Ok(())
    }

    pub(super) fn document(&self) -> Result<Value, String> {
        if self.options["full"] == true {
            return Ok(self.export());
        }
        let p = self.plan;
        let mut checks = BTreeSet::new();
        let mut events = Vec::with_capacity(self.events.len());
        for event in self.events {
            let mut item = json!({"key":event.key,"taxonomy":event.taxonomy});
            for key in ["lifecycle", "aliases"] {
                if let Some(v) = event.raw().get(key) {
                    item[key] = v.clone();
                }
            }
            let mut payload = json!({});
            for target in p.view().event(event).targets() {
                let name = target.id();
                if self.options["target"].as_str().is_some_and(|id| id != name) {
                    continue;
                }
                let shape = target.current()?;
                let mut fields = json!({});
                for (&key, f) in &shape.fields {
                    let field = shape.projected(&f.field, p);
                    collect_checks(&field, p.spec(), &mut checks)?;
                    fields[key] = field;
                }
                payload[name] = json!({"version":shape.id(),"fields":fields});
                if shape.deprecated {
                    payload[name]["deprecated"] = true.into();
                }
            }
            item["payload"] = payload;
            events.push(item);
        }
        let mut output =
            json!({"opentp":p.config["opentp"],"info":p.config["info"],"events":events});
        for id in checks {
            output["checks"][&id] = p.spec()["checks"][&id].clone();
        }
        js_order(&mut output);
        Ok(output)
    }
}
fn size(value: &Value) -> usize {
    32 + match value {
        Value::Array(values) => values.iter().map(size).sum(),
        Value::Object(obj) => obj.iter().map(|(k, v)| k.len() + 24 + size(v)).sum(),
        Value::String(s) => s.len(),
        _ => 0,
    }
}
struct Budget<'a> {
    remaining: usize,
    costs: std::collections::HashMap<&'a str, usize>,
}
impl<'a> Budget<'a> {
    fn new(p: &'a crate::config::plan::Plan) -> Self {
        Self {
            remaining: 128 * 1024 * 1024,
            costs: p
                .dicts
                .iter()
                .map(|(id, v)| (id.as_str(), v.iter().map(size).sum()))
                .collect(),
        }
    }
    fn spend(&mut self, cost: usize) -> Result<(), String> {
        self.remaining = self.remaining.checked_sub(cost).ok_or(
            "Resolved export exceeds the 128 MiB expansion budget. Select fewer events or targets.",
        )?;
        Ok(())
    }
    fn field(&mut self, v: &Value) -> Result<(), String> {
        self.spend(size(v))?;
        self.domains(v)
    }
    fn domains(&mut self, v: &Value) -> Result<(), String> {
        if let Some(cost) = v["dict"].as_str().and_then(|id| self.costs.get(id)) {
            self.spend(*cost)?;
        }
        if let Some(item) = v.get("items") {
            self.domains(item)?
        }
        for (_, child) in entries(&v["properties"]).chain(entries(&v["fragments"])) {
            self.domains(child)?
        }
        Ok(())
    }
}

fn collect_checks(field: &Value, spec: &Value, out: &mut BTreeSet<String>) -> Result<(), String> {
    if let Some(id) = field["dict"].as_str() {
        return Err(format!("Unresolved dictionary '{id}'"));
    }
    for (id, params) in entries(&field["checks"]) {
        if params != false && spec["checks"].get(id).is_some() {
            out.insert(id.clone());
        }
    }
    if let Some(child) = field.get("items") {
        collect_checks(child, spec, out)?
    }
    for (_, child) in entries(&field["properties"]).chain(entries(&field["fragments"])) {
        collect_checks(child, spec, out)?
    }
    Ok(())
}
