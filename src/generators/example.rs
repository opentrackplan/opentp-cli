//! Offline call examples. No generated module or binding crosses the HTTP boundary.
use super::{
    Context,
    calls::{CallPlan, Destination, Placement, Source, values},
    native, typescript,
};
use crate::{
    checks::{Checks, Kind},
    config::plan::Plan,
    inspection::protected,
    model::{array, entries, numbers, text},
    validation::fields::examples,
};
use indexmap::IndexMap;
use serde_json::{Value, json};

const LIMIT: usize = 16 * 1024;

fn passes(checks: &Checks, def: &Value, value: &Value) -> bool {
    entries(&def["checks"]).all(|(id, params)| {
        params == false
            || (!checks.is_webhook(id)
                && !matches!(checks.kind(id), Kind::Reserved | Kind::Unknown))
    }) && checks.run(value, &def["checks"], &Value::Null).is_empty()
}

fn candidates(def: &Value, p: &Plan, checks: &Checks) -> Vec<Value> {
    let mut result = Vec::new();
    if let Some(v) = def.get("value") {
        return vec![v.clone()];
    }
    if let Some(v) = def.get("example") {
        result.push(v.clone());
    }
    if let Some(list) = values(def, &p.dicts) {
        result.extend(list.iter().take(32).cloned());
        return result;
    }
    match text(&def["type"]) {
        "object" => {
            let mut item = json!({});
            for (name, child) in entries(&def["properties"]) {
                if child["required"] != true && child.get("value").is_none() {
                    continue;
                }
                let Some(v) = candidate(child, p, checks) else {
                    return result;
                };
                item[name] = v;
            }
            result.push(item);
        }
        "string" if def["template"].is_string() => {
            use crate::transforms::template::{Part, parts};
            let Ok(parts) = parts(text(&def["template"])) else {
                return result;
            };
            let mut s = String::new();
            for part in parts {
                match part {
                    Part::Literal(l) => s.push_str(&l),
                    Part::Variable(key, _) => {
                        let Some(value) = candidate(&def["fragments"][key], p, checks) else {
                            return result;
                        };
                        s.push_str(&crate::model::display(&value));
                    }
                }
            }
            result.push(json!(s));
        }
        "number" | "integer" => {
            result.extend([json!(1), json!(0)]);
            for key in ["minimum", "maximum"] {
                if let Some(n) = def.get(key) {
                    result.push(n.clone());
                }
            }
        }
        "boolean" => result.extend([json!(true), json!(false)]),
        "array" => {
            let count = numbers::count(&def["minItems"]).unwrap_or(0);
            if count == 0 {
                result.push(json!([]));
            } else if count <= 8 && def["items"]["type"] != "array" {
                let item = &def["items"];
                let mut items = Vec::new();
                for candidate in candidates(item, p, checks) {
                    if !items.contains(&candidate) && acceptable(&candidate, item, p, checks) {
                        items.push(candidate);
                        if items.len() == count as usize || def["uniqueItems"] != true {
                            break;
                        }
                    }
                }
                if let Some(first) = items.first() {
                    let items = if def["uniqueItems"] == true {
                        items.into_iter().take(count as usize).collect()
                    } else {
                        vec![first.clone(); count as usize]
                    };
                    result.push(Value::Array(items))
                }
            }
        }
        _ => {
            result.extend([json!("example"), json!("a")]);
            let n = numbers::count(&def["minLength"]).unwrap_or(1);
            if n <= 128 {
                result.push(json!("x".repeat(n as usize)))
            }
        }
    }
    result
}

pub(crate) fn candidate(def: &Value, p: &Plan, checks: &Checks) -> Option<Value> {
    candidates(def, p, checks)
        .into_iter()
        .find(|v| acceptable(v, def, p, checks))
}

