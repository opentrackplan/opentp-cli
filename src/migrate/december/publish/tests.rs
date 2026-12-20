use super::*;
use std::collections::BTreeMap;
use tempfile::tempdir;

fn item(root: &Path, source: &str, destination: &str, create: bool) -> Item {
    let from = root.join(source);
    let before = (!create).then(|| format!("old {source}\r\n"));
    if let Some(text) = &before {
        fs::create_dir_all(from.parent().unwrap()).unwrap();
        fs::write(&from, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&from, fs::Permissions::from_mode(0o640)).unwrap();
        }
    }
    Item {
        source: source.into(),
        destination: destination.into(),
        identity: file_id(&from).ok(),
        permissions: fs::metadata(&from).ok().map(|m| m.permissions()),
        from,
        to: root.join(destination),
        before,
        after: format!("new {source}\r\n"),
        kind: "test",
    }
}

fn batch(root: &Path) -> Vec<Item> {
    fs::write(root.join("keep.txt"), "unrelated").unwrap();
    vec![
        item(root, "dictionaries/a.yaml", "types/a.yaml", false),
        item(root, "dictionaries/sub/b.yml", "types/sub/b.yml", false),
        item(root, "opentp.cli.yaml", "opentp.cli.yaml", true),
        item(root, "events/login.yaml", "events/login.yaml", false),
        item(root, "opentp.yaml", "opentp.yaml", false),
    ]
}

#[derive(PartialEq, Eq, Debug)]
struct Entry {
    mode: fs::Permissions,
    bytes: Option<Vec<u8>>,
}
fn tree(root: &Path) -> BTreeMap<PathBuf, Entry> {
    let mut entries = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        let data = fs::symlink_metadata(&path).unwrap();
        assert!(!data.is_symlink());
        if data.is_dir() {
            entries.extend(tree(&path));
        }
        entries.insert(
            path.clone(),
            Entry {
                mode: data.permissions(),
                bytes: data.is_file().then(|| fs::read(path).unwrap()),
            },
        );
    }
    entries
}
fn interruption() -> io::Result<()> {
    Err(io::Error::other("injected interruption"))
}

#[test]
fn every_stage_publish_verify_and_retirement_recovers_bytes_permissions_and_topology() {
    let root = tempdir().unwrap();
    let items = batch(root.path());
    let mut steps = vec![];
    write(root.path(), &items, |step| {
        steps.push(step);
        Ok(())
    })
    .unwrap();
    assert_eq!(steps.len(), items.len() * 3 + 3);
    for entry in &items {
        assert_eq!(fs::read(&entry.to).unwrap(), entry.after.as_bytes());
        if let Some(mode) = &entry.permissions {
            assert_eq!(fs::metadata(&entry.to).unwrap().permissions(), *mode);
        }
        if entry.from != entry.to {
            assert!(!entry.from.exists())
        }
    }
    for fault in steps {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let items = batch(root);
        let old = tree(root);
        let finding = write(root, &items, |s| {
            if s == fault { interruption() } else { Ok(()) }
        })
        .unwrap_err();
        assert!(
            finding.message.contains("injected interruption")
                && finding.message.contains("No published changes remain"),
            "{fault:?}: {finding:?}"
        );
        assert_eq!(tree(root), old, "{fault:?}");
    }
}

#[cfg(windows)]
#[test]
fn windows_sharing_violation_at_the_last_rename_rolls_back_the_previous_files() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempdir().unwrap();
    let root = dir.path();
    let items = batch(root);
    let old = tree(root);
    let mut lock = None;
    let mut progress = Vec::new();
    let error = write(root, &items, |step| {
        progress.push(step);
        if step == Step::Publish(4) {
            // A reader allows other readers, but refuses FILE_SHARE_DELETE.
            lock = Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(&items[4].to)?,
            );
        }
        Ok(())
    })
    .unwrap_err();
    assert!(lock.is_some());
    assert_eq!(progress.last(), Some(&Step::Publish(4)));
    assert!(
        error.message.contains("No published changes remain"),
        "{error:?}"
    );
    drop(lock);
    assert_eq!(tree(root), old);
}

#[test]
fn space_exhaustion_during_staging_does_not_leave_partial_outputs() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let items = batch(root);
    let old = tree(root);
    let error = write(root, &items, |step| {
        if step == Step::Stage(4) {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    })
    .unwrap_err();
    assert!(
        error.message.contains("No published changes remain"),
        "{error:?}"
    );
    assert_eq!(tree(root), old);
}

#[test]
fn a_plan_without_dictionaries_also_checks_for_concurrent_edits_at_finish() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let items = vec![
        item(root, "events/login.yaml", "events/login.yaml", false),
        item(root, "opentp.yaml", "opentp.yaml", false),
    ];
    let error = write(root, &items, |step| {
        if step == Step::Finish {
            fs::write(&items[0].to, "new draft")?;
        }
        Ok(())
    })
    .unwrap_err();
    assert!(
        error
            .message
            .contains("Review residual files: events/login.yaml"),
        "{error:?}"
    );
    assert_eq!(fs::read(&items[0].to).unwrap(), b"new draft");
    assert_eq!(fs::read_to_string(&items[1].to).ok(), items[1].before);
}

