use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

const ROOT: &str = r#"opentp: 2026-01
info: { title: Migration, version: '1' }
spec:
  paths:
    events: { root: /events, template: '{area}/{name}.yaml' }
  events:
    taxonomy:
      area: {title: Area, type: string}
      name: {title: Name, type: string}
    payload:
      targets:
        all: [web, ios]
      schema:
        action: {type: string, required: true}
        method: {type: string, required: false}
"#;
const HEADER: &str = "opentp: 2026-01\nevent:\n  key: auth::login\n  taxonomy: {}\n  payload:\n";
const SIMPLE: &str = "    schema:\n      action: { value: login }\n";
const ACCEPT: &str = "--accept-required-values";

fn write(root: &Path, path: &str, data: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
fn plan(config: &str, payload: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "opentp.yaml", config);
    write(
        root.path(),
        "events/auth/login.yml",
        format!("{HEADER}{payload}"),
    );
    root
}
fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let key = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .to_string();
                files.insert(key, fs::read(path).unwrap());
            }
        }
    }
    files
}
fn invoke(root: &Path, args: &[&str], code: i32) -> (String, String) {
    let result = Command::new(env!("CARGO_BIN_EXE_opentp"))
        .current_dir(root)
        .env_remove("OPENTP_ROOT")
        .env_remove("OPENTP_LOG_LEVEL")
        .args(args)
        .output()
        .unwrap();
    let out = String::from_utf8(result.stdout).unwrap();
    let err = String::from_utf8(result.stderr).unwrap();
    assert_eq!(result.status.code(), Some(code), "{args:?}\n{out}\n{err}");
    (out, err)
}
fn migrate(root: &Path, args: &[&str], code: i32) -> Value {
    let (stdout, stderr) = invoke(root, &[&["migrate", "--json"][..], args].concat(), code);
    assert!(stderr.is_empty(), "{stderr}");
    serde_json::from_str(&stdout).unwrap()
}

#[test]
fn skipped_yaml_never_enters_discovery_analysis_or_edits() {
    let dir = plan(ROOT, SIMPLE);
    let root = dir.path();
    let ghost = format!(
        "{HEADER}{SIMPLE}      ghost_field:\n        type: integer\n        value: 7\n        x-opentp:\n          checks:\n            webhook: {{ url: bad, method: PATCH }}\n"
    );
    let path = "events/auth/archive/lost.yaml";
    write(root, path, &ghost);
    write(root, "events/broken.yml", b"\xff\xff");
    write(
        root,
        "events/auth/misplaced.YAML",
        "opentp: 2026-01\nevent: [",
    );
    let initial = snapshot(root);
    for (args, code) in [(&["--dry-run"][..], 0), (&["--check"][..], 1), (&[][..], 0)] {
        let doc = migrate(root, args, code);
        assert_eq!(doc["summary"]["changed"], 2);
        assert_eq!(doc["summary"]["created"], 0);
        assert_eq!(doc["summary"]["catalog"]["fields"], 0);
        assert_eq!(doc["manual"], json!([]));
        assert!(doc.get("presenceChanges").is_none());
        let skips = doc["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| {
                assert!(
                    w["message"]
                        .as_str()
                        .unwrap()
                        .contains("{area}/{name}.yaml")
                );
                w["file"].as_str().unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            skips,
            [path, "events/auth/misplaced.YAML", "events/broken.yml"]
        );
        if !args.is_empty() {
            assert_eq!(initial, snapshot(root));
        }
    }
    assert_eq!(fs::read_to_string(root.join(path)).unwrap(), ghost);
    assert_eq!(
        fs::read(root.join("events/broken.yml")).unwrap(),
        [255, 255]
    );
    assert!(
        !fs::read_to_string(root.join("opentp.yaml"))
            .unwrap()
            .contains("ghost_field")
    );
    assert!(!root.join("opentp.cli.yaml").exists());
    let after = snapshot(root);
    let repeat = migrate(root, &["--check"], 0);
    assert_eq!(repeat["summary"]["changed"], 0);
    assert_eq!(repeat["summary"]["warnings"], 3);
    assert_eq!(after, snapshot(root));
    let report: Value = serde_json::from_str(&invoke(root, &["validate", "--json"], 0).0).unwrap();
    assert_eq!(report["events"], 1);
    assert_eq!(report["warnings"].as_array().unwrap().len(), 3);
}

