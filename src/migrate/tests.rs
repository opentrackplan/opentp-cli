use super::*;
use std::fs;

fn snapshot(root: &Path) -> HashMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, result: &mut HashMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let file = entry.unwrap().path();
            if file.is_dir() {
                walk(root, &file, result)
            } else if matches!(
                file.extension().and_then(|s| s.to_str()),
                Some("yml" | "yaml")
            ) {
                result.insert(rel(root, &file), fs::read(&file).unwrap());
            }
        }
    }
    let mut files = HashMap::new();
    walk(root, root, &mut files);
    files
}
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in snapshot(Path::new("tests/data/migrate-2026-01")) {
        let out = dir.path().join(name);
        fs::create_dir_all(out.parent().unwrap()).unwrap();
        fs::write(out, bytes).unwrap()
    }
    dir
}

#[test]
fn edit_failure_does_not_write() {
    let dir = fixture();
    let before = snapshot(dir.path());
    let cause = "Cannot read properties of null (reading 'items')";
    let result = migrate_with(
        dir.path(),
        None,
        Mode::Write,
        true,
        |file, _, _, _, _| {
            Err(Finding::internal(
                &file.rel,
                "Cannot read properties of null (reading 'items')",
            ))
        },
        |_| panic!("reached write phase"),
    );
    assert_eq!(result.exit_code, 1);
    assert_eq!(
        result.errors,
        [Finding::new(
            "dictionaries/data/application_id.yaml",
            "",
            format!(
                "Internal error ({cause}); nothing was written. Please report this with the original file"
            )
        )]
    );
    assert!(result.changed.is_empty() && result.created.is_empty());
    assert_eq!(before, snapshot(dir.path()));
}

#[test]
fn resume_between_groups() {
    let expected = snapshot(Path::new("tests/data/migrate-2026-01.expected"));
    assert_eq!(expected.len(), 9); // Eight changes and the untouched notes file.
    for written in [1, 3, 6, 7] {
        let dir = fixture();
        let root = dir.path();
        let out = migrate_with(
            root,
            None,
            Mode::Write,
            true,
            definitions::event,
            |changes| {
                assert_eq!(changes.len(), 8);
                assert_eq!(changes[6].rel, "opentp.cli.yaml");
                assert_eq!(changes[7].rel, "opentp.yaml");
                verify::write_with(changes, |i| {
                    if i == written {
                        Err(std::io::Error::other("simulated interruption"))
                    } else {
                        Ok(())
                    }
                })
            },
        );
        assert_eq!(out.exit_code, 1);
        assert!(
            fs::read_to_string(root.join("opentp.yaml"))
                .unwrap()
                .contains(PREV)
        );
        let out = migrate_reviewed(root, None, Mode::Write, true);
        assert_eq!(out.exit_code, 0, "{:?}", out.errors);
        assert_eq!(
            out.changed.len() + out.created.len(),
            if written == 7 { 1 } else { 8 }
        );
        assert!(out.manual.is_empty());
        let actual = snapshot(root);
        assert_eq!(actual.len(), expected.len());
        for (name, bytes) in &expected {
            assert!(
                actual.get(name) == Some(bytes),
                "unexpected {name} after interruption at {written}"
            );
        }
        assert!(migrate(root, None, Mode::Check).nothing_to_migrate);
    }
}
#[test]
fn concurrent_edit_aborts_all_writes() {
    let dir = fixture();
    let root = dir.path();
    let mut expected = snapshot(root);
    let result = migrate_with(
        root,
        None,
        Mode::Write,
        true,
        definitions::event,
        |changes| {
            let changed = changes.last().unwrap();
            fs::write(changed.path, b"concurrent edit").unwrap();
            expected.insert(changed.rel.into(), b"concurrent edit".to_vec());
            verify::write(changes)
        },
    );
    assert_eq!(result.exit_code, 1);
    assert!(result.errors[0].message.contains("changed since"));
    assert_eq!(snapshot(root), expected);
}
#[test]
fn rollback_preserves_edits_and_recovery_settings() {
    // Simulate a user edit to an already migrated event followed by a failed
    // settings commit. Both an injected write error and a new destination must
    // leave the competing content alone.
    for competing_settings in [false, true] {
        let dir = fixture();
        let root = dir.path();
        let expected = snapshot(Path::new("tests/data/migrate-2026-01.expected"));
        let mut before = snapshot(root);
        let result = migrate_with(
            root,
            None,
            Mode::Write,
            true,
            definitions::event,
            |changes| {
                let item = &changes[1];
                verify::write_with(changes, |i| {
                    if changes[i].settings {
                        fs::write(item.path, b"concurrent edit")?;
                        before.insert(item.rel.into(), b"concurrent edit".to_vec());
                        if competing_settings {
                            fs::write(changes[i].path, b"new settings")?;
                            before.insert(changes[i].rel.into(), b"new settings".to_vec());
                        } else {
                            return Err(std::io::Error::other("simulated write error"));
                        }
                    }
                    Ok(())
                })
            },
        );
        assert!(result.write_error);
        assert_eq!(result.exit_code, 1);
        assert_eq!(snapshot(root), before);
        let file = fs::read_dir(root)
            .unwrap()
            .filter_map(Result::ok)
            .find(|f| {
                f.file_name()
                    .to_string_lossy()
                    .starts_with(".opentp-migrate-settings-")
            })
            .unwrap();
        assert_eq!(fs::read(file.path()).unwrap(), expected["opentp.cli.yaml"]);
        assert!(result.errors[0].message.contains("could not restore"));
        assert!(
            result.errors[0]
                .message
                .contains(&file.file_name().to_string_lossy().to_string())
        );
    }
}

