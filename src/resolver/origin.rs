//! Resolve declarations using literal path segments. Dots in a version or a
//! field name do not introduce additional levels in a source document.
use super::{Shape, Target, Version};
use crate::{
    config::{files, plan::Plan},
    model::Event,
};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Source {
    pub file: String,
    pub segments: Vec<String>,
}
impl Source {
    pub fn new(file: String, segments: &[&str]) -> Self {
        Self {
            file,
            segments: segments.iter().map(|s| s.to_string()).collect(),
        }
    }
    pub fn root(p: &Plan, segments: &[&str]) -> Self {
        Self::new(
            if p.root.join("opentp.yml").is_file() {
                "opentp.yml"
            } else {
                "opentp.yaml"
            }
            .into(),
            segments,
        )
    }
    pub fn settings(p: &Plan, segments: &[&str]) -> Self {
        let file = p
            .settings_path
            .as_deref()
            .and_then(|path| path.strip_prefix(&p.root).ok())
            .map(files::slash)
            .unwrap_or_else(|| "opentp.cli.yaml".into());
        Self::new(file, segments)
    }
    pub fn event(p: &Plan, e: &Event, segments: &[&str]) -> Self {
        let path = e
            .file
            .strip_prefix(&p.root)
            .map(files::slash)
            .unwrap_or_else(|_| e.path.clone());
        Self::new(path, segments)
    }
    pub fn dictionary(p: &Plan, id: &str) -> Self {
        let dir = p.dictionaries_dir().unwrap_or_default();
        let file = if dir.join(format!("{id}.yml")).is_file() {
            format!("{id}.yml")
        } else {
            format!("{id}.yaml")
        };
        let path = dir.join(file);
        Self::new(
            files::slash(path.strip_prefix(&p.root).unwrap_or(&path)),
            &["dict", "values"],
        )
    }
    pub fn append(mut self, parts: &[&str]) -> Self {
        self.segments.extend(parts.iter().map(|s| s.to_string()));
        self
    }
}
pub fn version(p: &Plan, e: &Event, target: &Target, v: &Version) -> Source {
    let mut at = Source::event(p, e, &["event", "payload"]);
    if let Some(selector) = &v.selector {
        at.segments.push(selector.clone());
    }
    if target.versioned {
        at.segments.push(v.key.clone());
    }
    at
}

fn keyword<'a>(field: &Value, key: &'a str) -> Option<&'a str> {
    if key == "required" {
        if field["required"] == true {
            return Some(key);
        }
        if field.get("value").is_some() {
            return Some("value");
        }
        if matches!(field["policy"].as_str(), Some("restricted" | "fixed")) {
            return Some("policy");
        }
    }
    (key.is_empty() || field.get(key).is_some()).then_some(key)
}

/// Follow the actual reference chain determined by the resolver. A field
/// may acquire its presence and its value from different declarations.
pub fn field(p: &Plan, e: &Event, shape: &Shape<'_>, name: &str, key: &str) -> Source {
    field_at(p, e, shape.target, shape.version, name, key)
}

pub(crate) fn field_at(
    p: &Plan,
    e: &Event,
    target: &Target,
    payload: &Version,
    name: &str,
    key: &str,
) -> Source {
    let (mut t, mut v) = (target, payload);
    let mut seen = std::collections::HashSet::new();
    while seen.insert((v.selector.as_deref(), v.key.as_str())) {
        if let Some(def) = v.own_schema.get(name)
            && let Some(k) = keyword(def, key)
        {
            let at = version(p, e, t, v).append(&["schema", name]);
            return if k.is_empty() { at } else { at.append(&[k]) };
        }
        let Some((selector, parent)) = &v.parent else {
            break;
        };
        let Some(target) = e
            .resolved(&p.config, &p.dicts)
            .targets
            .values()
            .find(|other| {
                other
                    .versions
                    .get(parent)
                    .is_some_and(|x| x.selector.as_deref().unwrap_or("all") == selector)
            })
        else {
            break;
        };
        t = target;
        v = &t.versions[parent];
    }
    for path in [
        ["spec", "targets", &target.target, "schema"],
        ["spec", "targets", "all", "schema"],
        ["spec", "events", "payload", "schema"],
    ] {
        let fields = path.iter().fold(&p.config, |val, k| &val[*k]);
        if let Some(def) = fields.get(name)
            && let Some(k) = keyword(def, key)
        {
            let at = Source::root(p, &path).append(&[name]);
            return if k.is_empty() { at } else { at.append(&[k]) };
        }
    }
    if key.is_empty() {
        version(p, e, target, payload)
    } else {
        field_at(p, e, target, payload, name, "")
    }
}
