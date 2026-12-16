//! Settings from a pinned repository can contribute tracker mappings and rule
//! bindings. Its plugins, webhooks, generation runs and keygen are never used.
use super::{
    self as config,
    settings::{self, LABEL, Settings},
    source,
    tracker::paths,
};
use crate::{
    SPEC_VERSION, VERSION,
    diagnostics::Log,
    model::{entries, strings, text},
    parser::Document,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub struct Project {
    pub root: PathBuf,
    pub doc: Document,
    pub settings: Settings,
    pub pinned: Option<String>,
    pub tracker_origin: Value,
    pub plan_webhooks: Vec<String>,
    pub plan_plugins: Vec<String>,
}
pub fn merge(app: &Value, plan: &Value) -> Value {
    let mut result = Value::Object(
        entries(app)
            .filter(|(k, _)| !matches!(k.as_str(), "keygen" | "checks" | "tracker"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    let tracker = paths::merge(&plan["tracker"], &app["tracker"]);
    if !tracker.is_null() {
        result["tracker"] = tracker
    }
    if let Some(plugins) = app["checks"].get("plugins") {
        result["checks"]["plugins"] = plugins.clone()
    }
    for key in ["bindings", "severity"] {
        let base = &plan["checks"][key];
        let override_ = &app["checks"][key];
        if base.is_object() || override_.is_object() {
            let mut merged = json!({});
            for (name, value) in entries(base)
                .filter(|(_, v)| key == "severity" || v.get("rule").is_some())
                .chain(entries(override_))
            {
                merged[name] = value.clone();
            }
            result["checks"][key] = merged
        }
    }
    result
}
fn warn(log: Log, label: &str, plugins: &[String], webhooks: &[String]) {
    let mut names = vec![];
    let mut kinds = vec![];
    for (name, values) in [("plugins", plugins), ("webhook bindings", webhooks)] {
        if !values.is_empty() {
            kinds.push(name);
            names.push(format!("{name} ({})", values.join(", ")))
        }
    }
    if !names.is_empty() {
        let bound = if webhooks.is_empty() {
            "their rules"
        } else {
            "them"
        };
        log.warn(format!("{label} names {}; {} of the plan repository never run in an application repository (checks bound to {bound} count as unknown checks)",names.join(" and "),kinds.join(" and ")));
    }
}
type Load = fn(&Path, Option<&str>, Log) -> Result<Document, String>;
fn open(root: &Path, file: &Path, log: Log, load: Load) -> Result<Project, String> {
    let app = settings::read_settings(file, LABEL)?;
    let written = app["plan"]
        .as_str()
        .ok_or("opentp.cli.yaml: plan: missing (not an application file)")?;
    let pinned = source::redact(written);
    let mut errors = vec![];
    if config::find(root).is_some() {
        errors.push(settings::MIXED.to_owned())
    }
    if let Err(e) = settings::check(&app, None, VERSION, true) {
        errors.push(e)
    }
    if !errors.is_empty() {
        return Err(errors.join("\n✗ "));
    }
    let dir = file.parent().unwrap_or(root);
    let source = source::parse(written, dir).map_err(|e| format!("{LABEL}: plan: {e}"))?;
    let plan_root = source
        .directory(log)
        .map_err(|e| format!("{LABEL}: plan: {e}"))?;
    if config::find(&plan_root).is_none() {
        return Err(format!(
            "{LABEL}: plan: no opentp.yaml in {}{}",
            plan_root.display(),
            source.suffix()
        ));
    }
    log.debug(format!(
        "Application repository plan={} root={}",
        json!(pinned),
        config::files::quoted(&plan_root)
    ));
    let doc = load(&plan_root, Some(&pinned), log)?;
    let label = format!("opentp.cli.yaml of the plan '{pinned}'");
    if doc.value.is_object() && app["opentp"] != SPEC_VERSION {
        errors.push(format!("{LABEL}: opentp: '{}' does not match the plan's opentp '{SPEC_VERSION}' (the pinned plan {pinned})",text(&app["opentp"])))
    }
    let settings = settings::find(&plan_root, None)
        .map_err(|e| format!("{label}: {e}"))
        .and_then(|path| match path {
            Some(p) => settings::read_settings(&p, &label),
            None => Ok(Value::Null),
        });
    let plan = match settings {
        Ok(v) => v,
        Err(e) => {
            errors.push(e);
            Value::Null
        }
    };
    if plan.is_object() {
        if doc.value.is_object() && plan["opentp"] != SPEC_VERSION {
            errors.push(format!("{label}: opentp: '{}' does not match the plan's opentp '{SPEC_VERSION}' (opentp.yaml)",text(&plan["opentp"])))
        }
        if let Some(e) = settings::range_problem(&plan["cli"], VERSION, &label) {
            errors.push(e)
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n✗ "));
    }
    let plan_plugins: Vec<_> = ["keygen", "checks", "generate"]
        .into_iter()
        .flat_map(|k| strings(&plan[k]["plugins"]).map(str::to_owned))
        .collect();
    let plan_webhooks: Vec<_> = entries(&plan["checks"]["bindings"])
        .filter(|(id, v)| {
            v.get("webhook").is_some() && app["checks"]["bindings"].get(*id).is_none()
        })
        .map(|(k, _)| k.clone())
        .collect();
    let mut origin = Value::Null;
    if plan.get("tracker").is_some() {
        origin = json!({"planLabel":label});
        if let Some(t) = app.get("tracker") {
            origin["app"] = t.clone()
        }
    }
    if app.get("keygen").is_some() {
        log.warn("opentp.cli.yaml: keygen is ignored in an application repository (plan:): event keys are checked and fixed in the plan repository")
    }
    warn(log, &label, &plan_plugins, &plan_webhooks);
    let mut value = merge(&app, &plan);
    value["plan"] = pinned.clone().into();
    Ok(Project {
        root: plan_root,
        doc,
        settings: Settings {
            path: Some(file.into()),
            dir: dir.into(),
            value,
        },
        pinned: Some(pinned),
        tracker_origin: origin,
        plan_webhooks,
        plan_plugins,
    })
}
pub fn project(
    root: &Path,
    explicit: Option<&Path>,
    writer: Option<&str>,
    log: Log,
) -> Result<Project, String> {
    project_using(root, explicit, writer, log, config::load)
}

pub(crate) fn project_using(
    root: &Path,
    explicit: Option<&Path>,
    writer: Option<&str>,
    log: Log,
    load: Load,
) -> Result<Project, String> {
    if let Some(file) = settings::application(root, explicit)? {
        if let Some(command) = writer {
            return Err(format!(
                "{command} edits the plan repository; run it there (opentp.cli.yaml has plan:)"
            ));
        }
        return open(root, &file, log, load);
    }
    let doc = load(root, None, log)?;
    let settings = settings::load(root, explicit, doc.value["opentp"].as_str(), log)?;
    Ok(Project {
        root: root.into(),
        doc,
        settings,
        pinned: None,
        tracker_origin: Value::Null,
        plan_webhooks: vec![],
        plan_plugins: vec![],
    })
}
