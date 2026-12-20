use crate::{
    JANUARY_VERSION as JAN, NOVEMBER_VERSION as NOV, SEPTEMBER_VERSION as SEP, SPEC_VERSION as DEC,
    VERSION,
    diagnostics::Log,
    model::text,
    parser::{self, Document},
    validation::schema::valid_version,
};
use std::path::{Path, PathBuf};

pub mod files;
pub mod plan;
pub mod validate;

pub const TOOL_FILES: [&str; 4] = [
    "opentp.yaml",
    "opentp.yml",
    "opentp.cli.yaml",
    "opentp.cli.yml",
];
pub fn file_version(version: &str, pinned: bool, expected: &str) -> String {
    let hint = if version != JAN {
        ""
    } else if pinned && expected == SEP {
        " Pin a plan ref whose files are all on 2026-09."
    } else if pinned {
        " Pin a plan ref whose files are all on the same version."
    } else if expected == DEC {
        " Restore a consistent plan snapshot before running \"opentp migrate --to 2026-12\"."
    } else if expected == NOV {
        " Restore a consistent plan snapshot before running \"opentp migrate --to 2026-11\"."
    } else {
        " Run \"opentp migrate\" to upgrade it."
    };
    format!("Unsupported OpenTrackPlan schema version '{version}'. Expected '{expected}'.{hint}")
}
pub fn find(root: &Path) -> Option<PathBuf> {
    TOOL_FILES[..2]
        .iter()
        .map(|name| root.join(name))
        .find(|p| p.exists())
}
pub fn read(path: &Path) -> Result<Document, String> {
    #[cfg(not(target_arch = "wasm32"))]
    let text = crate::locations::read(path);
    #[cfg(target_arch = "wasm32")]
    let text = std::fs::read_to_string(path);
    let text = text.map_err(|e| format!("{e}: {}", path.display()))?;
    parser::parse(&text)
}
pub fn load(root: &Path, pinned: Option<&str>, log: Log) -> Result<Document, String> {
    let path =
        find(root).ok_or_else(|| format!("opentp.yaml not found root={}", files::quoted(root)))?;
    log.debug(format!(
        "Loading config configPath={}",
        files::quoted(&path)
    ));
    let doc = (|| {
        if root.join("opentp.yml").exists() && root.join("opentp.yaml").exists() {
            return Err(format!(
                "Both opentp.yaml and opentp.yml exist in {}; keep one",
                root.display()
            ));
        }
        let doc = read(&path)?;
        check_plan(&doc.value, pinned)?;
        Ok(doc)
    })()
    .map_err(|e| format!("{e} file={}", files::quoted(&path)))?;
    log.debug(format!(
        "Config loaded title={} version={}",
        doc.value["info"]["title"], doc.value["info"]["version"]
    ));
    Ok(doc)
}
#[cfg(not(target_arch = "wasm32"))]
pub mod application;
pub mod settings;
#[cfg(not(target_arch = "wasm32"))]
pub mod source;
pub mod tracker;

pub(crate) fn check_plan(config: &serde_json::Value, pinned: Option<&str>) -> Result<(), String> {
    if !config.is_object() {
        return Err("Expected a mapping with 'opentp', 'info' and 'spec'".into());
    }
    match text(&config["opentp"]) {
        "" => return Err("Missing required field: opentp".into()),
        JAN => {
            return Err(if let Some(p) = pinned {
                format!(
                    "The pinned plan {p} uses OpenTrackPlan {JAN}; opentp {VERSION} reads {SEP}, {NOV} and {DEC}. Pin a plan ref that is on {SEP}, {NOV} or {DEC} (or keep opentp 0.9.1: OPENTP_VERSION=0.9.1)."
                )
            } else {
                format!(
                    "This plan uses OpenTrackPlan {JAN}; opentp {VERSION} reads {SEP}, {NOV} and {DEC}. Run \"opentp migrate\" for {SEP}, \"opentp migrate --to {NOV}\" for {NOV} or \"opentp migrate --to {DEC}\" for {DEC} (or keep opentp 0.9.1: OPENTP_VERSION=0.9.1)."
                )
            });
        }
        SEP | NOV | DEC => (),
        v if !valid_version(v) => {
            return Err(format!(
                "Invalid spec version '{v}'. Expected format YYYY-MM (e.g., {NOV})"
            ));
        }
        v => {
            return Err(format!(
                "Unsupported OpenTrackPlan schema version '{v}'. This CLI supports '{SEP}', '{NOV}' and '{DEC}'."
            ));
        }
    }
    for at in [
        "info",
        "info.title",
        "info.version",
        "spec",
        "spec.paths",
        "spec.paths.events",
        "spec.paths.events.root",
        "spec.paths.events.template",
        "spec.events",
        "spec.events.taxonomy",
        "spec.events.payload",
        "spec.events.payload.targets",
        "spec.events.payload.targets.all",
    ] {
        let value = at.split('.').fold(config, |v, k| &v[k]);
        if value.is_null() || value == "" || value == false || value.as_f64() == Some(0.) {
            return Err(format!("Missing required field: {at}"));
        }
    }
    let paths = &config["spec"]["paths"];
    for key in ["events", "dictionaries", "types"] {
        if paths.get(key).is_some() && !paths[key]["root"].is_string() {
            return Err(format!(
                "Invalid field: spec.paths.{key}.root must be a string"
            ));
        }
    }
    Ok(())
}
