//! Visit explicit plan roots first, then inspect other YAML files for templates.
//! Resolve a file reached by multiple symlinks once and keep its preferred name.
use super::report::{Finding, Findings};
use crate::{
    config::{
        TOOL_FILES,
        files::{self, absolute, slash},
    },
    model::text,
    parser::{self, Document, Node},
    transforms::template::Taxonomy,
};
use regex::Regex;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub fn rel(root: &Path, path: &Path) -> String {
    slash(&files::relative(root, path))
}

#[derive(Debug)]
pub struct File {
    pub abs: PathBuf,
    pub real: PathBuf,
    pub rel: String,
    pub source: String,
    pub doc: Document,
    pub kind: &'static str,
}
impl File {
    pub fn parse(abs: PathBuf, rel: String, source: String) -> Result<Self, Finding> {
        let doc = parser::source(&source).map_err(|e| Finding::new(&rel, "", e))?;
        let kind = match (doc.value.get("event"), doc.value.get("dict")) {
            (Some(_), None) => "event",
            (None, Some(_)) => "dictionary",
            _ => "other",
        };
        let real = fs::canonicalize(&abs).unwrap_or_else(|_| abs.clone());
        Ok(Self {
            abs,
            real,
            rel,
            source,
            doc,
            kind,
        })
    }
    pub fn read(abs: PathBuf, rel: String) -> Result<Self, Finding> {
        let source = fs::read_to_string(&abs).map_err(|e| Finding::new(&rel, "", e.to_string()))?;
        Self::parse(abs, rel, source)
    }
    pub fn data(&self) -> &Value {
        &self.doc.value
    }
    pub fn version(&self) -> &str {
        text(&self.doc.value["opentp"])
    }
    pub fn root(&self) -> &Node {
        self.doc
            .root
            .as_ref()
            .expect("only mapping documents can be migrated")
    }
    pub fn error(&self, path: &str, msg: impl Into<String>) -> Finding {
        Finding::new(&self.rel, path, msg)
    }
}
#[derive(Default)]
pub struct Scan {
    pub docs: Vec<File>,
    pub errors: Vec<Finding>,
    pub warnings: Vec<Finding>,
    pub excluded: Vec<(String, &'static str)>,
}
struct Candidate {
    abs: PathBuf,
    rel: String,
    link: bool,
    in_plan: bool,
}
fn skip(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules"
}
fn yaml(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("yaml") || s.eq_ignore_ascii_case("yml"))
}
pub fn inside(dir: Option<&Path>, file: &Path) -> bool {
    dir.is_some_and(|d| file != d && file.starts_with(d))
}
pub fn scan(
    root: &Path,
    config: &File,
    settings: &Path,
    events: Option<&Path>,
    dictionaries: Option<&Path>,
    strict: bool,
) -> Scan {
    static OLD_HEADER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)^\u{FEFF}?opentp:[ \t]*["']?2026-01["']?[ \t]*(?:#.*)?\r?$"#).unwrap()
    });
    let mut result = Scan::default();
    let mut findings = Findings::default();
    let template = text(&config.data()["spec"]["paths"]["events"]["template"]);
    let matcher = Taxonomy::new(config.data(), &Value::Null).template;
    if events.is_some() && matcher.as_ref().is_none_or(|m| m.variables.is_empty()) {
        result.errors.push(config.error(
            "spec.paths.events.template",
            "Cannot identify event files. Use a valid template with at least one {field} placeholder.",
        ));
        return result;
    }
    if strict {
        if events.is_some() && events == dictionaries {
            result.errors.push(config.error(
                "spec.paths.dictionaries.root",
                "Event and dictionary roots must be distinct",
            ));
        }
        for dir in [events, dictionaries].into_iter().flatten() {
            if !dir.starts_with(root) || linked(root, dir) {
                result.errors.push(config.error("spec.paths",format!("Root '{}' must be inside the plan and use ordinary directories. Work on a local copy.",rel(root,dir))));
            }
        }
        if !result.errors.is_empty() {
            return result;
        }
    }
    let dirs = [events, dictionaries]
        .into_iter()
        .flatten()
        .filter(|d| d.symlink_metadata().is_ok())
        .collect::<Vec<_>>();
    let settings = absolute(settings);
    let settings_real = fs::canonicalize(&settings).ok();
    let mut skipped = Vec::new();
    let mut links = vec![];
    let mut directories = vec![];
    let mut repeated = vec![];
    let mut visited = HashSet::new();
    let tool_files = TOOL_FILES.map(|name| root.join(name));
    let roots: HashSet<PathBuf> = dirs
        .iter()
        .filter_map(|d| fs::canonicalize(d).ok())
        .collect();
    let mut candidates: HashMap<PathBuf, Vec<Candidate>> = HashMap::new();
    for (start, in_plan) in dirs.iter().map(|&d| (d, true)).chain([(root, false)]) {
        let start = absolute(start);
        let real = fs::canonicalize(&start).unwrap_or_else(|_| start.clone());
        let mut stack = vec![(start, real)];
        while let Some((dir, real)) = stack.pop() {
            if !visited.insert(real.clone()) {
                continue;
            }
            let entries = match fs::read_dir(&dir).and_then(|r| r.collect::<Result<Vec<_>, _>>()) {
                Ok(entries) => entries,
                Err(err) => {
                    let name = rel(root, &dir);
                    let message = format!("Cannot read this directory ({err})");
                    if in_plan {
                        result.errors.push(Finding::new(&name, "", message))
                    } else {
                        findings.warn(
                            &name,
                            "",
                            format!(
                                "{message}: skipped; a 2026-01 file in it would not be migrated"
                            ),
                        )
                    }
                    continue;
                }
            };
            for entry in entries {
                let path = entry.path();
                if tool_files.contains(&path) || path == settings {
                    continue;
                }
                let name = entry.file_name();
                let ty = match entry.file_type() {
                    Ok(ty) => ty,
                    Err(e) => {
                        result
                            .errors
                            .push(Finding::new(&rel(root, &path), "", e.to_string()));
                        continue;
                    }
                };
                let link = ty.is_symlink();
                if strict && link {
                    let file = rel(root, &path);
                    let aliases_input = fs::canonicalize(&path).is_ok_and(|p| {
                        p == config.real
                            || settings_real.as_ref() == Some(&p)
                            || roots.iter().any(|r| p.starts_with(r) || r.starts_with(&p))
                    });
                    if aliases_input || in_plan && (path.is_dir() || yaml(&path)) {
                        result.errors.push(Finding::new(&file,"","A symbolic link can hide or redirect a plan file. Migrate a copy with ordinary files and directories."));
                    }
                    if yaml(&path) || path.is_dir() {
                        result.excluded.push((file, "link"));
                    }
                    continue;
                }
                let resolved = if link {
                    let real = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                    if roots.contains(&real) {
                        continue;
                    }
                    if path.is_dir() {
                        if !skip(&name.to_string_lossy()) {
                            directories.push(rel(root, &path))
                        }
                        continue;
                    }
                    if !yaml(&path) {
                        continue;
                    }
                    if !in_plan {
                        links.push(rel(root, &path));
                        continue;
                    }
                    real
                } else if ty.is_dir() {
                    if (strict && in_plan) || !skip(&name.to_string_lossy()) {
                        stack.push((path, real.join(&name)))
                    }
                    continue;
                } else if ty.is_file() && yaml(&path) {
                    real.join(&name)
                } else {
                    continue;
                };
                if strict && !in_plan {
                    result.excluded.push((rel(root, &path), "outsideRoots"));
                    continue;
                }
                candidates.entry(resolved).or_default().push(Candidate {
                    rel: rel(root, &path),
                    abs: path,
                    link,
                    in_plan,
                })
            }
        }
    }
    let mut kept = Vec::new();
    for (real, mut list) in candidates {
        // Classify before opening any candidate. A skipped symlink must protect
        // its destination even when another name for it would be migrated.
        let mut protected = Vec::new();
        list.retain(|candidate| {
            if let (Some(dir), Some(matcher)) = (events, &matcher)
                && inside(events, &candidate.abs)
                && (!inside(dictionaries, &candidate.abs) || strict && inside(dictionaries, dir))
                && matcher.extract(&rel(dir, &candidate.abs)).is_none()
            {
                protected.push(candidate.rel.clone());
                return false;
            }
            true
        });
        if !protected.is_empty() {
            protected.sort();
            if !list.is_empty() || real == config.real || settings_real.as_ref() == Some(&real) {
                result.errors.push(Finding::new(&protected[0], "", "A skipped event path shares its destination with a migration input. Separate the files before migrating."));
            }
            skipped.extend(protected);
            continue;
        }
        if strict && list.len() > 1 {
            for entry in list {
                result.errors.push(Finding::new(
                    &entry.rel,
                    "",
                    "Multiple inputs share a migration destination",
                ));
            }
            continue;
        }
        list.sort_by(|a, b| {
            b.in_plan
                .cmp(&a.in_plan)
                .then(a.link.cmp(&b.link))
                .then_with(|| a.rel.encode_utf16().cmp(b.rel.encode_utf16()))
        });
        let mut values = list.into_iter();
        let best = values.next().unwrap();
        for other in values.filter(|v| v.link) {
            repeated.push((other.rel, best.rel.clone()))
        }
        kept.push(best)
    }
    skipped.sort();
    for file in skipped {
        if strict {
            result.excluded.push((file.clone(), "unmatchedEventPath"));
        }
        findings.warn(&file, "", format!("Path does not match spec.paths.events.template {template:?}: skipped before parsing and migration"));
    }
    result.errors.sort_by(|a, b| a.file.cmp(&b.file));
    kept.sort_by(|a, b| a.rel.encode_utf16().cmp(b.rel.encode_utf16()));
    for candidate in kept {
        if strict && (linked(root, &candidate.abs) || multiple_links(&candidate.abs)) {
            result.errors.push(Finding::new(
                &candidate.rel,
                "",
                "A linked file cannot be migrated safely. Use an independent copy.",
            ));
            continue;
        }
        let text = match fs::read_to_string(&candidate.abs) {
            Ok(s) => s,
            Err(e) => {
                result
                    .errors
                    .push(Finding::new(&candidate.rel, "", e.to_string()));
                continue;
            }
        };
        let mandatory = candidate.in_plan || OLD_HEADER.is_match(&text);
        match File::parse(candidate.abs, candidate.rel, text) {
            Ok(file) if strict || file.data()["opentp"].is_string() => result.docs.push(file),
            Ok(_) => (),
            Err(problem) if mandatory => result.errors.push(problem),
            Err(problem) => findings.warn(
                &problem.file,
                "",
                format!(
                    "Cannot be loaded ({}): skipped (not a plan file)",
                    problem.message
                ),
            ),
        }
    }
    links.sort();
    repeated.sort();
    directories.sort();
    for link in links {
        findings.warn(
            &link,
            "",
            "Symbolic link: not followed or migrated (migrate the file it points to)",
        )
    }
    for (link, to) in repeated {
        findings.warn(
            &link,
            "",
            format!("Symbolic link to {to}: migrated as that file (the link stays)"),
        )
    }
    for link in directories {
        findings.warn(&link,"","Symbolic link to a directory: not followed or migrated (opentp validate does not read it either)")
    }
    result.warnings = findings.warnings;
    result
}
pub(super) fn linked(root: &Path, path: &Path) -> bool {
    !path.starts_with(root)
        || path
            .ancestors()
            .take_while(|p| *p != root)
            .any(|p| p.symlink_metadata().is_ok_and(|m| m.is_symlink()))
}

pub(super) fn multiple_links(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(path).is_ok_and(|m| m.nlink() > 1)
    }
    #[cfg(windows)]
    {
        match fs::File::open(path).and_then(winapi_util::file::information) {
            Ok(info) => info.number_of_links() > 1,
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        }
    }
}
