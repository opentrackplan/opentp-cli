//! Language-independent identifier stems. Renderers escape their own keywords.
use regex::Regex;
use std::sync::LazyLock;
pub(super) fn stem(key: &str) -> Option<String> {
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
    Some(name)
}
pub(super) fn parts(key: &str) -> impl Iterator<Item = &str> {
    static PARTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{L}\p{N}\p{Mn}\p{Mc}_-]+").unwrap());
    PARTS.find_iter(key).map(|p| p.as_str())
}
pub(crate) fn capitalize(s: &str) -> String {
    let mut it = s.chars();
    it.next()
        .map(|c| c.to_uppercase().chain(it).collect())
        .unwrap_or_default()
}
