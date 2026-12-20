//! Generators share event selection and effective payload resolution with validation.
mod calls;
pub(crate) mod example;
mod layout;
mod names;
mod native;
mod providers;
mod records;
mod resolved;
pub mod select;
mod site;
mod template;
pub mod typescript;
use crate::{
    config::{files, plan::Plan, tracker, validate::validate_config},
    diagnostics::Issue,
    model::{Event, js_order, text},
    resolver::EventView,
    validation::ignore::schema_errors,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;
pub const BUILTINS: &[&str] = &["json", "yaml", "template", "ts", "kotlin", "swift", "site"];

pub(crate) use site::available as site_available;

pub(crate) fn resolved_export(name: &str, options: &Value) -> bool {
    name == "site" || matches!(name, "json" | "yaml") && options["full"] != true
}

pub fn load_errors(p: &Plan, tracker: &tracker::Resolution) -> Vec<Issue> {
    export_errors(p, tracker, false)
}

pub(crate) fn export_errors(p: &Plan, tracker: &tracker::Resolution, resolved: bool) -> Vec<Issue> {
    if resolved || p.profile() != crate::Spec::September {
        let mut validator = crate::validation::Validator::new(p, &[], false);
        if p.profile() == crate::Spec::September {
            // Validate effective fields without changing the historical
            // September generator's policy on tool-only severities.
            use crate::config::settings::Severity;
            validator.overlap = Severity::Off;
            validator.unmatched_event_path = Severity::Off;
            validator.unknown = Severity::Off;
        }
        return validator
            .all()
            .into_iter()
            .filter(Issue::is_error)
            .collect();
    }
    validate_config(&p.config, &p.walk)
        .into_iter()
        .map(|e| e.at("opentp.yaml"))
        .chain(
            p.keygen_errors
                .iter()
                .cloned()
                .map(|e| e.at("opentp.cli.yaml")),
        )
        .chain(tracker.problems.iter().map(tracker::Problem::issue))
        .chain(p.dict_errors.iter().chain(&p.event_errors).cloned())
        .chain(schema_errors(&p.events, p.pinned.is_none()))
        .collect()
}

pub fn run_options(entry: &Value, dir: &Path, output: bool) -> Value {
    let mut options = json!({});
    for key in ["output", "file", "pretty", "target", "full", "package"] {
        if key == "output" && !output {
            continue;
        }
        if let Some(value) = entry.get(key) {
            options[key] = if matches!(key, "output" | "file") {
                json!(files::absolute(&dir.join(text(value))))
            } else {
                value.clone()
            }
        }
    }
    options
}

pub fn payload(plan: &Plan, event: &Event) -> Value {
    authoring_payload(plan, plan.view().event(event))
}

fn authoring_payload(plan: &Plan, event: EventView<'_>) -> Value {
    let mut out = json!({});
    for target in event.targets() {
        let id = target.id();
        let t = target.target;
        let mut versions = json!({});
        for shape in target.versions() {
            let key = &shape.version.key;
            let fields = shape
                .fields
                .iter()
                .map(|(name, item)| {
                    (
                        (*name).to_owned(),
                        if plan.profile() == crate::Spec::December {
                            shape.projected(&item.field, plan)
                        } else {
                            item.field.as_ref().clone()
                        },
                    )
                })
                .collect();
            let mut version = json!({});
            version["fields"] = Value::Object(fields);
            if shape.deprecated {
                version["deprecated"] = json!(true)
            }
            versions[key] = version;
        }
        let current = &t.current;
        let mut item = json!({"fields":{}});
        if let Some(fields) = versions[current].get("fields") {
            item["fields"] = fields.clone()
        }
        if t.versioned {
            item["current"] = json!(current);
            item["aliases"] = json!(t.aliases);
            item["versions"] = versions;
        }
        out[id] = item;
    }
    out
}

fn raw(event: &Event) -> Value {
    let mut v = json!({});
    if let Some(key) = event.raw().get("key") {
        v["key"] = key.clone()
    }
    v["taxonomy"] = event.taxonomy.clone();
    if let Some(l) = event.raw().get("lifecycle") {
        v["lifecycle"] = l.clone()
    }
    if let Some(p) = event.raw().get("payload") {
        v["payload"] = p.clone()
    }
    v
}

pub struct Context<'a> {
    pub plan: &'a Plan,
    pub events: &'a [&'a Event],
    pub tracker: &'a Value,
    pub options: &'a Value,
}
impl Context<'_> {
    pub fn export(&self) -> Value {
        let p = self.plan;
        let spec = &p.source_config()["spec"];
        let mut data = json!({});
        for k in ["opentp", "info"] {
            if let Some(value) = p.config.get(k) {
                data[k] = value.clone()
            }
        }
        for (name, value) in [
            ("catalog", &spec["events"]["payload"]["schema"]),
            ("targets", &spec["targets"]),
            ("checks", &spec["checks"]),
        ] {
            data[name] = if value.is_null() {
                json!({})
            } else {
                value.clone()
            };
        }
        data["events"] = Value::Array(
            self.events
                .iter()
                .map(|ev| {
                    let mut raw = raw(ev);
                    raw["effectivePayload"] = payload(p, ev);
                    raw
                })
                .collect(),
        );
        if p.profile() == crate::Spec::December {
            data["types"] = Value::Object(
                p.view()
                    .types()
                    .map(|(id, def)| {
                        let mut field = p.view().project(&def.field);
                        field.as_object_mut().unwrap().shift_remove("typeId");
                        if let Some(parent) = def.source["type"]
                            .as_str()
                            .filter(|s| p.types.declarations.contains_key(*s))
                        {
                            field["typeId"] = json!(parent)
                        }
                        (id.to_owned(), field)
                    })
                    .collect(),
            );
            data["typeSources"] = Value::Object(
                p.view()
                    .types()
                    .map(|(id, def)| (id.to_owned(), def.source.clone()))
                    .collect(),
            );
            js_order(&mut data);
            return data;
        }
        let mut dicts: Vec<_> = p.dicts.iter().collect();
        dicts.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
        data["dictionaries"] = Value::Object(
            dicts
                .into_iter()
                .map(|(k, v)| (k.clone(), json!(v)))
                .collect(),
        );
        js_order(&mut data);
        data
    }
    pub fn generate(&self, name: &str) -> Result<Output, String> {
        if self.plan.profile() == crate::Spec::December
            && matches!(name, "json" | "yaml" | "template")
        {
            self.check_expansion(name == "template" || self.options["full"] == true)?;
        }
        let content = match name {
            "json" => {
                let data = self.document()?;
                let mut out = crate::model::numbers::encode(&data, self.options["pretty"] != false);
                out.push('\n');
                out
            }
            "yaml" => crate::parser::yaml::stringify(&self.document()?),
            "site" => site::generate(self)?,
            "template" => template::generate(self)?,
            "ts" => typescript::generate(self)?,
            "kotlin" | "swift" => native::generate(self, name)?,
            _ => return Err(format!("Unknown generator '{name}'")),
        };
        Ok(
            if let Some(path) = self.options["output"].as_str().filter(|s| !s.is_empty()) {
                Output {
                    files: vec![Generated {
                        path: path.to_owned(),
                        content,
                    }],
                    stdout: None,
                }
            } else {
                Output {
                    stdout: Some(content),
                    files: vec![],
                }
            },
        )
    }
}
#[derive(Serialize)]
pub struct Generated {
    pub path: String,
    pub content: String,
}
#[derive(Serialize)]
pub struct Output {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Generated>,
}
