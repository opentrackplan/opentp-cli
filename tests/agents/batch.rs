use super::*;

#[test]
fn replacements_only_compare_final_participants() {
    for version in PROFILES {
        let dir = fixture(version);
        let root = dir.path();
        let events = root.join("events/cart");
        fs::create_dir(&events).unwrap();
        for (key, value) in [
            ("added", "add"),
            ("removed", "remove"),
            ("viewed", "view"),
            ("other", "retained"),
        ] {
            fs::write(
                events.join(format!("{key}.yaml")),
                event(version, key, value),
            )
            .unwrap();
        }
        let preview = |values: &[&str], code| {
            let input = ["added", "removed", "viewed"]
                .into_iter()
                .zip(values)
                .map(|(key, value)| event(version, key, value))
                .collect::<Vec<_>>()
                .join("---\n");
            fs::write(root.join("batch.yaml"), input).unwrap();
            report(
                root,
                &["import", "batch.yaml", "--dry-run", "--force"],
                code,
            )
        };
        let swap = preview(&["remove", "add"], 0);
        assert_eq!(swap["warnings"], json!([]));
        fs::write(
            root.join("opentp.cli.yaml"),
            format!(
                "{}checks: {{ severity: {{ overlap: error }} }}\n",
                SETTINGS.replace("2026-11", version)
            ),
        )
        .unwrap();
        preview(&["remove", "view", "add"], 0);
        for case in [["add", "add"], ["retained", "remove"]] {
            assert_eq!(preview(&case, 1)["errors"].as_array().unwrap().len(), 1);
        }
        assert_eq!(
            fs::read_to_string(events.join("added.yaml")).unwrap(),
            event(version, "added", "add")
        );
        preview(&["remove", "add"], 0);
        assert_eq!(
            report(root, &["import", "batch.yaml", "--force"], 0)["written"],
            true
        );
        assert_eq!(report(root, &["validate"], 0)["warnings"], json!([]));
    }
}

#[test]
fn guarded_import_binds_exact_inputs_and_path_decisions() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let config = ROOT.replace(
        "  events:\n    taxonomy:",
        "    dictionaries: { root: /dictionaries }\n  events:\n    taxonomy:",
    );
    fs::write(root.join("opentp.yaml"), &config).unwrap();
    fs::create_dir(root.join("dictionaries")).unwrap();
    let dictionary = "opentp: 2026-11\ndict: { type: string, values: [red, blue] }\n";
    fs::write(root.join("dictionaries/colors.yaml"), dictionary).unwrap();
    let batch = format!(
        "\u{feff}# original\r\n{}---\r\n{}",
        event("2026-11", "added", "add").replace('\n', "\r\n"),
        event("2026-11", "removed", "remove")
    );
    fs::write(root.join("batch.yaml"), &batch).unwrap();
    let preview = || report(root, &["import", "batch.yaml", "--dry-run"], 0);
    let first = preview();
    let id = first["previewId"].as_str().unwrap();
    assert_eq!(first["events"][0]["line"], 1);
    assert_eq!(first["events"][1]["line"], 10);
    assert_eq!(first["writtenFiles"], json!([]));
    let args = ["import", "batch.yaml", "--expect-preview", id];
    let stale = |cmd: &[&str]| {
        let result = report(root, cmd, 1);
        assert_eq!(result["failure"]["code"], "stale_preview", "{result}");
        assert_eq!(result["written"], false);
        assert_eq!(result["writtenFiles"], json!([]));
        assert!(result["previewId"].is_null());
        assert!(!root.join("events/cart/added.yaml").exists());
    };
    for (name, data) in [
        ("opentp.yaml", config.replace("Shop", "Sale")),
        ("opentp.yaml", "broken: [".into()),
        ("opentp.cli.yaml", format!("{SETTINGS}# review\n")),
        ("dictionaries/colors.yaml", dictionary.replace("red", "tan")),
        ("events/unmatched.yml", "extra: true\n".into()),
        ("batch.yaml", batch.replace('\r', "")),
        (
            "batch.yaml",
            batch.trim_start_matches('\u{feff}').to_owned(),
        ),
        ("batch.yaml", batch.replace("cart::added", "cart::removed")),
    ] {
        let path = root.join(name);
        let saved = fs::read(&path).ok();
        fs::write(&path, data).unwrap();
        stale(&args);
        fs::remove_file(&path).unwrap();
        if saved.is_some() {
            stale(&args);
        }
        if let Some(bytes) = saved {
            fs::write(&path, bytes).unwrap();
        }
        assert_eq!(preview(), first, "{name}");
    }
    fs::write(root.join("other.yaml"), SETTINGS).unwrap();
    stale(&[args.as_slice(), &["--force"]].concat());
    stale(&[args.as_slice(), &["--cli-config", "other.yaml"]].concat());
    let other = tempfile::tempdir().unwrap();
    for dir in ["events", "dictionaries"] {
        fs::create_dir(other.path().join(dir)).unwrap();
    }
    for name in [
        "opentp.yaml",
        "opentp.cli.yaml",
        "batch.yaml",
        "dictionaries/colors.yaml",
    ] {
        fs::copy(root.join(name), other.path().join(name)).unwrap();
    }
    assert_eq!(
        report(other.path(), &args, 1)["failure"]["code"],
        "stale_preview"
    );
    run(root, &[args.as_slice(), &["--dry-run"]].concat(), 2);
    run(root, &["import", "batch.yaml", "--expect-preview", "a"], 2);
    fs::write(root.join("README.md"), "unrelated").unwrap();
    assert_eq!(preview(), first);
    let written = report(root, &args, 0);
    assert_eq!(
        written["writtenFiles"],
        json!(["events/cart/added.yaml", "events/cart/removed.yaml"])
    );
    assert_eq!(written["events"], first["events"]);
    assert_eq!(
        fs::read_to_string(root.join("events/cart/added.yaml")).unwrap(),
        first["events"][0]["text"]
    );
    assert_eq!(report(root, &args, 1)["failure"]["code"], "stale_preview");
    assert_eq!(
        report(root, &["import", "batch.yaml", "--dry-run"], 1)["writtenFiles"],
        json!([])
    );
}

