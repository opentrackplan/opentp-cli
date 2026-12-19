use super::*;

#[test]
fn offline_and_mcp_report_only_applicable_skips() {
    for version in PROFILES {
        let dir = fixture(version);
        let root = dir.path();
        let data = event(version, "added", "add");
        fs::create_dir(root.join("events/cart")).unwrap();
        fs::write(root.join("events/cart/added.yaml"), &data).unwrap();
        let checks = ["proof","audit","disabled","unused"].map(|id| format!("    {id}:\n      webhook: {{ url: 'http://127.0.0.1:1/synthetic-secret', method: POST }}\n")).join("");
        fs::write(
            root.join("opentp.cli.yaml"),
            format!(
                "{}checks:\n  bindings:\n{checks}",
                SETTINGS.replace("2026-11", version)
            ),
        )
        .unwrap();
        let config = ROOT.replace("2026-11", version).replace(
            "code: { type: string }",
            "code: { type: string, checks: { proof: true, disabled: false, audit: true } }",
        );
        fs::write(root.join("opentp.yaml"), &config).unwrap();
        let expected = json!([{"id":"audit","reason":"webhook_offline"},{"id":"proof","reason":"webhook_offline"}]);
        let local = report(root, &["validate", "--offline"], 1);
        assert_eq!(local["success"], false, "{local}");
        let (mut store, g) = start(root);
        let s = store.current().unwrap();
        let check = s
            .call(
                g,
                "validate_plan",
                &json!({"files":["events/cart/added.yaml"]}),
            )
            .unwrap();
        assert_eq!(check["filesValid"], true);
        assert_eq!(check["valid"], false);
        let draft = s
            .call(
                g,
                "validate_event_draft",
                &json!({"path":"events/cart/added.yaml","yaml":data}),
            )
            .unwrap();
        assert_eq!(draft["valid"], false);
        assert!(draft["note"].as_str().unwrap().contains("audit"));
        for result in [local, check, draft] {
            assert_eq!(result["localValid"], true, "{result}");
            assert_eq!(result["complete"], false);
            assert_eq!(result["skippedChecks"], expected);
            assert!(!result.to_string().contains("synthetic-secret"));
        }
        run(
            root,
            &["generate", "json", "--offline", "-o", "out.json"],
            0,
        );
        run(
            root,
            &["generate", "json", "--offline", "-o", "out.json", "--check"],
            0,
        );
        for args in [
            ["validate", "--fix", "--offline"],
            ["fix", "--offline", "--json"],
            ["mcp", "--offline", "--verbose"],
        ] {
            run(root, &args, 2);
        }
        fs::write(root.join("events/bad.yaml"), "bad: true\n").unwrap();
        let problem = report(
            root,
            &["validate", "--offline", "--fail-on", "unmatchedEventPath"],
            1,
        );
        assert_eq!(problem["localValid"], false);
        assert_eq!(problem["skippedChecks"], expected);
        fs::write(root.join("opentp.yaml"), ROOT.replace("2026-11", version)).unwrap();
        let check = store
            .current()
            .unwrap()
            .call(g, "validate_plan", &json!({}))
            .unwrap();
        assert_eq!(check["complete"], true);
        assert_eq!(check["skippedChecks"], json!([]));
        assert_eq!(check["valid"], true);
    }
}

#[test]
fn offline_rejects_cold_pins_without_creating_a_cache() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("opentp.cli.yaml"),
        "opentp: 2026-11\nplan: git+file:///synthetic/unavailable#v1\n",
    )
    .unwrap();
    for args in [
        &["mcp"][..],
        &["validate", "--offline"],
        &["generate", "json", "--offline"],
    ] {
        let result = run(root, args, 2);
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("No verified local copy"),
            "{result:?}"
        );
        assert!(!root.join("test-cache").exists());
    }
}
