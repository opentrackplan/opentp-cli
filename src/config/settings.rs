//! CLI configuration is local to the directory that declares it. An explicit
//! file is selected from the invocation directory, never from a parent plan.
use super::{TOOL_FILES, files, read};
use crate::{
    VERSION,
    diagnostics::Log,
    model::text,
    validation::{document::MERGE, schema::settings::problems},
};
use node_semver::{Range, Version};
use serde_json::Value;
use std::path::{Path, PathBuf};
pub const LABEL: &str = "opentp.cli.yaml";
pub const REMOVED_PLUGINS: &str = "JavaScript plugins are no longer supported. Remove plugin settings and flags. Use built-in checks, transforms or generators, or compile a custom Rust build.";
pub const GROUPS: [&str; 4] = ["describe", "search", "validate", "generate"];
pub const MIXED: &str = "opentp.cli.yaml: plan: an application repository has no opentp.yaml of its own, but the project root has one (remove plan: in a plan repository, or opentp.yaml in an application repository)";

#[derive(Debug)]
pub struct Settings {
    pub path: Option<PathBuf>,
    pub dir: PathBuf,
    pub value: Value,
}

pub fn find(root: &Path, explicit: Option<&Path>) -> Result<Option<PathBuf>, String> {
    if let Some(file) = explicit {
        let file = files::absolute(file);
        if !file.is_file() {
            return Err(format!("--cli-config: file not found: {}", file.display()));
        }
        return Ok(Some(file));
    }
    let root = files::absolute(root);
    let mut names = TOOL_FILES[2..]
        .iter()
        .map(|name| root.join(name))
        .filter(|file| file.exists());
    let first = names.next();
    if names.next().is_some() {
        return Err(format!(
            "Both opentp.cli.yaml and opentp.cli.yml exist in {}; keep one",
            root.display()
        ));
    }
    Ok(first)
}
fn lines(lines: impl IntoIterator<Item = String>) -> String {
    lines.into_iter().collect::<Vec<_>>().join("\n✗ ")
}
pub fn check_shape(document: &crate::parser::Document, label: &str) -> Result<(), String> {
    if !document.value.is_object() {
        return Err(format!("{label}: expected a mapping with 'opentp'"));
    }
    if !document.merges.is_empty() {
        return Err(lines(
            document
                .merges
                .iter()
                .map(|key| format!("{label}: {key}: {MERGE}")),
        ));
    }
    let errors = problems(&document.value);
    if errors.is_empty() {
        if let Some(v) = document.value.get("coverage") {
            crate::coverage::config::check(v).map_err(|e| format!("{label}: {e}"))?;
        }
        Ok(())
    } else {
        Err(lines(errors.iter().map(|e| format!("{label}: {e}"))))
    }
}
pub fn read_settings(file: &Path, label: &str) -> Result<Value, String> {
    let document = read(file).map_err(|e| format!("{label}: {e}"))?;
    check_shape(&document, label)?;
    Ok(document.value)
}
pub fn application(root: &Path, explicit: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let result = (|| {
        let Some(file) = find(root, explicit)? else {
            return Ok(None);
        };
        let d = read(&file).map_err(|e| format!("{LABEL}: {e}"))?;
        if !d.value.is_object() {
            return Err(format!("{LABEL}: expected a mapping with 'opentp'"));
        }
        Ok(d.value.get("plan").is_some().then_some(file))
    })();
    if super::find(root).is_some() && result.is_err() {
        Ok(None)
    } else {
        result
    }
}
pub fn range_problem(range: &Value, version: &str, label: &str) -> Option<String> {
    let s = range.as_str()?;
    let Ok(r) = Range::parse(s.trim()) else {
        return Some(format!("{label}: cli: '{s}' is not a valid version range"));
    };
    if let Ok(v) = Version::parse(version) {
        if v.satisfies(&r) {
            return None;
        }
        // npm includePrerelease lowers incomplete lower bounds to x.y.z-0.
        if !v.pre_release.is_empty() {
            let lower = format!("{}.{}.{}", v.major, v.minor, v.patch);
            if !s.contains(&lower) && Version::parse(lower).is_ok_and(|v| v.satisfies(&r)) {
                return None;
            }
        }
    }
    Some(format!(
        "{label}: cli: this plan needs opentp {s}, but this is opentp {version} (install a matching version, e.g. with OPENTP_VERSION)"
    ))
}
pub fn check(
    v: &Value,
    plan_version: Option<&str>,
    version: &str,
    application: bool,
) -> Result<(), String> {
    let mut errors = vec![];
    if let Some(p) = plan_version
        && v["opentp"] != p
    {
        errors.push(format!(
            "{LABEL}: opentp: '{}' does not match the plan's opentp '{p}' (opentp.yaml)",
            text(&v["opentp"])
        ))
    }
    if let Some(e) = range_problem(&v["cli"], version, LABEL) {
        errors.push(e)
    }
    if v.get("plan").is_some() && !application {
        errors.push(MIXED.into())
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(lines(errors))
    }
}
pub fn load(
    root: &Path,
    explicit: Option<&Path>,
    plan_version: Option<&str>,
    log: Log,
) -> Result<Settings, String> {
    let path = find(root, explicit)?;
    let Some(file) = &path else {
        return Ok(Settings {
            path: None,
            dir: root.into(),
            value: Value::Null,
        });
    };
    let value = read_settings(file, LABEL)?;
    check(&value, plan_version, VERSION, false)?;
    log.debug(format!(
        "Loaded opentp.cli.yaml file={}",
        files::quoted(file)
    ));
    Ok(Settings {
        dir: file.parent().unwrap_or(root).into(),
        path,
        value,
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Off,
    Warning,
    Error,
}
pub fn severity(settings: &Value, fail_on: &[String], name: &str) -> Severity {
    if fail_on.iter().any(|v| v == name) {
        return Severity::Error;
    }
    match text(&settings["checks"]["severity"][name]) {
        "off" => Severity::Off,
        "error" => Severity::Error,
        _ => Severity::Warning,
    }
}
pub fn groups(settings: &Value) -> Vec<&str> {
    let list = &settings["mcp"]["tools"];
    if list.is_array() {
        crate::model::strings(list).collect()
    } else {
        GROUPS.to_vec()
    }
}

pub(crate) const KOTLIN_KEYWORDS: &str = "as break class continue do else false for fun if in interface is null object package return super this throw true try typealias typeof val var when while";

pub(crate) fn kotlin_package(value: &str) -> Result<(), String> {
    if matches!(value.split('.').next(), Some("kotlin" | "java")) {
        return Err("Invalid Kotlin package. The kotlin and java namespaces are reserved".into());
    }
    for part in value.split('.') {
        if !part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || !part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || part.chars().all(|c| c == '_')
            || KOTLIN_KEYWORDS.split_whitespace().any(|k| k == part)
        {
            return Err("Invalid Kotlin package. Use dot-separated identifiers such as com.example.analytics without reserved words".into());
        }
    }
    Ok(())
}