#[test]
fn read_only_files_fail_before_replacements() {
    let dir = fixture();
    let root = dir.path();
    let prior = snapshot(root);
    let path = root.join("opentp.yaml");
    let original = fs::metadata(&path).unwrap().permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    fs::set_permissions(&path, locked).unwrap();
    let result = migrate_reviewed(root, None, Mode::Write, true);
    fs::set_permissions(path, original).unwrap();
    assert_eq!(result.exit_code, 1);
    assert!(result.errors[0].message.contains("read-only"));
    assert_eq!(snapshot(root), prior);
}
#[test]
fn december_rolls_back_settings_and_events_after_late_failure() {
    for existing in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let event = root.join("event.yaml");
        let settings = root.join("opentp.cli.yaml");
        let config = root.join("opentp.yaml");
        for file in [&event, &config] {
            fs::write(file, "opentp: 2026-09\n").unwrap();
        }
        if existing {
            fs::write(&settings, "opentp: 2026-09\n# keep me\n").unwrap();
        }
        let before = snapshot(root);
        let read = |file: &Path| File::read(file.into(), rel(root, file)).unwrap();
        let e = read(&event);
        let s = existing.then(|| read(&settings));
        let c = read(&config);
        let next = "opentp: 2026-12\n";
        let edits = [
            Proposed::edit(&e, next.into()),
            Proposed {
                path: &settings,
                rel: "opentp.cli.yaml",
                original: s.as_ref(),
                text: next.into(),
                settings: true,
            },
            Proposed::edit(&c, next.into()),
        ];
        for position in 0..edits.len() {
            let failure = verify::write_checked(&edits, Some(root), |i| {
                if i == position {
                    Err(std::io::Error::other("simulated failure"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
            assert!(
                failure.message.contains("no migration changes were kept"),
                "{failure:?}"
            );
            assert_eq!(snapshot(root), before);
        }
        let failure = verify::write_checked(&edits, Some(root), |i| {
            if i == 2 {
                fs::write(&event, "# edited concurrently\n")?;
                return Err(std::io::Error::other("simulated failure"));
            }
            Ok(())
        })
        .unwrap_err();
        assert!(failure.message.contains("could not restore"), "{failure:?}");
        assert!(failure.message.contains("opentp.cli.yaml"), "{failure:?}");
        assert!(
            !failure.message.contains("already committed"),
            "{failure:?}"
        );
        assert_eq!(
            fs::read_to_string(&event).unwrap(),
            "# edited concurrently\n"
        );
        assert_eq!(fs::read_to_string(&settings).unwrap(), next);
        assert_eq!(fs::read(&config).unwrap(), before["opentp.yaml"]);
    }
}