#[test]
fn reviewed_replacement_rejects_preserved_timestamps_and_lost_inputs() {
    let dir = fixture("2026-11");
    let root = dir.path();
    fs::create_dir(root.join("events/cart")).unwrap();
    let file = root.join("events/cart/added.yaml");
    let original = event("2026-11", "added", "old");
    let other = event("2026-11", "removed", "remove");
    let retained = root.join("events/cart/removed.yaml");
    fs::write(&file, &original).unwrap();
    fs::write(&retained, &other).unwrap();
    fs::write(root.join("batch.yaml"), event("2026-11", "added", "new")).unwrap();
    let first = report(root, &["import", "batch.yaml", "--dry-run", "--force"], 0);
    let id = first["previewId"].as_str().unwrap();
    let args = ["import", "batch.yaml", "--force", "--expect-preview", id];
    let modified = file.metadata().unwrap().modified().unwrap();
    let updated = original.replace("old", "alt");
    fs::write(&file, &updated).unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(report(root, &args, 1)["failure"]["code"], "stale_preview");
    assert_eq!(fs::read_to_string(&file).unwrap(), updated);
    fs::write(&file, &original).unwrap();
    fs::remove_file(&retained).unwrap();
    assert_eq!(report(root, &args, 1)["failure"]["code"], "stale_preview");
    fs::write(&retained, &other).unwrap();
    assert_eq!(
        report(root, &["import", "batch.yaml", "--expect-preview", id], 1)["failure"]["code"],
        "stale_preview"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    assert_eq!(
        report(root, &args, 0)["writtenFiles"],
        json!(["events/cart/added.yaml"])
    );
}

#[test]
fn preview_import_and_cli_agree_without_writing_or_returning_raw_yaml() {
    for version in PROFILES {
        let dir = fixture(version);
        let root = dir.path();
        let data = format!(
            "# private review note\r\n{}---\n{}",
            event(version, "added", "add"),
            event(version, "viewed", "view")
        );
        fs::write(root.join("batch.yaml"), &data).unwrap();
        let (store, g) = start(root);
        let mut server = opentp::mcp::Server::new(store, g);
        let before = tree(root);
        let args = json!({"yaml":data});
        let preview = tool(&mut server, "preview_import", args.clone());
        let local = report(root, &["import", "batch.yaml", "--dry-run"], 0);
        assert!(preview["previewId"].is_string(), "{preview}");
        for key in [
            "documents",
            "previewId",
            "errors",
            "warnings",
            "skippedChecks",
        ] {
            assert_eq!(preview[key], local[key]);
        }
        assert_eq!(preview["eventCount"], 2);
        for n in 0..2 {
            for field in ["line", "document", "file", "key", "replaces"] {
                assert_eq!(preview["events"][n][field], local["events"][n][field]);
            }
            assert_eq!(preview["events"][n]["action"], "create");
            assert!(preview["events"][n].get("text").is_none());
        }
        assert!(!preview.to_string().contains("private review note"));
        for bad in [
            json!({"path":"batch.yaml"}),
            json!({"yaml":data,"output":"secret"}),
            json!({"yaml":data,"allowReplacements":"true"}),
            json!({"yaml":"x".repeat(1_000_001)}),
        ] {
            let error = request(
                &mut server,
                "tools/call",
                json!({"name":"preview_import","arguments":bad}),
            );
            assert_eq!(error["result"]["isError"], true);
        }
        let bad = tool(
            &mut server,
            "preview_import",
            json!({"yaml":format!("{data}---\nbroken: [")}),
        );
        assert_eq!(bad["errorCount"], 1);
        assert_eq!(bad["errors"][0]["document"], 3);
        assert_eq!(bad["localValid"], false);
        assert!(bad["previewId"].is_null());
        assert_eq!(tree(root), before);
        report(
            root,
            &[
                "import",
                "batch.yaml",
                "--expect-preview",
                preview["previewId"].as_str().unwrap(),
            ],
            0,
        );
        let before = tree(root);
        assert_eq!(tool(&mut server, "preview_import", args)["errorCount"], 2);
        let replace = tool(
            &mut server,
            "preview_import",
            json!({"yaml":data,"allowReplacements":true}),
        );
        assert_eq!(replace["events"][0]["action"], "replace");
        assert_eq!(
            replace["previewId"],
            report(root, &["import", "batch.yaml", "--dry-run", "--force"], 0)["previewId"]
        );
        assert_eq!(tree(root), before);
        let app = tempfile::tempdir().unwrap();
        fs::write(
            app.path().join("opentp.cli.yaml"),
            format!("opentp: {version}\nplan: {}\n", json!(root)),
        )
        .unwrap();
        let (mut store, g) = start(app.path());
        assert!(
            store
                .current()
                .unwrap()
                .call(g, "preview_import", &json!({"yaml":data}))
                .unwrap_err()
                .contains("source plan")
        );
    }
}

#[test]
fn overlap_severity_matches_an_independently_written_final_tree() {
    for version in PROFILES {
        let dir = fixture(version);
        let root = dir.path();
        let expected = fixture(version);
        let expected = expected.path();
        for base in [root, expected] {
            fs::create_dir(base.join("events/cart")).unwrap();
            for (id, value) in [("one", "first"), ("two", "second"), ("other", "retained")] {
                fs::write(
                    base.join(format!("events/cart/{id}.yaml")),
                    event(version, id, value),
                )
                .unwrap();
            }
        }
        for severity in ["off", "warning", "error"] {
            let config = format!(
                "{}checks: {{ severity: {{ overlap: {severity} }} }}\n",
                SETTINGS.replace("2026-11", version)
            );
            for base in [root, expected] {
                fs::write(base.join("opentp.cli.yaml"), &config).unwrap();
            }
            for (a, b, collision) in [
                ("second", "first", false),
                ("retained", "first", true),
                ("shared", "shared", true),
            ] {
                let mut batch = String::new();
                for (id, value) in [("one", a), ("two", b)] {
                    let doc = event(version, id, value);
                    fs::write(expected.join(format!("events/cart/{id}.yaml")), &doc).unwrap();
                    if !batch.is_empty() {
                        batch.push_str("---\n");
                    }
                    batch.push_str(&doc);
                }
                fs::write(root.join("batch.yaml"), batch).unwrap();
                let before = tree(root);
                let status = i32::from(collision && severity == "error");
                let loaded = report(expected, &["validate", "--offline"], status);
                let preview = report(
                    root,
                    &["import", "batch.yaml", "--force", "--dry-run"],
                    status,
                );
                for (name, level) in [("warnings", "warning"), ("errors", "error")] {
                    let count = usize::from(collision && severity == level);
                    assert_eq!(loaded[name].as_array().unwrap().len(), count, "{loaded}");
                    assert_eq!(preview[name].as_array().unwrap().len(), count, "{preview}");
                }
                assert_eq!(tree(root), before);
            }
        }
    }
}

#[test]
fn replacement_can_transfer_an_alias_but_cannot_share_it() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let named = |name: &str, alias: bool| {
        let doc = event("2026-11", name, name);
        if alias {
            doc.replace("  taxonomy:", "  aliases: [{key: former}]\n  taxonomy:")
        } else {
            doc
        }
    };
    fs::create_dir(root.join("events/cart")).unwrap();
    for name in ["one", "two"] {
        fs::write(
            root.join(format!("events/cart/{name}.yaml")),
            named(name, name == "one"),
        )
        .unwrap();
    }
    let preview = |status| {
        report(
            root,
            &["import", "batch.yaml", "--force", "--dry-run"],
            status,
        )
    };
    fs::write(root.join("batch.yaml"), named("two", true)).unwrap();
    assert!(preview(1)["errors"].to_string().contains("former"));
    let both = |keep| format!("{}---\n{}", named("one", keep), named("two", true));
    fs::write(root.join("batch.yaml"), both(true)).unwrap();
    assert!(preview(1)["errors"].to_string().contains("former"));
    fs::write(root.join("batch.yaml"), both(false)).unwrap();
    let reviewed = preview(0);
    let id = reviewed["previewId"].as_str().unwrap();
    report(
        root,
        &["import", "batch.yaml", "--expect-preview", id, "--force"],
        0,
    );
    let (mut store, g) = start(root);
    let owner = store
        .current()
        .unwrap()
        .call(g, "get_event", &json!({"key":"former"}))
        .unwrap();
    assert_eq!(owner["key"], "cart::two");
}

