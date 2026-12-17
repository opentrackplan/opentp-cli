use crate::checks::pattern;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub const PORTABLE: &[&str] = &[
    "minLength",
    "maxLength",
    "pattern",
    "format",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
];
pub const FORMATS: &[&str] = &["date", "date-time", "email", "uuid", "uri", "ipv4", "ipv6"];

fn date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || b.iter()
            .enumerate()
            .any(|(i, x)| i != 4 && i != 7 && !x.is_ascii_digit())
    {
        return false;
    }
    let year = s[..4].parse::<u32>().unwrap_or_default();
    let month = s[5..7].parse::<u32>().unwrap_or_default();
    let day = s[8..].parse::<u32>().unwrap_or_default();
    let end = match month {
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    (1..=end).contains(&day)
}

pub fn matches_format(format: &str, s: &str) -> bool {
    static TIME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([0-9]{4}-[0-9]{2}-[0-9]{2})[Tt]([01][0-9]|2[0-3]):[0-5][0-9]:([0-5][0-9]|60)(?:\.[0-9]+)?(?:[Zz]|[+-]([01][0-9]|2[0-3]):[0-5][0-9])$").unwrap()
    });
    static UUID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$").unwrap());
    static URI: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*:[^\s\p{Cc}]*$").unwrap());
    match format {
        "date" => date(s),
        "date-time" => TIME.captures(s).is_some_and(|m| date(&m[1])),
        "email" => s.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        }),
        "uuid" => UUID.is_match(s),
        "uri" => URI.is_match(s),
        "ipv4" => s.parse::<std::net::Ipv4Addr>().is_ok(),
        "ipv6" => s.parse::<std::net::Ipv6Addr>().is_ok(),
        _ => true,
    }
}
type Failure = (&'static str, String);
fn string_failures(s: &str, c: &Value, report_invalid: bool) -> Vec<Failure> {
    let mut out = Vec::new();
    if c.get("minLength").is_some() || c.get("maxLength").is_some() {
        let n = s.chars().count() as f64;
        if let Some(min) = c["minLength"].as_f64()
            && n < min
        {
            out.push(("minLength", format!("Expected length >= {min}")))
        }
        if let Some(max) = c["maxLength"].as_f64()
            && n > max
        {
            out.push(("maxLength", format!("Expected length <= {max}")))
        }
    }
    if let Some(p) = c["pattern"].as_str() {
        match pattern::matches(p, "u", s) {
            Ok(false) => out.push((
                "pattern",
                format!("Value does not match pattern {}", c["pattern"]),
            )),
            Err(e) if e == pattern::LIMIT => out.push(("pattern", e)),
            Err(e) if report_invalid => out.push((
                "pattern",
                format!("Invalid regex pattern {}: SyntaxError: {e}", c["pattern"]),
            )),
            _ => (),
        }
    }
    if let Some(fmt) = c["format"].as_str()
        && !matches_format(fmt, s)
    {
        out.push(("format", format!("Value is not a valid {fmt}")))
    }
    out
}
fn number_failures(v: f64, c: &Value) -> Vec<Failure> {
    let mut out = Vec::new();
    for (name, op) in [
        ("minimum", ">="),
        ("maximum", "<="),
        ("exclusiveMinimum", ">"),
        ("exclusiveMaximum", "<"),
        ("multipleOf", "multipleOf"),
    ] {
        if let Some(bound) = c[name].as_f64() {
            let fails = match name {
                "minimum" => v < bound,
                "maximum" => v > bound,
                "exclusiveMinimum" => v <= bound,
                "exclusiveMaximum" => v >= bound,
                _ => {
                    let q = v / bound;
                    bound > 0.0 && (!q.is_finite() || (q - q.round()).abs() > 1e-12)
                }
            };
            if fails {
                out.push((
                    name,
                    format!("Expected {op} {}", crate::model::numbers::decimal(bound)),
                ))
            }
        }
    }
    out
}
pub fn string_problems(s: &str, c: &Value, report_invalid: bool) -> Vec<String> {
    string_failures(s, c, report_invalid)
        .into_iter()
        .map(|(_, msg)| msg)
        .collect()
}
pub fn number_problems(v: f64, c: &Value) -> Vec<String> {
    number_failures(v, c)
        .into_iter()
        .map(|(_, msg)| msg)
        .collect()
}
pub fn portable(value: &Value, definition: &Value) -> Vec<String> {
    failures(value, definition)
        .into_iter()
        .map(|(_, msg)| msg)
        .collect()
}
pub(super) fn failures(value: &Value, definition: &Value) -> Vec<Failure> {
    if let Some(s) = value.as_str() {
        string_failures(s, definition, false)
    } else if let Some(n) = value.as_f64() {
        number_failures(n, definition)
    } else {
        Vec::new()
    }
}
