use super::*;

#[test]
fn init_previews_empty_and_populated_checkouts_without_guessing_an_identity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = root.join("my plan");
    let args = [
        "init",
        "--root",
        "my plan",
        "--target",
        "web",
        "--target",
        "ios",
        "--title",
        "Shop: 'go' #1",
        "--event-field",
        "hit.name",
    ];
    let preview = report(root, &[args.as_slice(), &["--dry-run"]].concat(), 0);
    assert!(!project.exists());
    assert_eq!(preview["writtenFiles"], json!([]));
    let created = report(root, &args, 0);
    assert_eq!(created["files"], preview["files"]);
    assert_eq!(created["written"], true);
    assert_eq!(
        created["writtenFiles"],
        json!(["events/.gitkeep", "opentp.cli.yaml", "opentp.yaml"])
    );
    for f in created["files"].as_array().unwrap() {
        assert_eq!(f["action"], "create");
        let text = fs::read_to_string(project.join(f["path"].as_str().unwrap())).unwrap();
        assert_eq!(text, f["text"]);
    }
    let empty = report(&project, &["validate", "--offline"], 0);
    assert_eq!(empty["events"], 0);
    assert_eq!(empty["complete"], true);
    let unchanged = report(root, &args, 0);
    assert_eq!(unchanged["written"], false);
    assert!(
        unchanged["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["action"] == "unchanged" && f.get("text").is_none())
    );
    let (mut store, _) = start(&project);
    let p = &store.current().unwrap().plan;
    assert!(p.settings.get("cli").is_none());
    assert_eq!(p.settings["opentp"], "2026-12");
    assert_eq!(p.settings["keygen"]["template"], "{area}::{event}");
    assert_eq!(p.config["info"]["title"], "Shop: 'go' #1");
    assert_eq!(p.config["info"]["version"], "1");
    assert_eq!(
        p.spec()["events"]["payload"]["targets"]["all"],
        json!(["web", "ios"])
    );
    assert_eq!(
        p.spec()["targets"]["all"]["schema"]["hit.name"]["policy"],
        "fixed"
    );
    let source = event("2026-12", "added", "add").replace("code:", "hit.name:");
    fs::write(project.join("batch.yaml"), source).unwrap();
    report(&project, &["import", "batch.yaml"], 0);
    fs::remove_file(project.join("events/.gitkeep")).unwrap();
    let before = tree(&project);
    assert_eq!(report(root, &args, 0)["writtenFiles"], json!([]));
    assert_eq!(tree(&project), before);
    assert_eq!(report(&project, &["validate"], 0)["events"], 1);
    let plain = tempfile::tempdir().unwrap();
    let root = plain.path();
    fs::write(root.join("app.txt"), "app").unwrap();
    fs::create_dir(root.join("events")).unwrap();
    let text = run(root, &["init", "--target", "web"], 0);
    let output = String::from_utf8(text.stdout).unwrap();
    assert!(
        output.contains("targets web") && output.contains("events/.gitkeep"),
        "{output}"
    );
    let (mut store, _) = start(root);
    let p = &store.current().unwrap().plan;
    assert_eq!(p.config["info"]["title"], "Tracking plan");
    assert!(p.spec().get("targets").is_none());
    assert_eq!(fs::read_to_string(root.join("app.txt")).unwrap(), "app");
}

