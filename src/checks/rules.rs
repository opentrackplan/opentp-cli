use super::pattern;
use crate::{
    model::{array, display, kind, text},
    resolver::layers::list,
    validation::document::EXCLUSIVE,
};
use serde_json::{Value, json};

pub const NAMES: [&str; 7] = [
    "max-length",
    "min-length",
    "pattern",
    "contains",
    "starts-with",
    "ends-with",
    "not-empty",
];
pub fn pass() -> Value {
    json!({"valid":true})
}
pub fn fail(code: &str, error: impl AsRef<str>) -> Value {
    json!({"valid":false,"error":error.as_ref(),"code":code})
}
pub fn builtin(name: &str, value: &Value, params: &Value) -> Value {
    if name == "not-empty" {
        return match value {
            Value::Null => fail("EMPTY_VALUE", "Value is null or undefined"),
            Value::String(s)
                if s.is_empty()
                    || (params["trim"] == true
                        && s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
                            .is_empty()) =>
            {
                fail("EMPTY_STRING", "String is empty")
            }
            Value::Array(a) if a.is_empty() => fail("EMPTY_ARRAY", "Array is empty"),
            Value::Object(o) if o.is_empty() => fail("EMPTY_OBJECT", "Object is empty"),
            _ => pass(),
        };
    }
    if name == "pattern" && !(params.is_string() || params.is_object() || params.is_array()) {
        return fail(
            "INVALID_PARAMS",
            "Invalid pattern params: expected string or { pattern, flags? }",
        );
    }
    let Some(s) = value.as_str() else {
        let ty = if value.is_array() || value.is_null() {
            "object"
        } else {
            kind(value)
        };
        return fail("TYPE_MISMATCH", format!("Expected string, got {ty}"));
    };
    let p = text(params);
    match name {
        "min-length" | "max-length" => {
            let length = s.chars().count();
            let limit = params.as_f64().unwrap_or_default();
            if name == "min-length" && (length as f64) < limit {
                return fail(
                    "MIN_LENGTH_NOT_MET",
                    format!("Length {length} is less than minimum {limit}"),
                );
            }
            if name == "max-length" && (length as f64) > limit {
                return fail(
                    "MAX_LENGTH_EXCEEDED",
                    format!("Length {length} exceeds maximum {limit}"),
                );
            }
        }
        "pattern" => {
            let pattern = params.as_str().unwrap_or_else(|| text(&params["pattern"]));
            let flags = text(&params["flags"]);
            match pattern::matches(pattern, flags, s) {
                Ok(true) => (),
                Ok(false) => {
                    return fail(
                        "PATTERN_NO_MATCH",
                        format!("Value \"{s}\" does not match pattern /{pattern}/{flags}"),
                    );
                }
                Err(e) if e == pattern::LIMIT => return fail("REGEX_TIMEOUT", e),
                Err(_) => return fail("INVALID_REGEX", format!("Invalid pattern: {pattern}")),
            }
        }
        "contains" if !s.contains(p) => {
            return fail(
                "CONTAINS_FAILED",
                format!("Value \"{s}\" does not contain \"{p}\""),
            );
        }
        "starts-with" if !s.starts_with(p) => {
            return fail(
                "STARTS_WITH_FAILED",
                format!("Value \"{s}\" does not start with \"{p}\""),
            );
        }
        "ends-with" if !s.ends_with(p) => {
            return fail(
                "ENDS_WITH_FAILED",
                format!("Value \"{s}\" does not end with \"{p}\""),
            );
        }
        _ => (),
    }
    pass()
}

/// The legacy helper checks a single declaration against the spec enumeration.
/// Full plan validation performs the richer layer checks in the resolver.
pub fn exclusivity(field: &Value, spec: &Value) -> Value {
    if [
        field["enum"].is_array(),
        field.get("dict").is_some(),
        field.get("value").is_some(),
    ]
    .into_iter()
    .filter(|b| *b)
    .count()
        > 1
    {
        return fail("EXCLUSIVE_FIELD_VIOLATION", EXCLUSIVE);
    }
    if let Some(allowed) = spec["enum"].as_array() {
        if let Some(v) = field.get("value")
            && !allowed.contains(v)
        {
            return fail(
                "VALUE_NOT_IN_ENUM",
                format!(
                    "Value \"{}\" is not in allowed enum: {}",
                    display(v),
                    list(allowed)
                ),
            );
        }
        let invalid: Vec<_> = array(&field["enum"])
            .iter()
            .filter(|v| !allowed.contains(v))
            .collect();
        if !invalid.is_empty() {
            return fail(
                "ENUM_NOT_SUBSET",
                format!(
                    "Enum values {} are not in spec enum: {}",
                    list(invalid),
                    list(allowed)
                ),
            );
        }
    }
    Value::Null
}
