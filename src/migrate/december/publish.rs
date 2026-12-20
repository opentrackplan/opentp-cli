//! Stage each destination with its original permissions. Publication is a
//! sequence of checked renames. Retire only the reviewed dictionary inputs.
use super::{Finding, Item};
use crate::{
    migrate::scan,
    parser::write::{self, Prepared, file_id},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn safe(root: &Path, path: &Path) -> io::Result<()> {
    if root.is_symlink() || scan::linked(root, path) || scan::multiple_links(path) {
        return Err(io::Error::other("Unsafe or linked migration path"));
    }
    Ok(())
}
pub(super) fn check(root: &Path, item: &Item) -> io::Result<()> {
    safe(root, &item.from)?;
    safe(root, &item.to)?;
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
fn rollback(
    root: &Path,
    items: &[Item],
    retired: &[usize],
    published: &[write::FileId],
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
    for (item, id) in items.iter().zip(published).rev() {
        let restore = || {
            safe(root, &item.to)?;
            if file_id(&item.to)? != *id || fs::read(&item.to)? != item.after.as_bytes() {
                return Err(io::Error::other("Concurrent edit"));
            }
            if item.from == item.to
                && let Some(old) = &item.before
            {
                return write::checked(&item.to, Some(item.after.as_bytes()), old.as_bytes());
            }
            if item.from != item.to
                && item
                    .before
                    .as_ref()
                    .is_some_and(|s| fs::read(&item.from).ok().as_deref() != Some(s.as_bytes()))
            {
                return Err(io::Error::other("Keep the only remaining copy"));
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
    mut before: impl FnMut(usize) -> io::Result<()>,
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
        for item in items {
            failed = &item.destination;
            directory(
                root,
                item.to
                    .parent()
                    .ok_or_else(|| io::Error::other("Missing directory"))?,
                &mut created,
            )?;
            let previous = if item.from == item.to {
                item.before.as_deref().map(str::as_bytes)
            } else {
                None
            };
            let stage = Prepared::new(
                &item.to,
                previous,
                item.after.as_bytes(),
                ".opentp-december-",
            )?;
            if let Some(mode) = &item.permissions {
                fs::set_permissions(stage.temporary(), mode.clone())?
            }
            staged.push(stage)
        }
        for item in items {
            failed = &item.source;
            check(root, item)?
        }
        for (i, (item, mut stage)) in items.iter().zip(staged).enumerate() {
            failed = &item.destination;
            before(i)?;
            check(root, item)?;
            let id = file_id(stage.temporary())?;
            stage.commit()?;
            published.push(id);
        }
        before(items.len())?;
        for (item, id) in items.iter().zip(&published) {
            failed = &item.destination;
            safe(root, &item.to)?;
            if file_id(&item.to)? != *id || fs::read(&item.to)? != item.after.as_bytes() {
                return Err(io::Error::other(
                    "Published file changed before verification",
                ));
            }
        }
        for (i, item) in items.iter().enumerate().filter(|(_, t)| t.from != t.to) {
            failed = &item.source;
            safe(root, &item.from)?;
            if Some(file_id(&item.from)?) != item.identity
                || fs::read(&item.from)? != item.before.as_ref().unwrap().as_bytes()
            {
                return Err(io::Error::other("Source changed before retirement"));
            }
            fs::remove_file(&item.from)?;
            retired.push(i);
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
