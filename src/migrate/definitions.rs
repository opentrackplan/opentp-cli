//! Migrate individual field definitions while keeping untouched YAML verbatim.
use super::{
    analysis::{self, FieldType, View},
    edit::{
        self, Changes, Edits, column, flow, mapping, padding, pair_range, reindent, resolve, slice,
        span,
    },
    report::{Finding, Findings, Notes, REQUIRED_FALSE, VALUE_REQUIRED},
    scan::File,
    webhooks::Webhooks,
};
use crate::parser::{
    Kind, Node, Pair,
    edit::{Edit, apply, eol, quote},
    scalar,
};
use saphyr_parser::ScalarStyle;
use serde_json::{Value, json};

pub struct Target<'a> {
    pub file: &'a File,
    pub edits: Edits,
    pub notes: Notes,
    pub findings: &'a mut Findings,
    hooks: &'a Webhooks<'a>,
}
pub struct Definition<'a> {
    pub pair: &'a Pair,
    pub data: &'a Value,
    pub at: &'a str,
    pub effective: Option<FieldType>,
    pub fixed: bool,
    pub insert: &'a [String],
}
impl<'a> Target<'a> {
    pub fn new(file: &'a File, hooks: &'a Webhooks, findings: &'a mut Findings) -> Self {
        let mut edits = vec![];
        let mut notes = Notes::default();
        edit::header(file, &mut edits, &mut notes);
        Self {
            file,
            edits,
            notes,
            findings,
            hooks,
        }
    }
    pub fn finish(self) -> Result<(String, Notes), Finding> {
        apply(&self.file.source, &self.edits)
            .map(|s| (s, self.notes))
            .map_err(|e| Finding::internal(&self.file.rel, e))
    }
    pub fn definition(&mut self, def: Definition) {
        if !mapping(&def.pair.value) {
            return;
        }
        let n = self.edits.len();
        if let Err(e) = self.edit(&def) {
            self.edits.truncate(n);
            self.findings.manual(&self.file.rel,def.at,format!("Could not edit this definition automatically ({e}): apply the 2026-09 changes by hand"));
        }
    }
    fn edit(&mut self, d: &Definition) -> Result<(), String> {
        let s = &self.file.source;
        let map = &d.pair.value;
        let mut changes = Changes::new();
        for p in map.pairs() {
            let name = &p.name;
            let at = format!("{}.{name}", d.at);
            let value = &d.data[name];
            let remove = match name.as_str() {
                "enum" if value.as_array().is_some_and(Vec::is_empty) => {
                    self.findings.blockers.push(self.file.error(
                        &at,
                        "Review the empty January enum. Specify the legal choices or remove it explicitly if the field is unrestricted.",
                    ));
                    Some("removed enum: []")
                }
                "valueRequired" if d.fixed && value == true => {
                    self.edits.push(Edit::new(pair_range(p), "policy: fixed"));
                    self.notes.count("valueRequired: true -> policy: fixed");
                    None
                }
                "valueRequired" => {
                    if self.file.kind == "event" {
                        self.findings.warn(&self.file.rel, &at, VALUE_REQUIRED);
                    }
                    Some("removed valueRequired")
                }
                "required" if d.fixed => Some("removed required (policy: fixed)"),
                "required" if value == false && map.pair("value").is_some() => {
                    self.findings.warn(&self.file.rel, &at, REQUIRED_FALSE);
                    Some("removed required: false next to value")
                }
                "example" => {
                    if let Some(t) = &d.effective {
                        let items = match t.ty.as_str() {
                            "string" => std::slice::from_ref(&p.value),
                            "array" if t.items.as_deref() == Some("string") => p.value.items(),
                            _ => &[],
                        };
                        for node in items {
                            if matches!(node.kind, Kind::Scalar(ScalarStyle::Plain))
                                && matches!(
                                    scalar(node.source(s)),
                                    Value::Bool(_) | Value::Number(_)
                                )
                            {
                                self.edits
                                    .push(Edit::new(node.range.clone(), quote(node.source(s))));
                                self.notes.count("quoted a number or boolean example")
                            }
                        }
                    }
                    None
                }
                "x-opentp" => {
                    self.extension(map, p, value, &at, &mut changes)?;
                    None
                }
                "items" => {
                    let effective = d
                        .effective
                        .as_ref()
                        .and_then(|t| t.items.clone())
                        .map(|ty| FieldType { ty, items: None });
                    self.definition(Definition {
                        pair: p,
                        data: value,
                        at: &at,
                        effective,
                        fixed: false,
                        insert: &[],
                    });
                    None
                }
                _ => None,
            };
            if let Some(what) = remove {
                self.notes.count(what);
                changes.insert(name.clone(), None);
            }
        }
        edit::change(s, map, &changes, d.insert, &mut self.edits, Some(d.pair))
    }
    fn extension(
        &mut self,
        map: &Node,
        p: &Pair,
        data: &Value,
        at: &str,
        changes: &mut Changes,
    ) -> Result<(), String> {
        let s = &self.file.source;
        let name = &self.file.rel;
        let root = self.file.root();
        let alias = matches!(p.value.kind, Kind::Alias(_));
        let ext = resolve(root, &p.value);
        if data.is_null() {
            self.notes.count("removed x-opentp");
            changes.insert(p.name.clone(), None);
            return Ok(());
        }
        if !mapping(ext) {
            self.findings
                .manual(name, at, "x-opentp is not a mapping: remove it");
            return Ok(());
        }
        let checks = ext.pair("checks");
        let unknown = ext
            .pairs()
            .iter()
            .filter(|m| !matches!(m.name.as_str(), "role" | "checks"))
            .collect::<Vec<_>>();
        for sub in &unknown {
            let key = &sub.name;
            self.findings.manual(name,&format!("{at}.{key}"),format!("x-opentp.{key} has no 2026-09 equivalent: move or remove it, then remove x-opentp"));
        }
        if checks.is_some() && map.pair("checks").is_some() {
            self.findings.manual(name,at,"Both checks and x-opentp.checks are set: merge x-opentp.checks into checks by hand, then remove x-opentp");
            return Ok(());
        }
        if ext.pair("role").is_some() {
            self.findings.review.push(self.file.error(
                &format!("{at}.role"),
                "The old x-opentp.role will be removed. Check any external consumers of this role.",
            ));
            self.notes.count("removed x-opentp.role")
        }
        if checks.is_none() && unknown.is_empty() {
            changes.insert(p.name.clone(), None);
            return Ok(());
        }
        let mut hooks = vec![];
        let mut parts = vec![];
        if let Some(c) = checks {
            self.notes.count("x-opentp.checks -> checks");
            let node = resolve(root, &c.value);
            let expand = alias || matches!(c.value.kind, Kind::Alias(_));
            let mut values = json!({});
            for field in node.pairs() {
                if let Some(id) = self.hooks.id(name, field) {
                    self.notes.count("webhook check -> binding");
                    if expand {
                        values[id] = true.into()
                    } else {
                        hooks.push(Edit::new(pair_range(field), format!("{id}: true")))
                    }
                } else if expand {
                    values[&field.name] = data["checks"][&field.name].clone()
                }
            }
            if expand {
                let value = if mapping(node) {
                    &values
                } else {
                    &data["checks"]
                };
                parts.push(format!("checks: {}", flow(value)));
            } else if ext.flow && unknown.is_empty() {
                self.edits
                    .push(Edit::new(pair_range(p), slice(s, pair_range(c), &hooks)?));
                return Ok(());
            } else if map.flow || ext.flow {
                parts.push(slice(s, pair_range(c), &hooks)?);
            }
        }
        let col = column(s, p.key.range.start);
        let replacement = if alias || map.flow || ext.flow || !parts.is_empty() {
            if !unknown.is_empty() {
                if alias {
                    parts.push(s[pair_range(p)].to_owned())
                } else {
                    let pad = padding(s, ext);
                    let rest = unknown
                        .iter()
                        .map(|m| &s[pair_range(m)])
                        .collect::<Vec<_>>()
                        .join(", ");
                    parts.push(format!("x-opentp: {{{pad}{rest}{pad}}}"));
                }
            }
            if map.flow {
                parts.join(", ")
            } else {
                parts
                    .iter()
                    .map(|part| format!("{}{part}{}", " ".repeat(col), eol(s)))
                    .collect()
            }
        } else {
            let mut out = String::new();
            if let Some(c) = checks {
                let block = slice(s, span(s, c)?, &hooks)?;
                out.push_str(&reindent(&block, column(s, c.key.range.start), col));
            }
            if !unknown.is_empty() {
                let mut removed = vec![];
                for field in ext
                    .pairs()
                    .iter()
                    .filter(|m| matches!(m.name.as_str(), "role" | "checks"))
                {
                    removed.push(Edit::new(span(s, field)?, ""));
                }
                out.push_str(&slice(s, span(s, p)?, &removed)?);
            }
            out
        };
        changes.insert(p.name.clone(), Some(replacement));
        Ok(())
    }
}

pub fn event(
    file: &File,
    config: &Value,
    view: &View,
    hooks: &Webhooks,
    findings: &mut Findings,
) -> Result<(String, Notes), Finding> {
    let mut target = Target::new(file, hooks, findings);
    if file.kind == "event" {
        for d in analysis::written(file) {
            if let Some(pair) = d.pair {
                target.definition(Definition {
                    pair,
                    data: d.def,
                    at: &d.path,
                    effective: Some(view.effective_type(d.def, d.name, d.selector, config)),
                    fixed: false,
                    insert: &[],
                });
            }
        }
    }
    target.finish()
}
