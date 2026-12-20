mod support;
use opentp::{
    model::{array, entries, text},
    parser,
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use support::*;

const ROOT: &str = "opentp.yaml";
const LOGIN: &str = "events/auth/login.yaml";
const PARTNER: &str = "events/auth/partner.yaml";

fn edit(root: &Path, path: &str, change: impl FnOnce(&mut Value)) {
    let path = root.join(path);
    let mut doc = parser::parse(&fs::read_to_string(&path).unwrap())
        .unwrap()
        .value;
    change(&mut doc);
    fs::write(path, doc.to_string()).unwrap();
}
fn compare(base: &Path, head: &Path, args: &[&str], exit: i32) -> Value {
    let mut all = vec!["diff", "--json", "--base-dir", base.to_str().unwrap()];
    all.extend(args);
    run(head, &all, exit)
}
#[test]
fn shared_change_points_to_the_original_declaration_and_ci_is_opt_in() {
    let base = fixture("recognizedHits");
    let head = fixture("widenedHits");
    let (a, b) = (base.path(), head.path());
    let data = compare(a, b, &[], 0);
    let summary = &data["summary"];
    assert_eq!(summary["newKeyPairs"], 1);
    assert_eq!(summary["newVersionPairs"], 2);
    assert_eq!(summary["affectedShapes"], 2);
    assert_eq!(summary["changes"], 1);
    let change = &data["changes"][0];
    assert_eq!(
        change["afterSource"],
        json!({"file":LOGIN,"segments":["event","payload","v1","schema","method","enum"]})
    );
    assert_eq!(
        change["details"]["after"],
        json!(["email", "google", "partner"])
    );
    assert_eq!(change["kind"], "allowedValuesWidened");
    assert_eq!(change["affected"][0]["version"], "v1");
    assert_eq!(change["affected"][1]["version"], "v2");
    assert_eq!(
        data["newOverlaps"][0]["relation"]["example"],
        json!({"event_name":"login","method":"partner"})
    );
    assert!(!data.to_string().contains(a.to_str().unwrap()));
    compare(a, b, &["--fail-on", "breaking"], 0);
    compare(a, b, &["--fail-on", "new-overlap,breaking"], 1);
    compare(b, b, &["--fail-on", "new-overlap"], 0);
    compare(
        b,
        a,
        &["--fail-on", "breaking", "--fail-on", "new-overlap"],
        1,
    );
    edit(b, LOGIN, |v| {
        v["event"]["ignore"] = json!([{"path":"overlap","reason":"known"}])
    });
    assert_eq!(
        compare(a, b, &["--fail-on", "new-overlap"], 1)["summary"]["newVersionPairs"],
        2
    );
}
fn full() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let data: Value = serde_json::from_str(include_str!("compat/contracts.json")).unwrap();
    for (name, doc) in entries(&data["inputs"]) {
        if let Some(rel) = name.strip_prefix("examples/full/") {
            let path = dir.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text(doc).replace("2026-09", "2026-11")).unwrap();
        }
    }
    dir
}
#[test]
fn common_fields_expand_to_every_shape_and_catalog_entries_do_not() {
    let base = full();
    let a = base.path();
    let data = run(a, &["generate", "json"], 0);
    assert_eq!(array(&data["events"]).len(), 5);
    assert_eq!(
        array(&data["events"])
            .iter()
            .map(|e| entries(&e["payload"]).count())
            .sum::<usize>(),
        13
    );
    let first = &data["events"][0]["payload"];
    assert_eq!(first["web"]["version"], "1.1.0");
    assert!(first["web"]["fields"]["auth_method"].is_object());
    assert!(first["web"]["fields"]["screen_name"].is_object());
    assert!(first["web"]["fields"].get("device_model").is_none());
    assert!(first["ios"]["fields"]["device_model"].is_object());
    for (kind, num) in [("catalog", 0), ("common", 18), ("target", 3)] {
        let head = full();
        let b = head.path();
        edit(b, ROOT, |v| {
            let f = json!({"type":"string","required":true});
            match kind {
                "catalog" => v["spec"]["events"]["payload"]["schema"]["sample_tag"] = f,
                "common" => v["spec"]["targets"]["all"]["schema"]["sample_tag"] = f,
                _ => v["spec"]["events"]["payload"]["targets"]["all"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("tv")),
            };
        });
        let result = compare(
            a,
            b,
            &["--fail-on", "breaking"],
            i32::from(kind == "common"),
        );
        let summary = &result["summary"];
        assert_eq!(summary["affectedShapes"], num, "{kind} {result}");
        assert_eq!(summary["changes"], 1, "{kind} {result}");
        assert_eq!(result["changes"][0]["impactCount"], num);
        if kind == "target" {
            assert_eq!(summary["affectedEvents"], 2);
        }
        if kind == "common" {
            assert_eq!(
                array(&result["changes"][0]["affected"])
                    .iter()
                    .filter(|v| v["deprecated"] == true)
                    .count(),
                5
            );
        }
    }
}

