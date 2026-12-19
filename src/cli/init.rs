//! Build a complete empty plan in memory, then publish its root last.
use super::{InitOptions, Log, Options};
use crate::{
    SPEC_VERSION, VERSION,
    config::{self, files, plan::Plan, settings},
    diagnostics::{Issue, report, stdout},
    parser::{
        self,
        write::{FileId, Prepared, file_id, multiple_links},
        yaml,
    },
    validation::Validator,
};
use serde::Serialize;
use serde_json::json;
use std::{collections::HashSet, fs, io, path::Path};

const PATHS: [&str; 3] = ["opentp.yaml", "opentp.cli.yaml", "events/.gitkeep"];
const ORDER: [usize; 3] = [2, 1, 0];

pub(super) fn check_options(o: &InitOptions) -> Result<(), String> {
    let bad = |s: &str| {
        s.trim().is_empty()
            || s.chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    };
    if o.targets.is_empty() {
        return Err("init needs at least one concrete --target, for example --target web".into());
    }
    let mut seen = HashSet::new();
    for target in &o.targets {
        if bad(target)
            || matches!(target.as_str(), "schema" | "all")
            || target.contains("::")
            || target.ends_with(':')
        {
            return Err("Use a concrete --target ID. Choose a nonblank single line other than 'all' or 'schema', without '::' or a trailing colon.".into());
        }
        if !seen.insert(target) {
            return Err(format!("Duplicate --target {target:?}"));
        }
    }
    for (flag, value) in [("title", &o.title), ("event-field", &o.event_field)] {
        if value.as_deref().is_some_and(bad) {
            return Err(format!("--{flag} needs a nonblank single line"));
        }
    }
    Ok(())
}

fn scaffold(root: &Path, o: &InitOptions) -> Result<([String; 3], Plan), String> {
    let mut config = json!({
        "opentp":SPEC_VERSION,
        "info":{"title":o.title.as_deref().unwrap_or("Tracking plan"),"version":"1"},
        "spec":{
            "paths":{"events":{"root":"/events","template":"{area}/{event}.yaml"}},
            "events":{
                "taxonomy":{"area":{"title":"Area","type":"string","required":true},"event":{"title":"Event","type":"string","required":true}},
                "payload":{"targets":{"all":o.targets}}
            }
        }
    });
    if let Some(name) = &o.event_field {
        config["spec"]["targets"] =
            json!({"all":{"schema":{(name):{"type":"string","policy":"fixed"}}}});
    }
    let settings = json!({"opentp":SPEC_VERSION,"keygen":{"template":"{area}::{event}"}});
    let texts = [
        format!(
            "# yaml-language-server: $schema=https://opentp.dev/schemas/{SPEC_VERSION}/opentp.schema.json\n{}",
            yaml::stringify(&config)
        ),
        format!(
            "# yaml-language-server: $schema=https://opentp.dev/schemas/cli/opentp.cli.schema.json\n{}",
            yaml::stringify(&settings)
        ),
        String::new(),
    ];
    let doc = parser::parse(&texts[0])?;
    let tools = parser::parse(&texts[1])?;
    if doc.value != config || tools.value != settings {
        return Err("Cannot round-trip init options as YAML".into());
    }
    config::check_plan(&doc.value, None)?;
    settings::check_shape(&tools, settings::LABEL)?;
    settings::check(&tools.value, Some(SPEC_VERSION), VERSION, false)?;
    let mut plan = Plan::from_documents(root, doc, tools.value, Some(root.join(PATHS[1])), None);
    plan.bases = crate::resolver::bases(&plan.config, &plan.dicts);
    if let Some(problem) = Validator::new(&plan, &[], false)
        .all()
        .into_iter()
        .find(Issue::is_error)
    {
        return Err(format!(
            "Invalid init options at {}. {}",
            problem.path, problem.message
        ));
    }
    Ok((texts, plan))
}

#[derive(Serialize)]
struct File<'a> {
    path: &'static str,
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<&'a str>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResultSet<'a> {
    files: Vec<File<'a>>,
    errors: Vec<String>,
    warnings: Vec<String>,
    written: bool,
    written_files: Vec<&'static str>,
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
fn regular(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file()) && !multiple_links(path)
}