#[test]
fn inline_documents_reach_both_previews_and_guarded_writes() {
    for version in PROFILES {
        let dir = fixture(version);
        let root = dir.path();
        let inline = format!(
            "--- {{opentp: {version}, event: {{key: 'cart::added', taxonomy: {{}}, payload: {{schema: {{code: {{value: add}}}}}}}}}}"
        );
        let source = format!(
            "\u{feff}{inline}\r\n... # end of first\r\n--- # empty\r\n...\r\n--- # second\r\n{}",
            event(version, "removed", "remove")
        );
        fs::write(root.join("batch.yaml"), &source).unwrap();
        let before = tree(root);
        let (store, groups) = start(root);
        let mut server = opentp::mcp::Server::new(store, groups);
        let preview = tool(&mut server, "preview_import", json!({"yaml":source}));
        let local = report(root, &["import", "batch.yaml", "--dry-run"], 0);
        for result in [&preview, &local] {
            assert_eq!(result["documents"], 2, "{result}");
            for (i, key, line) in [(0, "cart::added", 1), (1, "cart::removed", 5)] {
                assert_eq!(result["events"][i]["key"], key);
                assert_eq!(result["events"][i]["line"], line);
            }
        }
        assert_eq!(preview["previewId"], local["previewId"]);
        assert_eq!(tree(root), before);
        let id = preview["previewId"].as_str().unwrap();
        let written = report(root, &["import", "batch.yaml", "--expect-preview", id], 0);
        assert_eq!(
            written["writtenFiles"],
            json!(["events/cart/added.yaml", "events/cart/removed.yaml"])
        );
        for (i, note) in ["# end of first", "# second"].iter().enumerate() {
            let entry = &local["events"][i];
            let bytes = fs::read_to_string(root.join(entry["file"].as_str().unwrap())).unwrap();
            assert_eq!(bytes, entry["text"]);
            assert!(bytes.contains(note));
        }
        assert_eq!(report(root, &["validate"], 0)["events"], 2);
    }
}