#[test]
fn dictionary_pointers_and_rename_alignment() {
    let a = fixture("compatibleDictionary");
    let b = fixture("compatibleDictionary");
    edit(b.path(), "dict/codes.yaml", |v| {
        v["dict"]["values"] = json!([2, 1])
    });
    assert_eq!(compare(a.path(), b.path(), &[], 0)["summary"]["changes"], 0);
    edit(b.path(), "dict/codes.yaml", |v| {
        v["dict"]["values"] = json!([2])
    });
    let delta = compare(a.path(), b.path(), &["--fail-on", "breaking"], 1);
    assert_eq!(
        delta["changes"][0]["afterSource"]["file"],
        "dict/codes.yaml"
    );
    let a = fixture("widenedHits");
    let b = fixture("widenedHits");
    edit(b.path(), LOGIN, |v| {
        v["event"]["aliases"] = json!([{"key":"auth::login"}]);
        v["event"]["key"] = "auth::signin".into();
    });
    let r = compare(a.path(), b.path(), &["--fail-on", "new-overlap"], 0);
    assert_eq!(r["newOverlaps"], json!([]));
    assert!(
        array(&r["changes"])
            .iter()
            .any(|g| g["kind"] == "renamed" && g["category"] == "breaking")
    );
    edit(b.path(), LOGIN, |v| {
        v["event"]["payload"]["current"] = "v1".into()
    });
    let r = compare(a.path(), b.path(), &["--fail-on", "new-overlap"], 1);
    assert_eq!(r["newOverlaps"][0]["reason"], "newlyCurrent");
    assert_eq!(r["summary"]["newVersionPairs"], 1);
}
fn git(root: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "tag.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

#[test]
fn git_read_is_exact_local_and_preserves_index_worktree_and_other_plans() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path();
    git(repo, &["init", "-q"]);
    let p = repo.join("nested plan");
    for (name, value) in entries(&case("recognizedHits")["files"]) {
        let file = p.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, value.to_string()).unwrap();
    }
    fs::write(repo.join(ROOT), "unrelated: [").unwrap();
    git(repo, &["add", "--", "nested plan", ROOT]);
    git(repo, &["commit", "-qm", "Sample"]);
    git(repo, &["tag", "-a", "fixture", "-m", "Test tag"]);
    let hash = git(repo, &["rev-parse", "HEAD"]);
    let before = fs::read(repo.join(".git/index")).unwrap();
    assert_eq!(run(&p, &["diff", "--json"], 0)["summary"]["changes"], 0);
    assert_eq!(before, fs::read(repo.join(".git/index")).unwrap());
    edit(&p, LOGIN, |v| {
        *v = case("widenedHits")["files"][LOGIN].clone()
    });
    git(&p, &["add", "--", LOGIN]);
    edit(&p, ROOT, |v| {
        v["info"]["title"] = json!("| <script> \n## Title")
    });
    let old = fixture("recognizedHits");
    let from_dir = compare(old.path(), &p, &[], 0);
    let from_git = run(&p, &["diff", "--base", "fixture", "--json"], 0);
    assert_eq!(from_git["base"]["commit"], hash);
    for k in ["summary", "changes", "newOverlaps"] {
        assert_eq!(from_git[k], from_dir[k]);
    }
    let md = invoke(&p, &["diff", "--format", "markdown"], &[], 0).0;
    assert!(!md.contains("\n## Title"));
    assert!(md.contains("opentp overlap"));
    fs::remove_file(p.join(PARTNER)).unwrap();
    let mut v = case("recognizedHits")["files"][PARTNER].clone();
    v["event"]["key"] = json!("new");
    fs::write(p.join("events/auth/untracked.yaml"), v.to_string()).unwrap();
    let index = fs::read(repo.join(".git/index")).unwrap();
    let out = run(&p, &["diff", "--fail-on", "breaking", "--json"], 1);
    for kind in ["eventRemoved", "eventAdded"] {
        assert!(array(&out["changes"]).iter().any(|g| g["kind"] == kind));
    }
    for bad in ["missing", "--help", "HEAD:path"] {
        invoke(&p, &["diff", "--json", &format!("--base={bad}")], &[], 2);
    }
    assert_eq!(index, fs::read(repo.join(".git/index")).unwrap());
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), hash);
}
#[test]
fn invalid_inputs_are_never_reported_as_clean() {
    for side in ["Base", "Working"] {
        let a = fixture("baseline");
        let b = fixture("baseline");
        let p = if side == "Base" { a.path() } else { b.path() };
        fs::write(p.join("opentp.cli.yaml"), "opentp: 2026-11\ncli: '<0.13'\n").unwrap();
        let compare = || {
            invoke(
                b.path(),
                &["diff", "--base-dir", a.path().to_str().unwrap(), "--json"],
                &[],
                2,
            )
            .1
        };
        let err = compare();
        assert!(err.contains(side) && err.contains("<0.13"), "{err}");
        fs::write(p.join("opentp.cli.yaml"), "opentp: 2026-11\n").unwrap();
        fs::write(p.join(LOGIN), "bad: [").unwrap();
        assert!(compare().contains(side));
    }
}

