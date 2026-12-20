use super::pipeline;
use crate::model::{Object, display, entries, text};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Clone, Debug)]
pub enum Part {
    Literal(String),
    Variable(String, Vec<String>),
}

pub fn parts(pattern: &str) -> Result<Vec<Part>, String> {
    let mut list = Vec::new();
    let mut rest = pattern;
    while let Some((literal, after)) = rest.split_once('{') {
        if !literal.is_empty() {
            list.push(Part::Literal(literal.into()))
        }
        let (var, next) = after
            .split_once('}')
            .ok_or_else(|| format!("Unclosed bracket in pattern: {pattern}"))?;
        let mut items = var.split('|').map(str::trim);
        let name = items
            .next()
            .filter(|k| !k.is_empty())
            .ok_or_else(|| format!("Empty variable in pattern: {pattern}"))?;
        list.push(Part::Variable(
            name.into(),
            items.filter(|p| !p.is_empty()).map(str::to_owned).collect(),
        ));
        rest = next;
    }
    if !rest.is_empty() {
        list.push(Part::Literal(rest.into()))
    }
    Ok(list)
}

pub fn problems(value: &Value) -> Vec<String> {
    static ID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[\p{ID_Start}$_][\p{ID_Continue}$\u{200c}\u{200d}]*$").unwrap()
    });
    let Some(s) = value.as_str().filter(|s| !s.is_empty()) else {
        return vec!["Template must be a non-empty string".into()];
    };
    let pieces = match parts(s) {
        Ok(p) => p,
        Err(e) => return vec![e],
    };
    let mut seen = HashSet::new();
    let mut out = vec![];
    for part in pieces {
        if let Part::Variable(name, steps) = part {
            if !steps.is_empty() {
                out.push(format!(
                    "Transforms are not allowed in this template: '{{{name} | {}}}'",
                    steps.join(" | ")
                ))
            }
            if !ID.is_match(&name) {
                out.push(format!("Invalid placeholder '{{{name}}}': names must start with a letter, '_' or '$' and contain only letters, digits, '_' or '$'"))
            } else if seen.contains(&name) {
                out.push(format!("Duplicate placeholder '{{{name}}}'"))
            }
            seen.insert(name);
        }
    }
    out
}
pub fn render(parts: &[Part], vars: &Value, pipelines: &Value) -> Result<String, String> {
    let mut out = String::new();
    for piece in parts {
        match piece {
            Part::Literal(s) => out.push_str(s),
            Part::Variable(name, steps) => {
                let mut value = display(
                    vars.get(name)
                        .filter(|v| !v.is_null())
                        .ok_or_else(|| format!("Variable '{name}' not found in variables"))?,
                );
                for step in steps {
                    let pipeline_steps = pipelines
                        .get(step)
                        .ok_or_else(|| format!("Unknown transform '{step}' in pattern"))?;
                    value = pipeline(pipeline_steps, value)?;
                }
                out.push_str(&value)
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct Matcher {
    re: Regex,
    pub variables: Vec<String>,
}
impl Matcher {
    pub fn new(pattern: &str, filename: bool) -> Result<Self, String> {
        Self::compile(pattern, filename, crate::Spec::September)
    }
    pub(crate) fn compile(
        pattern: &str,
        filename: bool,
        profile: crate::Spec,
    ) -> Result<Self, String> {
        let parts = parts(pattern)?;
        let mut re = String::from("^");
        let mut variables = vec![];
        for (i, p) in parts.iter().enumerate() {
            match p {
                Part::Literal(lit) => {
                    if filename
                        && i + 1 == parts.len()
                        && let Some(base) = lit
                            .strip_suffix(".yaml")
                            .or_else(|| lit.strip_suffix(".yml"))
                    {
                        re.push_str(&regex::escape(base));
                        re.push_str(r"\.ya?ml")
                    } else {
                        re.push_str(&regex::escape(lit))
                    }
                }
                Part::Variable(name, _) => {
                    variables.push(name.clone());
                    re.push_str(if filename {
                        "([^/]+?)"
                    } else if profile != crate::Spec::September {
                        "((?s:.+?))"
                    } else {
                        "(.+?)"
                    });
                }
            }
        }
        re.push('$');
        Ok(Self {
            re: Regex::new(&re).map_err(|e| e.to_string())?,
            variables,
        })
    }
    pub fn extract(&self, s: &str) -> Option<Value> {
        if self.variables.is_empty() {
            return None;
        }
        let matches = self.re.captures(s)?;
        Some(Value::Object(
            self.variables
                .iter()
                .enumerate()
                .map(|(i, k)| (k.clone(), Value::from(&matches[i + 1])))
                .collect(),
        ))
    }
}

pub fn typed(raw: &str, ty: &str) -> Value {
    capture(raw, ty, crate::Spec::September)
}

pub(crate) fn capture(raw: &str, ty: &str, profile: crate::Spec) -> Value {
    let s = raw.trim();
    if profile != crate::Spec::September && matches!(ty, "integer" | "number") {
        // Decimal syntax only. A failed conversion remains a string so that
        // validation can report the actual capture and its declared type.
        return s
            .parse::<f64>()
            .ok()
            .filter(|n| {
                n.is_finite()
                    && crate::model::numbers::round_trips(s, *n)
                    && (ty == "number" || n.fract() == 0.)
            })
            .map(crate::model::numbers::number)
            .unwrap_or_else(|| Value::from(raw));
    }
    match ty {
        "string" => (),
        "integer" | "number" => {
            if let Some(n) = crate::model::numbers::parse(s)
                && (ty == "number" || n.fract() == 0.)
            {
                return crate::model::numbers::number(n);
            }
        }
        _ if s.eq_ignore_ascii_case("true") => return true.into(),
        _ if s.eq_ignore_ascii_case("false") => return false.into(),
        _ => (),
    }
    Value::from(raw)
}

#[derive(Default, Clone, Debug)]
pub struct Taxonomy {
    profile: crate::Spec,
    pub template: Option<Matcher>,
    pub(crate) fragments: Vec<(String, Matcher)>,
    pub key: Option<Vec<Part>>,
}
impl Taxonomy {
    pub fn new(config: &Value, keygen: &Value) -> Self {
        let profile = crate::Spec::of(config);
        let spec = &config["spec"];
        let pattern = &spec["paths"]["events"]["template"];
        let compile = |p: &Value, file| {
            if problems(p).is_empty() {
                Matcher::compile(text(p), file, profile).ok()
            } else {
                None
            }
        };
        let fragments = entries(&spec["events"]["taxonomy"])
            .filter_map(|(name, def)| {
                def["fragments"]
                    .is_object()
                    .then(|| compile(&def["template"], false).map(|p| (name.clone(), p)))
                    .flatten()
            })
            .collect();
        Self {
            profile,
            template: compile(pattern, true),
            fragments,
            key: keygen["template"].as_str().and_then(|s| parts(s).ok()),
        }
    }
    pub fn extract(&self, defs: &Value, vars: &Value, input: &Value) -> Value {
        let mut values = Object::new();
        for (name, def) in entries(defs).filter(|(_, v)| v.is_object()) {
            let Some(v) = vars[name]
                .as_str()
                .map(|s| capture(s, text(&def["type"]), self.profile))
                .or_else(|| input.get(name).cloned())
            else {
                continue;
            };
            values.insert(name.clone(), v);
            if let Some(s) = values[name].as_str()
                && let Some((_, pattern)) = self.fragments.iter().find(|(k, _)| k == name)
                && let Some(fields) = pattern.extract(s)
            {
                for (k, raw) in entries(&fields) {
                    let fragment = &def["fragments"][k];
                    if fragment.is_object() {
                        values.insert(
                            k.clone(),
                            capture(text(raw), text(&fragment["type"]), self.profile),
                        );
                    }
                }
            }
        }
        Value::Object(values)
    }
}