#[test]
fn init_conflicts_and_unusable_options_leave_all_files_alone() {
    for name in [
        "opentp.yml",
        "Opentp.yaml",
        "opentp.cli.yml",
        "events/old.yaml",
        "events/.gitkeep",
        "events",
        "opentp.yaml",
        "opentp.cli.yaml",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if name.starts_with("events/") {
            fs::create_dir(root.join("events")).unwrap();
        }
        let bytes = match name {
            "opentp.yaml" => "opentp: 2026-01\n",
            "opentp.cli.yaml" => "opentp: 2026-11\nplan: ../other\n",
            "events/.gitkeep" => "",
            _ => "unrelated\n",
        };
        fs::write(root.join(name), bytes).unwrap();
        let before = tree(root);
        for extra in [vec![], vec!["--dry-run"]] {
            let result = report(
                root,
                &[&["init", "--target", "web"][..], &extra].concat(),
                1,
            );
            assert!(!result["errors"].as_array().unwrap().is_empty());
            assert_eq!(result["writtenFiles"], json!([]));
            assert_eq!(tree(root), before);
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    run(root, &["init"], 2);
    for value in [
        "all",
        "schema",
        "   ",
        "web:",
        "1::x",
        "web\nextra",
        "web\r",
        "a\u{2028}b",
    ] {
        run(root, &["init", "--target", value], 2);
    }
    let args = ["init", "--target", "web"];
    for invalid in [
        &["--force"][..],
        &["--target", "web"],
        &["--cli-config", "file"],
        &["--title", "x\nx"],
        &["--title", "a", "--title", "b"],
        &["--event-field", "\t"],
        &["--root", "missing/child"],
    ] {
        run(root, &[args.as_slice(), invalid].concat(), 2);
    }
    assert!(tree(root).is_empty());
    report(root, &args, 0);
    let before = tree(root);
    report(root, &["init", "--target", "android"], 1);
    assert_eq!(tree(root), before);
    fs::hard_link(root.join("opentp.yaml"), root.join("linked")).unwrap();
    let before = tree(root);
    report(root, &args, 1);
    assert_eq!(tree(root), before);
}

#[cfg(unix)]
#[test]
fn init_rejects_links_and_dangling_links() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("elsewhere")).unwrap();
    symlink("elsewhere", root.join("events")).unwrap();
    symlink("missing", root.join("opentp.yaml")).unwrap();
    let before = tree(root);
    report(root, &["init", "--target", "web"], 1);
    report(root, &["init", "--target", "web", "--root", "events"], 1);
    assert_eq!(tree(root), before);
    fs::remove_file(root.join("events")).unwrap();
    let before = tree(root);
    report(root, &["init", "--target", "web"], 1);
    assert_eq!(tree(root), before);
    let args = ["init", "--target", "web", "--root", "elsewhere"];
    report(root, &args, 0);
    symlink("../..", root.join("elsewhere/events/link")).unwrap();
    let before = tree(root);
    report(root, &args, 1);
    assert_eq!(tree(root), before);
}

#[test]
fn init_never_replaces_a_previous_or_custom_cli_range() {
    for pin in [">=0.16 <0.17", ">=0.16.1 <0.19", opentp::VERSION] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let args = ["init", "--target", "web"];
        report(root, &args, 0);
        let path = root.join("opentp.cli.yaml");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# yaml-language-server: $schema="));
        fs::write(&path, format!("{text}cli: \"{pin}\"\n")).unwrap();
        let before = tree(root);
        for mode in [vec!["init", "--target", "web", "--dry-run"], args.to_vec()] {
            let conflict = report(root, &mode, 1);
            assert_eq!(conflict["written"], false);
            assert!(conflict.to_string().contains("CLI range"));
            assert_eq!(tree(root), before);
        }
        let result = run(
            root,
            &["validate", "--offline", "--json"],
            if pin.ends_with("<0.17") { 2 } else { 0 },
        );
        if pin.ends_with("<0.17") {
            assert!(String::from_utf8_lossy(&result.stderr).contains(pin));
        }
        assert_eq!(tree(root), before);
    }
}

#[test]
fn site_respects_profile_and_preflights_every_output() {
    for version in PROFILES {
        let dir = fixture(version);
        let root = dir.path();
        let file = root.join("opentp.cli.yaml");
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file,format!("{text}generate:\n  run:\n    - {{generator: json, output: out/plan.json}}\n    - {{generator: site, output: out/index.html}}\n")).unwrap();
        let before = tree(root);
        let code = if cfg!(feature = "embed-ui") { 0 } else { 2 };
        let stdout = run(root, &["generate", "site", "--offline"], code);
        let all = run(root, &["generate", "--offline"], code);
        if cfg!(feature = "embed-ui") {
            assert_eq!(
                stdout.stdout,
                fs::read(root.join("out/index.html")).unwrap()
            );
            let html = String::from_utf8(stdout.stdout).unwrap();
            assert!(html.contains(&format!("\"spec\":\"{version}\"")));
            assert!(html.contains("\"events\":[]"));
            run(root, &["generate", "--check", "--offline"], 0);
        } else {
            for result in [stdout, all] {
                assert!(String::from_utf8_lossy(&result.stderr).contains("--features embed-ui"));
            }
            assert_eq!(tree(root), before);
        }
    }
}