#[test]
fn an_edit_before_commit_cannot_be_authorized_by_equal_bytes_or_the_same_path() {
    for replace in [false, true] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let items = batch(root);
        let last = &items[4];
        let rename = root.join("saved.yaml");
        let finding = write(root, &items, |s| {
            if s == Step::Publish(4) {
                if replace {
                    fs::rename(&last.from, &rename)?;
                    fs::copy(&rename, &last.from)?;
                } else {
                    fs::write(&last.from, "human")?;
                }
            }
            Ok(())
        })
        .unwrap_err();
        assert!(finding.message.contains("Source changed"), "{finding:?}");
        assert_eq!(
            fs::read_to_string(&last.from).unwrap(),
            if replace {
                last.before.as_deref().unwrap()
            } else {
                "human"
            }
        );
        assert!(!root.join("types").exists());
        assert!(!items[2].to.exists());
    }
}

#[test]
fn concurrent_destination_creation_and_edits_are_never_overwritten() {
    for step in [
        Step::Publish(1),
        Step::Verify(1),
        Step::Retire(1),
        Step::Finish,
    ] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let items = batch(root);
        let finding = write(root, &items, |s| {
            if s == step {
                fs::write(&items[1].to, "human")?
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(fs::read(&items[1].to).unwrap(), b"human");
        if step != Step::Publish(1) {
            assert!(
                finding
                    .message
                    .contains("Review residual files: types/sub/b.yml"),
                "{step:?}: {finding:?}"
            );
        }
        assert!(!items[0].to.exists());
        for item in &items {
            assert_eq!(fs::read_to_string(&item.from).ok(), item.before);
        }
    }
}

#[test]
fn retirement_does_not_discard_a_concurrent_source_or_the_last_reviewed_copy() {
    for step in [Step::Retire(0), Step::Retire(1), Step::Finish] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let items = batch(root);
        let i = usize::from(step == Step::Retire(1));
        let finding = write(root, &items, |s| {
            if s == step {
                fs::write(&items[i].from, "human update")?
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(fs::read(&items[i].from).unwrap(), b"human update");
        assert_eq!(fs::read(&items[i].to).unwrap(), items[i].after.as_bytes());
        assert!(
            finding.message.contains(&items[i].destination),
            "{finding:?}"
        );
        assert_eq!(fs::read_to_string(&items[4].from).ok(), items[4].before);
    }
}

#[test]
fn staged_bytes_and_links_are_checked_before_publication() {
    for hook in [0, 1, 2] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let items = batch(root);
        let previous = tree(root);
        let extra = root.join("runtime-link");
        let result = write(root, &items, |s| {
            if s == Step::Publish(1) {
                match hook {
                    0 => {
                        let path = fs::read_dir(root.join("types/sub"))?
                            .next()
                            .unwrap()?
                            .path();
                        fs::write(path, "corrupt")?;
                    }
                    1 => fs::hard_link(&items[1].from, &extra)?,
                    _ => {
                        fs::write(&extra, "private")?;
                        fs::hard_link(&extra, &items[1].to)?;
                    }
                }
            }
            Ok(())
        });
        assert!(result.is_err());
        if hook == 2 {
            assert_eq!(fs::read(&extra).unwrap(), b"private");
            fs::remove_file(&items[1].to).unwrap();
            fs::remove_dir(root.join("types/sub")).unwrap();
            fs::remove_dir(root.join("types")).unwrap();
        }
        if hook != 0 {
            fs::remove_file(extra).unwrap();
        }
        assert_eq!(tree(root), previous);
    }
}

#[cfg(unix)]
#[test]
fn linked_parents_permissions_and_traversal_fail_closed() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempdir().unwrap();
    let other = tempdir().unwrap();
    let root = dir.path();
    let mut items = batch(root);
    symlink(other.path(), root.join("types")).unwrap();
    assert!(write(root, &items, |_| Ok(())).is_err());
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    fs::remove_file(root.join("types")).unwrap();
    items[0].to = root.join("types/../other.yaml");
    assert!(write(root, &items, |_| Ok(())).is_err());
    items[0].to = root.join("types/a.yaml");
    let result = write(root, &items, |s| {
        if s == Step::Retire(0) {
            fs::set_permissions(&items[0].from, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(
        fs::metadata(&items[0].from).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!items[0].to.exists());
}

#[test]
#[ignore = "B7 manual rollback measurement on large temporary plans"]
fn benchmark_december_rollback() {
    for size in [100, 1000, 10_000] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let mut items = batch(root);
        for index in 0..size {
            let path = format!("events/e{index}.yaml");
            items.push(item(root, &path, &path, false));
        }
        let count = items.len();
        items.swap(4, count - 1);
        let original = tree(root);
        let start = std::time::Instant::now();
        let mut rollback = None;
        let finding = write(root, &items, |s| {
            if s == Step::Finish {
                rollback = Some(std::time::Instant::now());
                return interruption();
            }
            Ok(())
        })
        .unwrap_err();
        let end = std::time::Instant::now();
        let reverse = rollback.unwrap();
        assert!(finding.message.contains("No published changes remain"));
        assert_eq!(tree(root), original);
        println!(
            "B7 files={count} publish_ms={} rollback_ms={} verified=true",
            (reverse - start).as_millis(),
            (end - reverse).as_millis()
        );
    }
}
