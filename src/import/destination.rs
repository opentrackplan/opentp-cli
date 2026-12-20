//! Use the identity of the nearest existing ancestor plus the still missing
//! suffix. This catches hard links and symlinked parents without a probe file.
use crate::{
    config::{self, files, plan::Plan},
    generators::select::contained,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
#[cfg(target_os = "macos")]
use unicode_normalization::UnicodeNormalization;

#[cfg(unix)]
type Identity = (u64, u64);
#[cfg(windows)]
type Identity = same_file::Handle;
#[cfg(unix)]
fn identity(path: &Path) -> io::Result<Identity> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(path)?;
    Ok((m.dev(), m.ino()))
}
#[cfg(windows)]
fn identity(path: &Path) -> io::Result<Identity> {
    same_file::Handle::from_path(path)
}

pub(super) fn case_insensitive(plan: &Plan) -> bool {
    let Some(file) = config::find(&plan.root) else {
        return false;
    };
    let upper = file.with_file_name(file.file_name().unwrap().to_ascii_uppercase());
    matches!((identity(&file),identity(&upper)),(Ok(left),Ok(right)) if left==right)
}

#[derive(Hash, PartialEq, Eq)]
pub(super) struct Id(Identity, String);
pub(super) struct Destination {
    pub id: Id,
    pub exists: bool,
    pub actual: PathBuf,
}
fn reserved(plan: &Plan, path: &Path, fold: bool) -> bool {
    let normalize = |p: &Path| {
        let p = files::absolute(p);
        let s = files::slash(&p);
        let s = if fold { s.to_lowercase() } else { s };
        #[cfg(target_os = "macos")]
        let s: String = s.nfc().collect();
        PathBuf::from(s)
    };
    let path = normalize(path);
    if config::TOOL_FILES
        .iter()
        .any(|name| normalize(&plan.root.join(name)) == path)
        || plan
            .settings_path
            .as_deref()
            .is_some_and(|p| normalize(p) == path)
    {
        return true;
    }
    let Some(other) = plan.dictionaries_dir() else {
        return false;
    };
    let events = normalize(&plan.events_dir());
    let other = normalize(&other);
    other.starts_with(events) && path.starts_with(other)
}

pub(super) fn locate(plan: &Plan, file: &str, fold: bool) -> Result<Destination, String> {
    contained(&plan.root, file)?;
    let dest = files::absolute(&plan.root.join(file));
    let protect_roots = plan.profile() != crate::Spec::September;
    let resources = if plan.profile() == crate::Spec::December {
        "types"
    } else {
        "dictionaries"
    };
    if protect_roots && reserved(plan, &dest, fold) {
        return Err(format!(
            "{file} is reserved for {resources} or project configuration"
        ));
    }
    let events = files::absolute(&plan.events_dir());
    let rel = dest
        .strip_prefix(&events)
        .map_err(|_| format!("'{file}' would leave the events root"))?;
    if events.exists() {
        contained(&events, &files::slash(rel))?
    }
    let mut existing = dest.as_path();
    let prefix = loop {
        match identity(existing) {
            Ok(id) => break id,
            Err(e) if e.kind() == io::ErrorKind::NotFound && existing.parent().is_some() => {
                existing = existing.parent().unwrap()
            }
            Err(e) => return Err(format!("Cannot inspect {file}: {e}")),
        }
    };
    let exists = existing == dest;
    if exists && !dest.is_file() {
        return Err(format!("{file} is not a regular file"));
    }
    if exists
        && (config::TOOL_FILES
            .iter()
            .any(|name| identity(&plan.root.join(name)).is_ok_and(|id| id == prefix))
            || (protect_roots
                && plan
                    .settings_path
                    .as_deref()
                    .is_some_and(|path| identity(path).is_ok_and(|id| id == prefix))))
    {
        return Err(format!("{file} is a project configuration file"));
    }
    let rest = dest.strip_prefix(existing).unwrap();
    let actual = fs::canonicalize(existing).map_err(|e| e.to_string())?;
    let actual = if exists { actual } else { actual.join(rest) };
    if protect_roots {
        let root = fs::canonicalize(&plan.root).map_err(|e| e.to_string())?;
        if let Ok(rel) = actual.strip_prefix(root)
            && reserved(plan, &plan.root.join(rel), fold)
        {
            return Err(format!(
                "{file} resolves to {resources} or project configuration"
            ));
        }
    }
    let suffix = files::slash(rest);
    let suffix = if fold { suffix.to_lowercase() } else { suffix };
    #[cfg(target_os = "macos")]
    let suffix = suffix.nfc().collect();
    Ok(Destination {
        id: Id(prefix, suffix),
        exists,
        actual,
    })
}
