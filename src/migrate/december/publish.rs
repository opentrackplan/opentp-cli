//! Stage each destination with its original permissions. Publication is a
//! sequence of checked renames. Retire only the reviewed dictionary inputs.
use super::{Finding, Item};
use crate::{
    migrate::scan,
    parser::write::{self, Prepared, file_id},
};
use std::{
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Step {
    Stage(usize),
    Publish(usize),
    Verify(usize),
    Retire(usize),
    Finish,
}

fn safe(root: &Path, path: &Path) -> io::Result<()> {
    let relative = path.strip_prefix(root).map_err(io::Error::other)?;
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || root.is_symlink()
        || scan::linked(root, path)
        || scan::multiple_links(path)
    {
        return Err(io::Error::other("Unsafe or linked migration path"));
    }
    Ok(())
}
fn source(root: &Path, item: &Item) -> io::Result<()> {
    safe(root, &item.from)?;
    if let Some(before) = &item.before {
        let mode = fs::metadata(&item.from)?.permissions();
        if mode.readonly()
            || Some(&mode) != item.permissions.as_ref()
            || Some(file_id(&item.from)?) != item.identity
            || fs::read(&item.from)? != before.as_bytes()
        {
            return Err(io::Error::other(
                "Source changed, is shared or is read-only",
            ));
        }
    }
    Ok(())
}
pub(super) fn check(root: &Path, item: &Item) -> io::Result<()> {
    source(root, item)?;
    safe(root, &item.to)?;
    if item.before.is_none() || item.from != item.to {
        match item.to.symlink_metadata() {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Destination already exists",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
struct Installed {
    id: write::FileId,
    permissions: fs::Permissions,
}
fn permissions_match(left: &fs::Permissions, right: &fs::Permissions) -> bool {
    // Windows clears temporary file attributes on persist. Only the read-only
    // bit is a permission in std::fs on that platform.
    #[cfg(windows)]
    {
        left.readonly() == right.readonly()
    }
    #[cfg(unix)]
    {
        left == right
    }
}
impl Installed {
    fn verify(&self, root: &Path, file: &Path, item: &Item) -> io::Result<()> {
        safe(root, file)?;
        if file_id(file)? != self.id
            || !permissions_match(&fs::metadata(file)?.permissions(), &self.permissions)
            || fs::read(file)? != item.after.as_bytes()
        {
            return Err(io::Error::other("File changed before verification"));
        }
        Ok(())
    }
}

fn rollback(
    root: &Path,
    items: &[Item],
    retired: &[usize],
    published: &[Installed],
) -> Vec<String> {
    let mut failed = vec![];
    for &i in retired.iter().rev() {
        let item = &items[i];
        let result = safe(root, &item.from).and_then(|_| {
            let mut stage = Prepared::new(
                &item.from,
                None,
                item.before.as_ref().unwrap().as_bytes(),
                ".opentp-restore-",
            )?;
            fs::set_permissions(stage.temporary(), item.permissions.clone().unwrap())?;
            stage.commit()
        });
        if result.is_err() {
            failed.push(item.source.clone())
        }
    }
    for (item, installed) in items.iter().zip(published).rev() {
        let restore = || {
            installed.verify(root, &item.to, item)?;
            if item.from == item.to
                && let Some(old) = &item.before
            {
                return write::checked(&item.to, Some(item.after.as_bytes()), old.as_bytes());
            }
            if item.from != item.to {
                safe(root, &item.from)?;
                if item
                    .before
                    .as_ref()
                    .is_some_and(|s| fs::read(&item.from).ok().as_deref() != Some(s.as_bytes()))
                {
                    return Err(io::Error::other("Keep the only remaining copy"));
                }
            }
            fs::remove_file(&item.to)
        };
        if restore().is_err() {
            failed.push(item.destination.clone())
        }
    }
    failed
}
fn directory(root: &Path, dir: &Path, created: &mut Vec<PathBuf>) -> io::Result<()> {
    let relative = dir.strip_prefix(root).map_err(io::Error::other)?;
    let mut current = root.to_owned();
    for component in relative.components() {
        current.push(component);
        if current.is_symlink() {
            return Err(io::Error::other("Linked destination directory"));
        }
        if !current.try_exists()? {
            fs::create_dir(&current)?;
            created.push(current.clone())
        }
    }
    Ok(())
}
pub(super) fn write(
    root: &Path,
    items: &[Item],
    mut before: impl FnMut(Step) -> io::Result<()>,
) -> Result<(), Finding> {
    let mut published = vec![];
    let mut retired = vec![];
    let mut created = vec![];
    let mut failed = "opentp.yaml";
    let result = (|| -> io::Result<()> {
        for item in items {
            failed = &item.source;
            check(root, item)?
        }
        let mut staged = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            failed = &item.destination;
            before(Step::Stage(i))?;
            check(root, item)?;
            directory(
                root,
                item.to
                    .parent()
                    .ok_or_else(|| io::Error::other("Missing directory"))?,
                &mut created,
            )?;
            // Close each staged file before moving to the next one. A large
            // plan must also work with the normal per-process file limit.
            let mut stage = tempfile::Builder::new()
                .prefix(".opentp-december-")
                .tempfile_in(item.to.parent().unwrap())?;
            stage.write_all(item.after.as_bytes())?;
            stage.flush()?;
            if let Some(mode) = &item.permissions {
                stage.as_file().set_permissions(mode.clone())?
            }
            let expected = Installed {
                id: file_id(stage.path())?,
                permissions: stage.as_file().metadata()?.permissions(),
            };
            staged.push((stage.into_temp_path(), expected))
        }
        for item in items {
            failed = &item.source;
            check(root, item)?
        }
        for (i, (item, (stage, expected))) in items.iter().zip(staged).enumerate() {
            failed = &item.destination;
            before(Step::Publish(i))?;
            expected.verify(root, &stage, item)?;
            check(root, item)?;
            if item.from == item.to && item.before.is_some() {
                stage.persist(&item.to).map_err(|e| e.error)?;
            } else {
                stage.persist_noclobber(&item.to).map_err(|e| e.error)?;
            }
            published.push(expected);
        }
        for (i, (item, installed)) in items.iter().zip(&published).enumerate() {
            failed = &item.destination;
            before(Step::Verify(i))?;
            installed.verify(root, &item.to, item)?;
        }
        for (i, item) in items.iter().enumerate().filter(|(_, t)| t.from != t.to) {
            failed = &item.source;
            before(Step::Retire(i))?;
            published[i].verify(root, &item.to, item)?;
            source(root, item)?;
            fs::remove_file(&item.from)?;
            retired.push(i);
        }
        failed = "opentp.yaml";
        before(Step::Finish)?;
        for (item, installed) in items.iter().zip(&published) {
            failed = &item.destination;
            installed.verify(root, &item.to, item)?;
            if item.from != item.to && item.from.try_exists()? {
                return Err(io::Error::other("A retired dictionary reappeared"));
            }
        }
        Ok(())
    })();
    if let Err(err) = result {
        let residual = rollback(root, items, &retired, &published);
        for dir in created.into_iter().rev() {
            if !scan::linked(root, &dir) {
                let _ = fs::remove_dir(dir);
            }
        }
        let recovery = if residual.is_empty() {
            "No published changes remain.".to_owned()
        } else {
            format!("Review residual files: {}", residual.join(", "))
        };
        return Err(Finding::new(
            failed,
            "",
            format!("Migration interrupted ({err}). {recovery}"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