#[test]
fn invalid_inline_document_blocks_the_whole_batch() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let (store, groups) = start(root);
    let mut server = opentp::mcp::Server::new(store, groups);
    for bad in ["--- {broken: [", "--- {unrelated: true}", "--- false"] {
        let source = format!(
            "{}---\n# ignored\n{bad}\n",
            event("2026-11", "added", "add")
        );
        let line = source.lines().count();
        fs::write(root.join("batch.yaml"), &source).unwrap();
        let before = tree(root);
        let preview = tool(&mut server, "preview_import", json!({"yaml":source}));
        let local = report(root, &["import", "batch.yaml"], 1);
        for result in [&preview, &local] {
            assert_eq!(result["documents"], 2);
            assert_eq!(result["errors"][0]["document"], 2);
            assert_eq!(result["errors"][0]["line"], line);
            assert!(result["previewId"].is_null());
            assert_eq!(result["events"], json!([]));
        }
        assert_eq!(local["writtenFiles"], json!([]));
        assert_eq!(tree(root), before);
    }
}

#[test]
fn explicit_document_end_cannot_join_fragments_into_an_event() {
    let dir = fixture("2026-11");
    let root = dir.path();
    let fragments = event("2026-11", "added", "add").replacen("\nevent:", "\n...\nevent:", 1);
    fs::write(root.join("batch.yaml"), fragments).unwrap();
    let before = tree(root);
    let result = report(root, &["import", "batch.yaml"], 1);
    assert_eq!(result["documents"], 2);
    assert_eq!(result["errors"][0]["document"], 1);
    assert!(result["previewId"].is_null());
    assert_eq!(tree(root), before);

    // An indented marker in a block scalar remains part of the field.
    let stream = "note: |\n  --- {foo: bar}\n  ...\n...\n--- # empty\n...\n";
    let docs = opentp::import::split(stream);
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].text, "note: |\n  --- {foo: bar}\n  ...\n");
}
