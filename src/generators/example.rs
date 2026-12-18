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
    if let Some(v) = def.get("example") {
        result.push(v.clone());
    }
    if let Some(list) = values(def, &p.dicts) {
        result.extend(list.iter().take(32).cloned());
        return result;
    }
    match text(&def["type"]) {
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
                    if !items.contains(&candidate)
                        && examples(&candidate, item, &p.dicts).is_empty()
                        && passes(checks, item, &candidate)
                    {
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
        numbers::literal(v).len() <= LIMIT
            && examples(v, def, &p.dicts).is_empty()
            && passes(checks, def, v)
            && array(v).iter().all(|i| passes(checks, &def["items"], i))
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
                    numbers::literal(&value)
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