#[test]
fn preview_requires_consent_to_change_inherited_presence() {
    for pin in ["", ", valueRequired: true"] {
        let cfg = ROOT.replace("required: false", &format!("required: false{pin}"));
        let dir = plan(&cfg, &format!("{SIMPLE}      method: {{ value: email }}\n"));
        let root = dir.path();
        let initial = snapshot(root);
        let expected = json!([{"file":"events/auth/login.yml","path":"payload.schema.method","field":"method","targets":["web","ios"]}]);
        for (args, code) in [
            (&["--dry-run"][..], 0),
            (&["--check"][..], 1),
            (&[ACCEPT, "--dry-run"][..], 0),
            (&[][..], 1),
        ] {
            let d = migrate(root, args, code);
            assert_eq!(d["presenceChanges"], expected);
            assert_eq!(d["summary"]["written"], false);
            if args.is_empty() {
                assert!(d["errors"][0]["message"].as_str().unwrap().contains(ACCEPT));
            }
            assert_eq!(initial, snapshot(root));
        }
        let (out, err) = invoke(root, &["migrate"], 1);
        assert!(out.is_empty());
        assert!(err.contains("payload.schema.method (web, ios)") && err.contains(ACCEPT));
        assert_eq!(initial, snapshot(root));
        let applied = migrate(root, &[ACCEPT], 0);
        assert_eq!(applied["presenceChanges"], expected);
        assert_eq!(applied["summary"]["written"], true);
        assert_eq!(applied["manual"], json!([]));
        let after = snapshot(root);
        invoke(root, &["validate", "--json"], 0);
        let repeat = migrate(root, &[], 0);
        assert!(repeat.get("presenceChanges").is_none());
        assert_eq!(repeat["summary"]["written"], false);
        assert_eq!(after, snapshot(root));
    }
}

#[test]
fn all_versions_and_targets_include_inherited_and_local_constants() {
    let cfg=ROOT.replace("  events:\n    taxonomy:", "  targets:\n    ios:\n      schema:\n        method: {required: true}\n        mobile: {type: boolean, value: false}\n  events:\n    taxonomy:");
    let dir = plan(
        &cfg,
        r#"    current: stable
    stable: "2.0"
    "1.0":
      meta: {deprecated: {reason: Legacy}}
      schema:
        action: {value: login}
        method: {value: email}
        rank: {type: integer, value: 0, required: false}
    "2.0":
      $ref: "1.0"
      schema:
        rank: {required: true}
        codes: {type: array, items: {type: string}, value: []}
"#,
    );
    let root = dir.path();
    let original = snapshot(root);
    let d = migrate(root, &[], 1);
    assert_eq!(snapshot(root), original);
    let rows = d["presenceChanges"].as_array().unwrap();
    let got = rows
        .iter()
        .map(|r| json!([r["path"], r["targets"]]))
        .collect::<Vec<_>>();
    assert_eq!(
        got,
        json!([
            ["payload.1.0.schema.method", ["web"]],
            ["payload.1.0.schema.mobile", ["ios"]],
            ["payload.1.0.schema.rank", ["web", "ios"]],
            ["payload.2.0.schema.codes", ["web", "ios"]],
            ["payload.2.0.schema.method", ["web"]],
            ["payload.2.0.schema.mobile", ["ios"]]
        ])
        .as_array()
        .unwrap()
        .clone()
    );
    let accepted = migrate(root, &[ACCEPT], 0);
    assert_eq!(accepted["manual"], json!([]));
    invoke(root, &["validate", "--json"], 0);
}

