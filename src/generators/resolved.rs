//! Current schemas for embedding. Templates continue to receive the authoring view.
use super::Context;
use crate::{
    model::{entries, js_order},
    resolver::Shape,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

impl Context<'_> {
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
            let resolved = event.resolved(&p.config, &p.dicts);
            for name in p.bases.keys() {
                if self.options["target"].as_str().is_some_and(|id| id != name) {
                    continue;
                }
                let Some(t) = resolved.targets.get(name) else {
                    continue;
                };
                let current = t.versions.get(&t.current).ok_or_else(|| {
                    format!("Unresolved current version for {} on {name}", event.key)
                })?;
                let shape = Shape::new(p, t, current);
                let mut fields = json!({});
                for (&key, f) in &shape.fields {
                    let field = shape.projected(&f.field, p);
                    for part in [&field, &field["items"]] {
                        if let Some(id) = part["dict"].as_str() {
                            return Err(format!(
                                "Unresolved dictionary '{id}' for {} on {name}",
                                event.key
                            ));
                        }
                        for (id, params) in entries(&part["checks"]) {
                            if params != false && p.spec()["checks"].get(id).is_some() {
                                checks.insert(id.clone());
                            }
                        }
                    }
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