#[test]
fn shared_references_keep_literal_source_segments_and_deduplicate_causes() {
    let a = fixture("baseline");
    let b = fixture("baseline");
    let version = "1.0 α";
    let name = "mode.with:dot";
    for dir in [&a, &b] {
        edit(dir.path(), ROOT, |v| {
            let payload = &mut v["spec"]["events"]["payload"];
            payload["targets"]["all"] = json!(["web", "ios"]);
            payload["schema"][name] = json!({"type":"string"});
        });
        edit(dir.path(), LOGIN, |v| {
            v["event"]["payload"] = json!({
                "web":{"current":"stable","stable":version,(version):{"schema":{"code":{"value":"login"},(name):{"enum":["a","b"]}}}},
                "ios":{"current":"v2","v2":{"$ref":"web::stable","schema":{}}}
            })
        });
    }
    edit(b.path(), LOGIN, |v| {
        v["event"]["payload"]["web"][version]["schema"][name]["enum"] = json!(["a"])
    });
    let delta = compare(a.path(), b.path(), &["--fail-on", "breaking"], 1);
    let change = &delta["changes"][0];
    assert_eq!(delta["summary"]["changes"], 1);
    assert_eq!(change["impactCount"], 2);
    assert_eq!(
        change["afterSource"]["segments"],
        json!(["event", "payload", "web", version, "schema", name, "enum"])
    );
    edit(b.path(), LOGIN, |v| {
        v["event"]["payload"]["web"]["recent"] = json!("stable")
    });
    let delta = compare(a.path(), b.path(), &[], 0);
    assert!(
        array(&delta["changes"])
            .iter()
            .any(|c| c["kind"] == "versionAliases")
    );
}

