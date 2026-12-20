//! Validate the destination after selecting the current call. A capability
//! failure must leave every output file untouched. Value-dependent limits
//! are checked again by the emitted adapter at the application boundary.
use super::calls::{Destination, Placement, Source};
use crate::{
    Spec,
    config::tracker::members::unsafe_key,
    model::{entries, text},
};
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) fn select<'a>(
    binding: &'a Value,
    profile: Spec,
    language: &str,
    target: &str,
) -> Result<&'a str, String> {
    let id = text(&binding["type"]);
    match id {
        "" | "generic" | "snowplow" => Ok(""),
        _ if profile != Spec::December => Err(format!(
            "Tracker type {id} is not supported by the {language} generator for this specification. Use 2026-12 for {target}"
        )),
        "firebase" if matches!(language, "kotlin" | "swift") => Ok(id),
        "ga4" | "gtm" | "posthog" | "amplitude" | "mixpanel" | "segment" if language == "ts" => {
            Ok(id)
        }
        _ => Err(format!(
            "Tracker type {id} is not supported by the {language} generator on target {target}"
        )),
    }
}
fn valid_google(s: &str) -> bool {
    s.len() <= 40
        && s.starts_with(|c: char| c.is_ascii_alphabetic())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !["firebase_", "google_", "ga_"]
            .iter()
            .any(|prefix| s.to_ascii_lowercase().starts_with(prefix))
}

fn valid_name(provider: &str, s: &str) -> bool {
    if s.trim().is_empty() || s.chars().any(char::is_control) {
        return false;
    }
    match provider {
        "firebase" | "ga4" => {
            valid_google(s)
                && !matches!(
                    s,
                    "ad_activeview"
                        | "ad_click"
                        | "ad_exposure"
                        | "ad_impression"
                        | "ad_query"
                        | "ad_reward"
                        | "adunit_exposure"
                        | "app_clear_data"
                        | "app_exception"
                        | "app_install"
                        | "app_remove"
                        | "app_update"
                        | "app_upgrade"
                        | "error"
                        | "first_open"
                        | "first_visit"
                        | "in_app_purchase"
                        | "notification_dismiss"
                        | "notification_foreground"
                        | "notification_open"
                        | "notification_receive"
                        | "os_update"
                        | "session_start"
                        | "session_start_with_rollout"
                        | "user_engagement"
                )
        }
        "posthog" | "mixpanel" => !s.starts_with('$'),
        "amplitude" => !matches!(s, "$identify" | "$groupidentify" | "$revenue"),
        _ => true,
    }
}

fn names_safe(f: &Value, tree: &Value) -> Result<(), String> {
    if let Some(item) = f.get("items") {
        names_safe(item, &tree["each"])?
    }
    for (name, child) in entries(&f["properties"]) {
        let t = &tree["children"][name];
        let key = t["to"].as_str().unwrap_or(name);
        if unsafe_key(key) {
            return Err(format!("unsafe member '{key}'"));
        }
        names_safe(child, t)?;
    }
    Ok(())
}

fn google_field(name: &str, f: &Value) -> Result<(), String> {
    if !valid_google(name)
        || matches!(
            name,
            "user_id"
                | "client_id"
                | "user_properties"
                | "session_id"
                | "session_number"
                | "firebase_conversion"
        )
    {
        return Err(format!("invalid or reserved parameter '{name}'"));
    }
    if !matches!(text(&f["type"]), "string" | "number" | "integer") {
        return Err(format!(
            "'{name}' must be a scalar string or number. Only items accepts an array of records"
        ));
    }
    if let Some(value) = f["value"].as_str()
        && value.chars().count() > 100
    {
        return Err(format!("fixed '{name}' exceeds 100 characters"));
    }
    Ok(())
}
const PRODUCT: &str = "affiliation coupon creative_name creative_slot discount index item_brand item_category item_category2 item_category3 item_category4 item_category5 item_id item_list_id item_list_name item_name item_variant location_id price promotion_id promotion_name quantity";

fn google_items(f: &Value, tree: &Value) -> Result<(), String> {
    if f["type"] != "array" || f["items"]["type"] != "object" {
        return Err("items must be an array of records".into());
    }
    if f["minItems"].as_u64().is_some_and(|n| n > 200) {
        return Err("items cannot exceed 200 elements".into());
    }
    let mut custom = 0;
    let mut identifier = false;
    for (name, child) in entries(&f["items"]["properties"]) {
        let key = tree["each"]["children"][name]["to"]
            .as_str()
            .unwrap_or(name);
        google_field(key, child)?;
        match key {
            "item_name" | "item_id" => {
                if child["type"] != "string" {
                    return Err(format!("items.{key} must be a string"));
                }
                identifier = true;
            }
            "price" | "quantity" | "discount" | "index" if child["type"] == "string" => {
                return Err(format!("items.{key} must be numeric"));
            }
            _ => {}
        }
        if !PRODUCT.split_ascii_whitespace().any(|s| s == key) {
            custom += 1
        }
    }
    if !identifier {
        return Err("items need item_id or item_name".into());
    }
    if custom > 27 {
        return Err("items cannot declare more than 27 custom parameters".into());
    }
    Ok(())
}

