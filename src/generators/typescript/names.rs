use regex::Regex;
use serde_json::json;
use std::sync::LazyLock;

const RESERVED: &str = "arguments await break case catch class const continue debugger default delete do else enum eval export extends false finally for function if implements import in instanceof interface let new null package private protected public return static super switch this throw true try typeof undefined var void while with yield";

pub fn export_name(key: &str) -> Option<String> {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{L}\p{Nl}\p{Nd}\p{Mn}\p{Mc}]+").unwrap());
    static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{Nl}]").unwrap());
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Nd}").unwrap());
    let mut name = String::new();
    for word in WORD.find_iter(key) {
        let s = word.as_str();
        let mut chars = s.chars();
        let head = chars.next()?;
        if name.is_empty() {
            name.extend(head.to_lowercase())
        } else if NUMBER.is_match(s) {
            name.push('_');
            name.push(head)
        } else {
            name.extend(head.to_uppercase())
        }
        name.extend(chars);
    }
    if name.is_empty() {
        return None;
    }
    if !LETTER.is_match(&name) {
        name.insert(0, '_')
    }
    if RESERVED.split_whitespace().any(|k| k == name) {
        name.push('_')
    }
    Some(name)
}
pub fn property_key(name: &str, literal: bool) -> String {
    static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[\p{L}\p{Nl}_$][\p{L}\p{Nl}\p{Nd}\p{Mn}\p{Mc}\p{Pc}$]*$").unwrap()
    });
    if literal && name == "__proto__" {
        return r#"["__proto__"]"#.into();
    }
    if IDENTIFIER.is_match(name) {
        name.into()
    } else {
        json!(name).to_string()
    }
}
pub(super) fn method_segments(key: &str) -> Result<Vec<String>, String> {
    static PARTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{L}\p{N}\p{Mn}\p{Mc}_-]+").unwrap());
    PARTS
        .find_iter(key)
        .map(|p| {
            let part = p.as_str();
            export_name(part).ok_or_else(|| {
                format!("Event '{key}': '{part}' has no letter or digit to name a method")
            })
        })
        .collect()
}
pub(super) fn constant_key(s: &str) -> String {
    if s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    {
        format!(".{s}")
    } else {
        format!("[{}]", json!(s))
    }
}
pub(super) fn capitalize(s: &str) -> String {
    let mut it = s.chars();
    it.next()
        .map(|c| c.to_uppercase().chain(it).collect())
        .unwrap_or_default()
}