// Also catch a case variant on a case-sensitive filesystem before a checkout
// moves to a case-insensitive one.
fn check_names(root: &Path) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if (config::TOOL_FILES.contains(&name.to_ascii_lowercase().as_str())
            || name.eq_ignore_ascii_case("events"))
            && !matches!(&*name, "opentp.yaml" | "opentp.cli.yaml" | "events")
        {
            return Err(io::Error::other(format!("Conflicting project path {name}")));
        }
    }
    Ok(())
}

fn inspect(
    root: &Path,
    texts: &[String; 3],
    plan: &mut Plan,
    files: &mut [File<'_>],
) -> Result<(), String> {
    let conflict = |path: &str| {
        if path == "opentp.cli.yaml" {
            return "Conflict at opentp.cli.yaml. Inspect the existing settings and CLI range. No existing settings were changed.".to_owned();
        }
        format!(
            "Conflict at {path}. Keep the existing project and inspect it, or select an empty --root."
        )
    };
    if root.is_symlink() {
        return Err(conflict("the linked project root"));
    }
    if !root.exists() {
        return Ok(());
    }
    check_names(root).map_err(|e| e.to_string())?;
    let events = root.join("events");
    if exists(&events).map_err(|e| e.to_string())? && (events.is_symlink() || !events.is_dir()) {
        files[2].action = "conflict";
        return Err(conflict("events"));
    }
    for (i, file) in files.iter_mut().enumerate() {
        let path = root.join(file.path);
        if exists(&path).map_err(|e| e.to_string())? {
            file.action = if regular(&path)
                && fs::read(&path).is_ok_and(|bytes| bytes == texts[i].as_bytes())
            {
                "unchanged"
            } else {
                "conflict"
            };
        }
    }
    if let Some(file) = files.iter().find(|f| f.action == "conflict") {
        return Err(conflict(file.path));
    }
    if files.iter().all(|f| f.action == "create") {
        if events.exists()
            && fs::read_dir(events)
                .map_err(|e| e.to_string())?
                .next()
                .is_some()
        {
            files[2].action = "conflict";
            return Err(conflict("the populated events directory"));
        }
        return Ok(());
    }
    if files[..2].iter().all(|f| f.action == "unchanged") && events.is_dir() {
        crate::revision::confine(plan)?;
        if files[2].action == "unchanged" {
            return Ok(());
        }
        plan.load(crate::snapshot::quiet())?;
        if !plan.events.is_empty()
            && !Validator::new(plan, &[], false)
                .all()
                .iter()
                .any(Issue::is_error)
        {
            files[2].action = "unchanged";
            return Ok(());
        }
    }
    for file in files.iter_mut().filter(|f| f.action == "create") {
        file.action = "conflict";
    }
    Err("Partial plan found. Review the existing files or select an empty --root.".into())
}

fn publish(
    root: &Path,
    texts: &[String; 3],
    written: &mut Vec<&'static str>,
    mut before: impl FnMut(usize),
) -> io::Result<()> {
    let events = root.join("events");
    let paths = PATHS.map(|path| root.join(path));
    let mut created = Vec::new();
    let mut guards = Vec::new();
    let mut owned: Vec<(usize, FileId)> = vec![];
    let intact = |i: usize, id: FileId| {
        let path = &paths[i];
        regular(path)
            && file_id(path).ok() == Some(id)
            && fs::read(path).is_ok_and(|bytes| bytes == texts[i].as_bytes())
    };
    let unchanged = |guards: &[(&Path, same_file::Handle)]| {
        guards.iter().all(|(p, h)| {
            !p.is_symlink() && same_file::Handle::from_path(p).is_ok_and(|current| current == *h)
        })
    };
    let result = (|| {
        for dir in [root, events.as_path()] {
            if !exists(dir)? {
                fs::create_dir(dir)?;
                created.push(dir);
            }
            if dir.is_symlink() || !dir.is_dir() {
                return Err(io::Error::other("Destination directory changed"));
            }
            guards.push((dir, same_file::Handle::from_path(dir)?));
        }
        let mut staged = Vec::new();
        for i in ORDER {
            staged.push((
                i,
                Prepared::new(&paths[i], None, texts[i].as_bytes(), ".opentp-init-")?,
            ));
        }
        for (i, mut file) in staged {
            before(i);
            if !unchanged(&guards) || owned.iter().any(|&(i, id)| !intact(i, id)) {
                return Err(io::Error::other(
                    "Destination changed during initialization",
                ));
            }
            check_names(root)?;
            for path in &paths[..=i] {
                if exists(path)? {
                    return Err(io::Error::other(
                        "A destination appeared during initialization",
                    ));
                }
            }
            let expected = if i == 2 { file.temporary() } else { &paths[2] };
            for item in fs::read_dir(&events)? {
                if item?.path() != expected {
                    return Err(io::Error::other(
                        "Events directory changed during initialization",
                    ));
                }
            }
            let id = file_id(file.temporary())?;
            file.commit()?;
            owned.push((i, id));
        }
        Ok(())
    })();
    if result.is_err() && unchanged(&guards) {
        for &(i, id) in owned.iter().rev() {
            if intact(i, id) {
                let _ = fs::remove_file(&paths[i]);
            }
        }
        drop(guards);
        for dir in created.into_iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
    for (i, id) in owned {
        if result.is_ok() || file_id(&paths[i]).ok() == Some(id) {
            written.push(PATHS[i]);
        }
    }
    result
}

pub(super) fn run(o: &Options, log: Log) -> Result<u8, String> {
    let root = files::absolute(&o.root);
    if !root.is_symlink()
        && ((root.exists() && !root.is_dir())
            || (!root.exists() && !root.parent().is_some_and(Path::is_dir)))
    {
        return Err("init needs a directory or a new leaf under an existing directory".into());
    }
    let (texts, mut plan) = scaffold(&root, &o.init)?;
    let mut result = ResultSet {
        files: PATHS
            .into_iter()
            .map(|path| File {
                path,
                action: "create",
                text: None,
            })
            .collect(),
        errors: vec![],
        warnings: vec![],
        written: false,
        written_files: vec![],
    };
    if let Err(e) = inspect(&root, &texts, &mut plan, &mut result.files) {
        if !result.files.iter().any(|f| f.action == "conflict") {
            for file in &mut result.files {
                file.action = "conflict";
            }
        }
        result.errors.push(e);
    }
    for (file, text) in result.files.iter_mut().zip(&texts) {
        if file.action == "create" {
            file.text = Some(text);
        }
    }
    if result.errors.is_empty() && !o.dry_run && result.files.iter().any(|f| f.action == "create") {
        match publish(&root, &texts, &mut result.written_files, |_| {}) {
            Ok(()) => result.written = true,
            Err(e) => result.errors.push(format!("Cannot initialize plan. {e}")),
        }
    }
    if o.json {
        report(&result)?;
    } else {
        let mut out = format!(
            "{} (targets {})\n",
            root.display(),
            o.init.targets.join(", ")
        );
        for file in &result.files {
            out.push_str(&format!("  {}  {}\n", file.action, file.path));
        }
        stdout(&out)?;
        for error in &result.errors {
            log.error(error);
        }
        if !result.errors.is_empty() && !result.written_files.is_empty() {
            log.error(format!(
                "Files remaining after failure: {}",
                result.written_files.join(", ")
            ));
        } else if o.dry_run {
            log.info("Dry run. No files written.");
        }
    }
    Ok(u8::from(!result.errors.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_conflicts_preserve_other_writers_and_roll_back_only_owned_bytes() {
        for stop in ORDER {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("new");
            let mut written = vec![];
            let texts = ["root", "tools", ""].map(str::to_owned);
            let result = publish(&root, &texts, &mut written, |i| {
                if i == stop {
                    fs::write(root.join(PATHS[i]), "concurrent").unwrap();
                }
            });
            assert!(result.is_err());
            assert!(written.is_empty());
            for (i, path) in PATHS.iter().enumerate() {
                assert_eq!(
                    fs::read_to_string(root.join(path)).ok().as_deref(),
                    (i == stop).then_some("concurrent")
                );
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut written = vec![];
        let result = publish(
            root,
            &["root", "tools", ""].map(str::to_owned),
            &mut written,
            |i| {
                if i == 0 {
                    fs::write(root.join(PATHS[1]), "user edit").unwrap();
                }
            },
        );
        assert!(result.is_err());
        assert_eq!(written, vec![PATHS[1]]);
        assert_eq!(
            fs::read_to_string(root.join(PATHS[1])).unwrap(),
            "user edit"
        );
        assert!(!root.join(PATHS[0]).exists());
        assert!(!root.join(PATHS[2]).exists());
    }
}