fn check_path(provider: &str, path: &[&str], f: &Value, tree: &Value) -> Result<(), String> {
    let invalid = || format!("unsupported event placement '{}'", path.join("."));
    if path.iter().any(|s| unsafe_key(s)) {
        return Err(invalid());
    }
    names_safe(f, tree)?;
    match (provider, path) {
        ("gtm", [_] | ["ecommerce", _]) => Ok(()),
        ("ga4" | "firebase", ["params", "items"]) => google_items(f, tree),
        ("ga4" | "firebase", ["params", key]) => {
            google_field(key, f)?;
            match *key {
                "value" if f["type"] == "string" => Err("value must be numeric".into()),
                "currency" | "transaction_id" if f["type"] != "string" => {
                    Err(format!("{key} must be a string"))
                }
                _ => Ok(()),
            }
        }
        ("segment", ["context", key, ..])
            if !matches!(*key, "traits" | "userId" | "anonymousId" | "integrations") =>
        {
            Ok(())
        }
        ("amplitude", ["event_properties", key])
            if !matches!(
                *key,
                "user_id"
                    | "device_id"
                    | "event_type"
                    | "user_properties"
                    | "groups"
                    | "group_properties"
            ) =>
        {
            Ok(())
        }
        ("posthog" | "mixpanel" | "segment", ["properties", key]) => {
            if matches!(
                *key,
                "distinct_id"
                    | "userId"
                    | "anonymousId"
                    | "traits"
                    | "event"
                    | "token"
                    | "__proto__"
            ) || key.starts_with('$')
            {
                return Err(format!("reserved property '{key}'"));
            }
            if provider == "mixpanel" {
                let base = if f["type"] == "array" { &f["items"] } else { f };
                if entries(&base["properties"])
                    .any(|(_, p)| matches!(text(&p["type"]), "object" | "array"))
                {
                    return Err("only flat objects and lists of flat objects are supported".into());
                }
            }
            Ok(())
        }
        _ => Err(invalid()),
    }
}

pub(super) fn prepare(
    provider: &str,
    fields: &mut Vec<Placement<'_>>,
    route: &Value,
    members: &Value,
) -> Result<String, String> {
    let slot = match provider {
        "ga4" | "firebase" => "name",
        "amplitude" => "event_type",
        _ => "event",
    };
    let mut names = vec![];
    let mut params = BTreeSet::new();
    for (i, p) in fields.iter().enumerate() {
        let Destination::Data(path) = &p.dest else {
            unreachable!()
        };
        if path.as_slice() == [slot] {
            let Source::Fixed(Value::String(value)) = &p.source else {
                return Err(format!(
                    "field '{}' must supply a fixed string for {slot}",
                    p.key
                ));
            };
            if value.trim().is_empty() {
                return Err(format!("field '{}' cannot supply a blank {slot}", p.key));
            }
            names.push((i, value.clone()));
        } else {
            check_path(provider, path, &p.def, &members[p.key])
                .map_err(|why| format!("field '{}': {why}", p.key))?;
            if let ["params", key] = path.as_slice() {
                params.insert(*key);
            }
        }
    }
    let [(index, name)] = names.as_slice() else {
        return Err(format!("map exactly one fixed string field to {slot}"));
    };
    let wire = route["wireName"].as_str().unwrap_or(name);
    if !valid_name(provider, wire) {
        return Err(format!("invalid or reserved {slot} '{wire}'"));
    }
    if matches!(provider, "ga4" | "firebase") {
        if params.len() > 25 {
            return Err("at most 25 parameters are supported".into());
        }
        if params.contains("value") && !params.contains("currency") {
            return Err("value needs currency".into());
        }
        if wire == "purchase" && (!params.contains("transaction_id") || !params.contains("items")) {
            return Err("purchase requires transaction_id and items".into());
        }
    }
    fields.remove(*index);
    if provider == "firebase" {
        for field in fields {
            if let Destination::Data(path) = &mut field.dest {
                path.remove(0);
            }
        }
    }
    Ok(wire.into())
}
