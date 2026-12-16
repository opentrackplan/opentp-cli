//! Exports, text templates, TypeScript generation and the JavaScript plugin
//! contract use the same selected events and resolved fields as validation.
pub mod select;
mod template;
pub mod typescript;
use crate::{
    config::{files, plan::Plan, tracker, validate::validate_config},
    diagnostics::Issue,
    model::{Event, array, js_order, text},
    resolver::{UNVERSIONED, effective, layers::target_ids},
    validation::{fields::deprecated, ignore::schema_errors},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;
pub const BUILTINS: &[&str] = &["json", "yaml", "template", "ts"];
pub fn names(p: &Plan) -> Vec<&str> {
    let mut list = BUILTINS.to_vec();
    for name in p.plugins.names("generate") {
        if !list.contains(&name.as_str()) {
            list.push(name)
        }
    }
    list
}

pub fn load_errors(p: &Plan, tracker: &tracker::Resolution) -> Vec<Issue> {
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
    for key in ["output", "file", "pretty", "target"] {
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
    let mut out = json!({});
    let resolved = event.resolved(&plan.config, &plan.dicts);
    for id in target_ids(&plan.config) {
        let Some(t) = resolved.targets.get(id) else {
            continue;
        };
        let mut versions = json!({});
        for (key, v) in t.versions.iter() {
            let fields = effective(&v.schema, &plan.bases[id], &plan.dicts)
                .into_iter()
                .map(|(name, item)| (name.to_owned(), item.field.into_owned()))
                .collect();
            let mut version = json!({});
            version["fields"] = Value::Object(fields);
            if v.meta.as_ref().is_some_and(deprecated) {
                version["deprecated"] = json!(true)
            }
            versions[key] = version;
        }
        let current = if t.versions.contains_key(&t.current) {
            &t.current
        } else {
            t.aliases.get(&t.current).unwrap_or(&t.current)
        };
        let mut item = json!({"fields":{}});
        if let Some(fields) = versions[current].get("fields") {
            item["fields"] = fields.clone()
        }
        if t.current != UNVERSIONED {
            item["current"] = json!(current);
            item["aliases"] = json!(t.aliases);
            item["versions"] = versions;
        }
        out[id] = item;
    }
    out
}

pub fn plugin_event(event: &Event) -> Value {
    raw(event, true)
}
fn raw(event: &Event, full: bool) -> Value {
    let mut v = json!({});
    if full {
        v["filePath"] = json!(event.file);
        v["relativePath"] = json!(event.path);
        if let Some(ver) = event.doc.get("opentp") {
            v["opentp"] = ver.clone()
        }
    }
    if let Some(key) = event.raw().get("key") {
        v["key"] = key.clone()
    }
    if full {
        v["expectedKey"] = json!(event.expected);
        if let Some(e) = &event.key_error {
            v["keygenError"] = json!(e)
        }
    }
    v["taxonomy"] = event.taxonomy.clone();
    if let Some(l) = event.raw().get("lifecycle") {
        v["lifecycle"] = l.clone()
    }
    if full {
        if let Some(a) = event.raw().get("aliases") {
            v["aliases"] = a.clone()
        }
        v["ignore"] = json!(event.ignore());
    }
    if let Some(p) = event.raw().get("payload") {
        v["payload"] = p.clone()
    }
    if full {
        let issues = |list: &[Issue]| {
            Value::Array(
                list.iter()
                    .map(|e| json!({"path":e.path,"message":e.message}))
                    .collect(),
            )
        };
        v["fileIssues"] = issues(&event.walk.issues);
        v["schemaIssues"] = issues(&event.structure);
        v["checkRefs"] = json!(event.walk.checks);
        v["dictRefs"] = json!(event.walk.dicts);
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
        let spec = p.spec();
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
                    let mut raw = raw(ev, false);
                    raw["effectivePayload"] = payload(p, ev);
                    raw
                })
                .collect(),
        );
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
    fn plugin(&self, name: &str) -> Result<Output, String> {
        let p = self.plan;
        let events: Vec<_> = self.events.iter().map(|e| plugin_event(e)).collect();
        let resolved: Vec<_> = self.events.iter().map(|e| payload(p, e)).collect();
        let args = json!([{"config":p.config,"events":events,"dictionaries":p.dicts,"options":self.options,"tracker":self.tracker,"cliConfig":p.settings},resolved]);
        let result = p.plugins.call("generate", name, args)?;
        if !result.is_object() {
            return Err("Expected a generator result".into());
        }
        let mut files = vec![];
        for file in array(&result["files"]) {
            let path = file["path"].as_str().ok_or("Generated file needs a path")?;
            let content = file["content"]
                .as_str()
                .ok_or("Generated file needs content")?;
            files.push(Generated {
                path: path.to_owned(),
                content: content.to_owned(),
            });
        }
        Ok(Output {
            stdout: result["stdout"].as_str().map(str::to_owned),
            files,
        })
    }
    pub fn generate(&self, name: &str) -> Result<Output, String> {
        if self.plan.plugins.has("generate", name) {
            return self.plugin(name);
        }
        let content = match name {
            "json" => {
                let data = self.export();
                let mut out = crate::model::numbers::encode(&data, self.options["pretty"] != false);
                out.push('\n');
                out
            }
            "yaml" => crate::parser::yaml::stringify(&self.export()),
            "template" => template::generate(self)?,
            "ts" => typescript::generate(self)?,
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