#[test]
fn late_january_file_is_reviewed_without_reprocessing_current_events() {
    let dir = plan(&ROOT.replace("2026-01", "2026-09"), SIMPLE);
    let root = dir.path();
    let late = format!("{HEADER}{SIMPLE}      method: {{value: email}}\n");
    write(root, "events/auth/login.yml", &late);
    write(
        root,
        "events/auth/live.yaml",
        late.replace("2026-01", "2026-09")
            .replace("auth::login", "auth::live"),
    );
    write(root, "events/unmatched.yaml", &late);
    let initial = snapshot(root);
    let blocked = migrate(root, &[], 1);
    assert_eq!(
        blocked["presenceChanges"],
        json!([{"field":"method","path":"payload.schema.method","file":"events/auth/login.yml","targets":["web","ios"]}])
    );
    assert_eq!(blocked["summary"]["warnings"], 1);
    assert_eq!(snapshot(root), initial);
    let approved = migrate(root, &[ACCEPT], 0);
    assert_eq!(approved["summary"]["changed"], 1);
    assert_eq!(
        fs::read_to_string(root.join("events/unmatched.yaml")).unwrap(),
        late
    );
    assert_eq!(migrate(root, &[], 0)["summary"]["changed"], 0);
}

#[test]
fn nested_dictionaries_and_real_templates_keep_their_own_scope() {
    let cfg = ROOT.replace(
        "  events:\n    taxonomy:",
        "    dictionaries: { root: /events/dicts }\n  events:\n    taxonomy:",
    );
    let dir = plan(&cfg, SIMPLE);
    let root = dir.path();
    write(
        root,
        "events/dicts/data/codes.yaml",
        "opentp: 2026-01\ndict: {type: integer, values: [1, 2]}\n",
    );
    write(root, "templates/new.yaml", format!("{HEADER}{SIMPLE}"));
    write(root, "events/notes.yaml", "not: [valid");
    let report = migrate(root, &[], 0);
    assert_eq!(report["summary"]["warnings"], 1);
    assert_eq!(report["warnings"][0]["file"], "events/notes.yaml");
    for path in [
        "events/dicts/data/codes.yaml",
        "templates/new.yaml",
        "events/auth/login.yml",
    ] {
        assert!(
            fs::read_to_string(root.join(path))
                .unwrap()
                .contains("2026-09")
        );
    }
    assert_eq!(
        fs::read_to_string(root.join("events/notes.yaml")).unwrap(),
        "not: [valid"
    );
}

#[test]
fn acknowledgement_is_limited_to_presence_and_migration() {
    let dir = plan(ROOT, SIMPLE);
    let root = dir.path();
    invoke(root, &["validate", ACCEPT], 2);
    invoke(root, &["migrate", "--force"], 2);
    write(root, "events/auth/bad.yaml", "opentp: 2026-01\nevent: [");
    let initial = snapshot(root);
    assert_eq!(migrate(root, &[ACCEPT], 1)["summary"]["written"], false);
    assert_eq!(initial, snapshot(root));
    for template in ["auth/login.yaml", "{bad name}.yaml"] {
        let dir = plan(&ROOT.replace("{area}/{name}.yaml", template), SIMPLE);
        let before = snapshot(dir.path());
        let result = migrate(dir.path(), &[ACCEPT], 1);
        assert_eq!(result["errors"][0]["path"], "spec.paths.events.template");
        assert_eq!(before, snapshot(dir.path()));
    }
}

#[test]
fn skipped_paths_are_protected_through_links() {
    let dir = plan(ROOT, SIMPLE);
    let root = dir.path();
    let active = root.join("events/auth/login.yml");
    let skipped = root.join("events/draft.yaml");
    let original = fs::read(&active).unwrap();
    fs::hard_link(&active, &skipped).unwrap();
    migrate(root, &[], 0);
    assert_eq!(fs::read(&skipped).unwrap(), original);
    assert_ne!(fs::read(&active).unwrap(), original);
    #[cfg(unix)]
    for reverse in [false, true] {
        let dir = plan(ROOT, SIMPLE);
        let root = dir.path();
        let (active, skipped) = (
            root.join("events/auth/login.yml"),
            root.join("events/draft.yaml"),
        );
        if reverse {
            fs::rename(&active, &skipped).unwrap();
            std::os::unix::fs::symlink(&skipped, &active).unwrap();
        } else {
            std::os::unix::fs::symlink(&active, &skipped).unwrap();
        }
        let before = snapshot(root);
        let d = migrate(root, &[ACCEPT], 1);
        assert!(
            d["errors"][0]["message"]
                .as_str()
                .unwrap()
                .contains("shares its destination")
        );
        assert_eq!(before, snapshot(root));
    }
}