#[test]
fn changed_intersections_moves_checks_and_metadata_are_distinct_from_new_pairs() {
    let a = fixture("widenedHits");
    let b = fixture("widenedHits");
    let old = a.path();
    let new = b.path();
    edit(new, PARTNER, |v| {
        let method = &mut v["event"]["payload"]["schema"]["method"];
        *method = json!({"enum":["partner","email"],"required":true});
    });
    let changes = compare(old, new, &["--fail-on", "new-overlap"], 0);
    assert_eq!(changes["summary"]["changedIntersections"], 2);
    assert_eq!(changes["changedIntersections"][0]["reason"], "wider");
    assert_eq!(changes["newOverlaps"], json!([]));
    fs::create_dir_all(new.join("events/other")).unwrap();
    fs::rename(new.join(PARTNER), new.join("events/other/partner.yaml")).unwrap();
    edit(new, LOGIN, |v| {
        v["event"]["lifecycle"] = json!({"status":"deprecated","replacedBy":"auth::partner"});
        v["event"]["payload"]["v2"]["schema"]["session_id"]["pattern"] = json!("^id-");
        v["event"]["payload"]["v2"]["schema"]["session_id"]["checks"] = json!({"external":true});
    });
    let credentials = "SECRET_BINDING_STRING";
    let tool = json!({"opentp":"2026-11","checks":{"bindings":{"external":{"webhook":{"url":format!("https://example.invalid/{credentials}")}}}}});
    fs::write(new.join("opentp.cli.yaml"), tool.to_string()).unwrap();
    let changes = compare(old, new, &["--fail-on", "new-overlap"], 0);
    assert!(!changes.to_string().contains(credentials));
    for kind in ["taxonomy", "lifecycle", "fieldChanged", "checkDefinition"] {
        assert!(
            array(&changes["changes"]).iter().any(|c| c["kind"] == kind),
            "{kind} {changes}"
        );
    }
    assert!(
        array(&changes["changes"])
            .iter()
            .any(|c| c["details"]["keyword"] == "pattern" && c["category"] == "review")
    );
}

#[test]
fn destination_and_generated_parameter_changes_are_breaking_without_affecting_identity() {
    let a = fixture("recognizedHits");
    let b = fixture("recognizedHits");
    for (p, alias) in [(a.path(), "first"), (b.path(), "second")] {
        let settings = json!({"opentp":"2026-11","tracker":{"type":"snowplow","event":"iglu:com.acme/event/jsonschema/1-0-0","map":{"user_id":format!("event.{alias}")}}});
        fs::write(p.join("opentp.cli.yaml"), settings.to_string()).unwrap();
    }
    edit(b.path(), ROOT, |v| {
        v["spec"]["events"]["payload"]["schema"]["session_id"]["name"] = json!("sid")
    });
    let delta = compare(a.path(), b.path(), &["--fail-on", "breaking"], 1);
    assert_eq!(delta["summary"]["newKeyPairs"], 0);
    let changes = array(&delta["changes"]);
    assert!(changes.iter().any(|c| c["kind"] == "trackerPlacement"
        && c["category"] == "breaking"
        && c["afterSource"]["file"] == "opentp.cli.yaml"));
    assert!(
        changes
            .iter()
            .any(|c| c["details"]["keyword"] == "name" && c["effects"] == json!(["generatedApi"]))
    );
}

#[test]
fn cached_application_pins_need_a_verified_detached_head_and_never_fetch_on_miss() {
    let app = tempfile::tempdir().unwrap();
    let app = app.path();
    let cache = app.join("cache");
    let url = "https://invalid:DO_NOT_LEAK@example.invalid/plan.git";
    let pin = "ab".repeat(20);
    let dir = opentp::config::source::cache_dir(&cache, url, &pin);
    let settings =
        json!({"opentp":"2026-11","cli":">=0.12.2 <0.19","plan":format!("git+{url}#{pin}")});
    fs::write(app.join("opentp.cli.yaml"), settings.to_string()).unwrap();
    let go = |exit: i32| {
        let result = command(app)
            .env("OPENTP_CACHE_DIR", &cache)
            .env("PATH", "")
            .args(["overlap", "--json"])
            .output()
            .unwrap();
        let err = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(exit), "{err}");
        assert!(!err.contains("DO_NOT_LEAK"));
        if exit == 0 {
            assert_eq!(
                serde_json::from_slice::<Value>(&result.stdout).unwrap()["keyPairs"],
                0
            );
        } else {
            assert!(result.stdout.is_empty());
        }
        err
    };
    assert!(go(2).contains("No verified local copy"));
    assert!(!cache.exists());
    fs::create_dir_all(dir.join(".git/objects")).unwrap();
    for (name, value) in entries(&case("baseline")["files"]) {
        let file = dir.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, value.to_string()).unwrap();
    }
    fs::write(dir.join(".git/HEAD"), "01".repeat(20)).unwrap();
    assert!(go(2).contains("No verified local copy"));
    fs::write(dir.join(".git/HEAD"), pin).unwrap();
    go(0);
    fs::write(
        dir.join("opentp.cli.yaml"),
        "opentp: 2026-11\ncli: '<0.13'\n",
    )
    .unwrap();
    assert!(go(2).contains("<0.13"));
    fs::write(
        app.join("opentp.cli.yaml"),
        "opentp: 2026-11\nplan: missing\ncli: '<0.13'\n",
    )
    .unwrap();
    assert!(go(2).contains("<0.13"));
}

