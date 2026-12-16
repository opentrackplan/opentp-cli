use crate::{diagnostics::Issue, model::Event};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

pub fn payload_field(s: &str) -> Option<&str> {
    let field = if let Some(field) = s.strip_prefix("payload::") {
        field
    } else {
        let path = s.strip_prefix("payload.")?;
        s.split_once(".schema.")
            .map_or(path, |(_, k)| k)
            .split('.')
            .next()?
    };
    (!field.is_empty()).then_some(field)
}

pub struct Ignores<'a> {
    pub paths: HashSet<&'a str>,
    pub fields: HashSet<&'a str>,
}
impl<'a> Ignores<'a> {
    pub fn new(event: &'a Event) -> Self {
        let mut paths = HashSet::new();
        let mut fields = HashSet::new();
        for path in event.ignore().iter().filter_map(|v| v["path"].as_str()) {
            paths.insert(path);
            if matches!(path, "key" | "event.key") {
                paths.extend(["key", "event.key"])
            }
            if let Some(name) = payload_field(path) {
                fields.insert(name);
            }
        }
        Self { paths, fields }
    }
    pub fn ignored(&self, path: &str, field: Option<&str>) -> bool {
        field
            .or_else(|| payload_field(path))
            .is_some_and(|s| self.fields.contains(s))
    }
    pub fn show_structure(&self, p: &str) -> bool {
        static SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\.(?:(?:value|example)(?:\[\d+\])?|(?:items\.)?enum\[\d+\])$").unwrap()
        });
        if matches!(p, "opentp" | "event.key") {
            return !self.paths.contains(p);
        }
        if self.fields.is_empty() || !p.starts_with("payload.") {
            return true;
        }
        let Some(m) = SUFFIX.find(p) else { return true };
        !self.fields.iter().any(|name| {
            p[..m.start()]
                .strip_suffix(name)
                .is_some_and(|s| s.ends_with(".schema."))
        })
    }
}
pub fn schema_errors(events: &[Event], keys: bool) -> Vec<Issue> {
    let mut errors = vec![];
    for e in events.iter().filter(|e| !e.structure.is_empty()) {
        let ig = Ignores::new(e);
        errors.extend(
            e.structure
                .iter()
                .filter(|i| ig.show_structure(&i.path) && (keys || i.path != "event.key"))
                .map(|i| i.clone().at(&e.path)),
        )
    }
    errors
}
