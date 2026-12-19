use super::{TOOL_FILES, file_version, read};
use crate::{
    diagnostics::{Issue, supplement},
    model::{Dictionaries, text},
    validation::{
        document::Walk,
        schema::{self, File},
    },
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
};

pub fn slash(p: &Path) -> String {
    p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
}
pub fn quoted(p: &Path) -> String {
    serde_json::to_string(&p.to_string_lossy()).expect("path string")
}
pub fn join(root: &Path, rel: &str) -> PathBuf {
    clean(&root.join(rel.trim_start_matches('/')))
}
pub fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => (),
            Component::ParentDir if out.file_name().is_some_and(|s| s != "..") => {
                out.pop();
            }
            Component::ParentDir if out.has_root() => (),
            _ => out.push(c),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".")
    }
    out
}
pub fn absolute(path: &Path) -> PathBuf {
    clean(&std::path::absolute(path).unwrap_or_else(|_| path.to_owned()))
}
pub fn scan(dir: &Path, plan_root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    scan_except(dir, plan_root, &Exclusions::default())
}

/// In the November profile a subtree belongs to its closest declared root.
/// The selected CLI file can live inside either tree.
#[derive(Default)]
pub(super) struct Exclusions {
    subtree: Option<PathBuf>,
    settings: Option<PathBuf>,
}

impl Exclusions {
    pub(super) fn new(dir: &Path, other: Option<&Path>, settings: Option<&Path>) -> Self {
        Self {
            subtree: other.map(absolute).filter(|p| p.starts_with(absolute(dir))),
            settings: settings.map(absolute),
        }
    }

    fn skip(&self, file: &Path) -> bool {
        if self.settings.is_none() && self.subtree.is_none() {
            return false;
        }
        let full;
        let file = if file.is_absolute() {
            file
        } else {
            full = absolute(file);
            &full
        };
        self.settings.as_deref() == Some(file) || self.subtree.as_deref() == Some(file)
    }
}

pub(super) fn scan_except(
    dir: &Path,
    plan_root: &Path,
    excluded: &Exclusions,
) -> Result<Vec<(String, PathBuf)>, String> {
    let mut files = vec![];
    if !dir.try_exists().map_err(|e| e.to_string())? {
        return Ok(files);
    }
    let skip = TOOL_FILES.map(|f| absolute(&plan_root.join(f)));
    // Node's readdir visited siblings in name order. Rust's read_dir order
    // depends on the filesystem, which would shuffle validation diagnostics.
    let open = |p: &Path| {
        let mut entries = fs::read_dir(p)
            .and_then(|items| items.collect::<Result<Vec<_>, _>>())
            .map_err(|e| format!("Cannot read {}: {e}", p.display()))?;
        entries.sort_by_cached_key(fs::DirEntry::file_name);
        Ok::<_, String>(entries.into_iter())
    };
    let mut stack = vec![open(dir)?];
    while let Some(dir_entries) = stack.last_mut() {
        let Some(entry) = dir_entries.next() else {
            stack.pop();
            continue;
        };
        let file = entry.path();
        if excluded.skip(&file) {
            continue;
        }
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            stack.push(open(&file)?);
            continue;
        }
        if file
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("yaml") || s.eq_ignore_ascii_case("yml"))
            && !(file
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| TOOL_FILES.contains(&s))
                && skip.contains(&absolute(&file)))
        {
            files.push((
                slash(file.strip_prefix(dir).map_err(|e| e.to_string())?),
                file,
            ));
        }
    }
    Ok(files)
}

pub fn dictionaries(
    dir: &Path,
    root: &Path,
    pinned: bool,
) -> Result<(Dictionaries, Vec<Issue>), String> {
    dictionaries_with(
        dir,
        root,
        pinned,
        &mut read,
        crate::Spec::September,
        &mut HashMap::new(),
        &Exclusions::default(),
    )
}
pub(super) fn dictionaries_with(
    dir: &Path,
    root: &Path,
    pinned: bool,
    read: &mut super::plan::Reader,
    spec: crate::Spec,
    types: &mut HashMap<String, String>,
    excluded: &Exclusions,
) -> Result<(Dictionaries, Vec<Issue>), String> {
    let mut issues = vec![];
    let mut dicts = Dictionaries::new();
    let mut seen = HashMap::new();
    let mut files = scan_except(dir, root, excluded)?;
    files.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
    for (rel, file) in files {
        let key = rel.rsplit_once('.').unwrap().0.to_owned();
        let label = format!("dictionaries/{rel}");
        if let Some(first) = seen.get(&key) {
            issues.push(
                Issue::new(
                    "",
                    format!("Both {first} and {rel} exist; keep one ({first} is used)"),
                )
                .for_dictionary(&label),
            );
            continue;
        }
        seen.insert(key.clone(), rel);
        let doc = match read(&file) {
            Ok(d) => d,
            Err(msg) => {
                issues.push(Issue::new("", msg).for_dictionary(&label));
                continue;
            }
        };
        let v = &doc.value;
        if !v.is_object() {
            issues.push(
                Issue::new("", "Expected a mapping with 'opentp' and 'dict'")
                    .for_dictionary(&label),
            );
            continue;
        }
        let mut current = Walk::new(&doc, false).issues;
        match text(&v["opentp"]) {
            "" => current.push(Issue::new("opentp", "Missing required field: opentp")),
            version if version == spec.version() => (),
            version => current.push(Issue::new(
                "opentp",
                file_version(version, pinned, spec.version()),
            )),
        }
        let values = &v["dict"]["values"];
        if let Some(arr) = values.as_array() {
            let mut first = HashSet::new();
            let mut duplicates = indexmap::IndexSet::new();
            for item in arr {
                if !first.insert(item) {
                    duplicates.insert(crate::model::numbers::literal(item));
                }
            }
            if !duplicates.is_empty() {
                current.push(Issue::new(
                    "dict.values",
                    format!(
                        "Duplicate values are not allowed: {}",
                        duplicates.into_iter().collect::<Vec<_>>().join(", ")
                    ),
                ))
            }
            supplement(&mut current, schema::issues_in(spec, File::Dict, v));
            types.insert(key.clone(), text(&v["dict"]["type"]).to_owned());
            dicts.insert(key, arr.clone());
        } else {
            current.push(Issue::new(
                "dict.values",
                if values.is_null()
                    || values == ""
                    || values == false
                    || values.as_f64() == Some(0.)
                {
                    "Missing required field: dict.values"
                } else {
                    "dict.values must be an array"
                },
            ));
        }
        issues.extend(current.into_iter().map(|e| e.for_dictionary(&label)));
    }
    Ok((dicts, issues))
}

pub fn relative(from: &Path, to: &Path) -> PathBuf {
    let (a, b) = (absolute(from), absolute(to));
    let common = a
        .components()
        .zip(b.components())
        .take_while(|(l, r)| l == r)
        .count();
    if common == 0 {
        return b;
    }
    a.components()
        .skip(common)
        .map(|_| Path::new(".."))
        .chain(b.components().skip(common).map(|c| c.as_os_str().as_ref()))
        .collect()
}