#[cfg(unix)]
#[test]
fn base_links_and_working_tree_links_are_not_followed() {
    let dir = fixture("baseline");
    let p = dir.path();
    let outside = fixture("baseline");
    git(p, &["init", "-q"]);
    let link = p.join("events/auth/outside.yaml");
    std::os::unix::fs::symlink(outside.path().join(LOGIN), &link).unwrap();
    git(p, &["add", "--", ROOT, LOGIN, "events/auth/outside.yaml"]);
    git(p, &["commit", "-qm", "Unsafe base"]);
    assert!(invoke(p, &["diff"], &[], 2).1.contains("Unsafe Git entry"));
    assert!(invoke(p, &["overlap"], &[], 2).1.contains("link"));
    assert!(link.is_symlink());
}

fn format_plan(version: &str, plan: &Path) {
    let source = if version == "2026-12" {
        "expected"
    } else {
        "before"
    };
    let folder = if version == "2026-12" {
        "types"
    } else {
        "dictionaries"
    };
    let prefix = Path::new("tests/data/december/migration").join(source);
    for file in [
        ROOT.to_owned(),
        "opentp.cli.yaml".to_owned(),
        "events/shop/login.yaml".to_owned(),
        "events/shop/signup.yaml".to_owned(),
        format!("{folder}/AuthMethod.yaml"),
        format!("{folder}/ApplicationId.yaml"),
    ] {
        let path = plan.join(&file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut data = fs::read_to_string(prefix.join(&file)).unwrap();
        if version == "2026-09" && file.starts_with("events/") {
            data = data.replace("event:\n", "event:\n  taxonomy: {}\n");
        }
        fs::write(path, data.replace("2026-11", version)).unwrap();
    }
}

#[test]
fn all_nine_profile_pairs_match_git_blobs_directories_and_diagnostic_coordinates() {
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path();
    git(dir, &["init", "-q"]);
    git(dir, &["config", "core.autocrlf", "false"]);
    let plan = dir.join("tracked");
    let versions = ["2026-09", "2026-11", "2026-12"];
    for base in versions {
        let old = tempfile::tempdir().unwrap();
        format_plan(base, old.path());
        format_plan(base, &plan);
        git(dir, &["add", "--", "tracked"]);
        git(dir, &["commit", "-qm", base]);
        let hash = git(dir, &["rev-parse", "HEAD"]);
        let index = fs::read(dir.join(".git/index")).unwrap();
        for head in versions {
            fs::remove_dir_all(&plan).unwrap();
            format_plan(head, &plan);
            let mut directory = compare(old.path(), &plan, &["--locations"], 0);
            let from_git = run(
                &plan,
                &["diff", "--base", &hash, "--json", "--locations"],
                0,
            );
            assert_eq!(from_git["base"]["commit"], hash);
            assert_eq!(from_git["base"]["opentp"], base);
            assert_eq!(from_git["head"]["opentp"], head);
            directory["base"]["commit"] = json!(hash);
            assert_eq!(from_git, directory, "{base} to {head}");
            assert!(array(&from_git["newOverlaps"]).is_empty());
            if base == head {
                assert_eq!(from_git["summary"]["changes"], 0);
            }
            assert_eq!(fs::read(dir.join(".git/index")).unwrap(), index);
        }
        fs::remove_dir_all(&plan).unwrap();
    }
}