fn acceptable(v: &Value, def: &Value, p: &Plan, checks: &Checks) -> bool {
    if numbers::literal(v).len() > LIMIT {
        return false;
    }
    if p.profile() == crate::Spec::December {
        return crate::validation::structured::safe_example(
            v,
            def,
            &p.dicts,
            &p.spec()["checks"],
            checks,
        );
    }
    examples(v, def, &p.dicts).is_empty()
        && passes(checks, def, v)
        && array(v).iter().all(|i| passes(checks, &def["items"], i))
}

fn ts_literal(value: &Value, def: &Value) -> String {
    if let Some(items) = value.as_array() {
        return format!(
            "[{}]",
            items
                .iter()
                .map(|v| ts_literal(v, &def["items"]))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if value.is_object() {
        let members = entries(&def["properties"])
            .filter_map(|(key, f)| {
                let v = value
                    .get(key)
                    .filter(|v| !v.is_null() && f.get("value").is_none())?;
                let name = typescript::param_name(key, f);
                Some(format!(
                    "{}: {}",
                    typescript::property_key(&name, true),
                    ts_literal(v, f)
                ))
            })
            .collect::<Vec<_>>();
        return format!("{{ {} }}", members.join(", "));
    }
    numbers::literal(value)
}

fn example(p: &Plan, checks: &Checks, f: &Placement) -> Option<Value> {
    let def = &f.def;
    let options = if f.required {
        candidates(def, p, checks)
    } else {
        def.get("example").cloned().into_iter().collect()
    };
    options.into_iter().find(|v| {
        if matches!(f.dest, Destination::Column("category" | "action"))
            && crate::model::display(v).is_empty()
        {
            return false;
        }
        if matches!(f.dest, Destination::Column("value"))
            && !v.is_boolean()
            && numbers::parse(&crate::model::display(v)).is_none()
        {
            return false;
        }
        acceptable(v, def, p, checks)
    })
}

pub(crate) fn render(ctx: &Context, key: &str, language: &str) -> Result<Value, &'static str> {
    let p = ctx.plan;
    let calls = CallPlan::new(ctx, language).map_err(|_| "unsupportedBinding")?;
    let index = calls
        .methods
        .iter()
        .position(|m| m.event.key == key)
        .ok_or("invalidSymbols")?;
    let method = &calls.methods[index];
    let checks = Checks::new(
        &p.spec()["checks"],
        &p.settings["checks"]["bindings"],
        false,
    );
    let mut args = IndexMap::new();
    let mut missing = Vec::new();
    for field in &method.fields {
        if !matches!(field.source, Source::Param) {
            continue;
        }
        if protected(&field.def) {
            if field.required {
                return Err("protectedInput");
            }
            continue;
        }
        if let Some(sample) = example(p, &checks, field) {
            args.insert(field.key, sample);
        } else if field.required && missing.len() < 8 {
            if field.key.len() > 256 {
                return Err("tooLarge");
            }
            missing.push(field.key);
        }
    }
    if !missing.is_empty() {
        return Ok(json!({"status":"noSafeExample", "fields":missing}));
    }
    let (imports, code) = if language == "ts" {
        let api = typescript::symbols(&calls).map_err(|_| "invalidSymbols")?;
        let labels = &api.methods[index];
        let members = args
            .into_iter()
            .map(|(key, value)| {
                format!(
                    "{}: {}",
                    typescript::property_key(&labels.params[key], true),
                    ts_literal(
                        &value,
                        &method
                            .fields
                            .iter()
                            .find(|f| f.key == key)
                            .expect("planned parameter")
                            .def
                    )
                )
            })
            .collect::<Vec<_>>();
        let params = if members.is_empty() {
            String::new()
        } else {
            format!("{{ {} }}", members.join(", "))
        };
        (
            vec![],
            format!("analytics.{}({params})", labels.path.join(".")),
        )
    } else {
        native::example(ctx, &calls, index, language, &args).map_err(|_| "invalidSymbols")?
    };
    if code.len() + imports.iter().map(String::len).sum::<usize>() > LIMIT {
        return Err("tooLarge");
    }
    Ok(json!({"status":"ready","code":code,"imports":imports}))
}
