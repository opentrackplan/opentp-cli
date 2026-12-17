use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const PLAN: &str = r#"opentp: 2026-09
info: { title: Paths, version: '1' }
spec:
  paths:
    events: { root: /events, template: '{area}/{name}.yaml' }
  events:
    taxonomy:
      area: { title: Area, type: string }
      name: { title: Name, type: string }
    payload:
      targets: { all: [web] }
      schema: { action: { type: string } }
"#;
const SETTINGS: &str = "opentp: 2026-09\nkeygen: { template: '{area}::{name}' }\n";
const EVENT: &str = "opentp: 2026-09\nevent:\n  key: auth::login\n  taxonomy: {}\n  payload: { schema: { action: { value: login } } }\n";

fn plan() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("events/auth")).unwrap();
    fs::write(root.join("opentp.yaml"), PLAN).unwrap();
    fs::write(root.join("opentp.cli.yaml"), SETTINGS).unwrap();
    dir
}

fn run(root: &Path, args: &[&str], code: i32) -> (String, String) {
    let result = Command::new(env!("CARGO_BIN_EXE_opentp"))
        .current_dir(root)
        .env_remove("OPENTP_ROOT")
        .env_remove("OPENTP_LOG_LEVEL")
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8(result.stdout).unwrap();
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert_eq!(
        result.status.code(),
        Some(code),
        "{args:?}\n{stdout}\n{stderr}"
    );
    (stdout, stderr)
}

fn report(root: &Path, args: &[&str], code: i32) -> Value {
    let (stdout, _) = run(root, args, code);
    serde_json::from_str(&stdout).unwrap()
}

#[test]
fn fix_repairs_only_matched_events_and_lists_each_skipped_path() {
    let dir = plan();
    let root = dir.path();
    let matched = root.join("events/auth/login.yml");
    let extra = root.join("events/auth/nested/extra.yaml");
    let missing = root.join("events/short.yml");
    let wrong = EVENT.replace("auth::login", "stale");
    fs::create_dir(extra.parent().unwrap()).unwrap();
    fs::write(&extra, &wrong).unwrap();
    fs::write(&missing, "not: [valid").unwrap();
    fs::write(root.join("events/notes.txt"), "not: [valid").unwrap();
    for args in [
        &["fix", "--json"][..],
        &["validate", "--fix", "--json"],
        &["validate", "-f", "--json"],
    ] {
        fs::write(&matched, &wrong).unwrap();
        let (stdout, stderr) = run(root, args, 0);
        let data: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(data["success"], true);
        assert_eq!(data["events"], 1);
        assert_eq!(data["errors"], json!([]));
        let warnings = data["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 2);
        for (warning, path) in warnings.iter().zip(["auth/nested/extra.yaml", "short.yml"]) {
            assert_eq!(warning["event"], path);
            assert_eq!(warning["path"], "");
            assert_eq!(warning["rule"], "unmatchedEventPath");
            assert_eq!(warning["severity"], "warning");
            let msg = warning["message"].as_str().unwrap();
            assert!(
                msg.contains("spec.paths.events.template") && msg.contains("{area}/{name}.yaml")
            );
        }
        assert!(stderr.contains("Events fixed count=1"));
        assert_eq!(fs::read_to_string(&matched).unwrap(), EVENT);
        assert_eq!(fs::read_to_string(&extra).unwrap(), wrong);
        assert_eq!(fs::read_to_string(&missing).unwrap(), "not: [valid");
        assert_eq!(report(root, &["validate", "--json"], 0), data);
    }
}

#[test]
fn fix_preserves_skipped_files_when_paths_share_a_destination() {
    let dir = plan();
    let root = dir.path();
    let matched = root.join("events/auth/login.yaml");
    let skipped = root.join("events/backup.yml");
    let wrong = EVENT.replace("auth::login", "stale");
    fs::write(&skipped, &wrong).unwrap();
    // An atomic replacement detaches the matched hard link only.
    fs::hard_link(&skipped, &matched).unwrap();
    let fixed = report(
        root,
        &["fix", "--fail-on", "unmatchedEventPath", "--json"],
        1,
    );
    assert_eq!(fixed["errors"].as_array().unwrap().len(), 1);
    assert_eq!(fixed["errors"][0]["rule"], "unmatchedEventPath");
    assert_eq!(fs::read_to_string(&matched).unwrap(), EVENT);
    assert_eq!(fs::read_to_string(&skipped).unwrap(), wrong);

    // Replacing a symlink target would change what the skipped path reads.
    #[cfg(unix)]
    for (link, target) in [(&matched, &skipped), (&skipped, &matched)] {
        fs::remove_file(link).unwrap();
        fs::write(target, &wrong).unwrap();
        std::os::unix::fs::symlink(target, link).unwrap();
        let (out, log) = run(root, &["fix", "--json"], 1);
        let data: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(data["warnings"][0]["rule"], "unmatchedEventPath");
        assert_eq!(data["errors"][0]["path"], "event.key");
        assert!(log.contains("backup.yml") && log.contains("auth/login.yaml"));
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(target).unwrap(), wrong);
        fs::remove_file(link).unwrap();
        fs::write(link, &wrong).unwrap();
    }
}

#[test]
fn text_summarizes_skips_and_json_preserves_parallel_scan_order() {
    let dir = plan();
    let root = dir.path();
    for i in (0..135).rev() {
        fs::write(root.join(format!("events/{i:03}.yaml")), b"[").unwrap();
    }
    for (args, code, icon) in [
        (&["validate"][..], 0, "⚠"),
        (&["fix", "--fail-on", "unmatchedEventPath"], 1, "✗"),
    ] {
        let (text, log) = run(root, args, code);
        assert!(
            text.contains(&format!("{icon} 135 YAML files skipped")),
            "{text}"
        );
        assert_eq!(text.matches("spec.paths.events.template").count(), 1);
        assert_eq!(text.matches("{area}/{name}.yaml").count(), 1);
        assert!(text.contains("000.yaml") && text.contains("002.yaml"));
        assert!(text.contains("132 more") && text.contains("--json"));
        assert!(!text.contains("003.yaml") && !text.contains("134.yaml"));
        assert!(!log.contains("All events are valid"));
        assert!(log.contains(if code == 0 {
            "warnings=135"
        } else {
            "errorCount=135"
        }));
    }
    let data = report(root, &["--json"], 0);
    assert_eq!(data["events"], 0);
    let warnings = data["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 135);
    for (i, warning) in warnings.iter().enumerate() {
        assert_eq!(warning["event"], format!("{i:03}.yaml"));
    }
}

#[test]
fn severity_and_fail_on_preserve_load_errors_and_other_commands() {
    let dir = plan();
    let root = dir.path();
    fs::write(root.join("events/misplaced.yml"), "[").unwrap();
    let matched = root.join("events/auth/login.yaml");
    fs::write(&matched, "[").unwrap();
    let data = report(root, &["validate", "--json"], 1);
    assert_eq!(data["errors"].as_array().unwrap().len(), 1);
    assert_eq!(data["errors"][0]["event"], "auth/login.yaml");
    assert_eq!(data["warnings"][0]["event"], "misplaced.yml");
    fs::write(&matched, EVENT).unwrap();
    let configure = |level| {
        fs::write(
            root.join("opentp.cli.yaml"),
            format!("{SETTINGS}checks:\n  severity: {{ unmatchedEventPath: {level} }}\n"),
        )
        .unwrap();
    };
    configure("error");
    let strict = report(root, &["validate", "--json"], 1);
    assert_eq!(strict["success"], false);
    assert_eq!(strict["errors"][0]["rule"], "unmatchedEventPath");
    assert_eq!(strict["errors"][0]["event"], "misplaced.yml");
    assert_eq!(strict["errors"][0]["severity"], "error");
    assert_eq!(strict["warnings"], json!([]));
    let export = report(root, &["generate", "json"], 0);
    assert_eq!(export["events"].as_array().unwrap().len(), 1);
    configure("off");
    let (out, log) = run(root, &["validate"], 0);
    assert!(out.is_empty());
    assert!(log.contains("All events are valid count=1"));
    assert_eq!(
        report(
            root,
            &["fix", "--json", "--fail-on=overlap,unmatchedEventPath"],
            1
        ),
        strict
    );
    let (out, _) = run(root, &["validate", "--fail-on", "unmatchedEventPath"], 1);
    assert!(out.contains("✗ 1 YAML file skipped") && out.contains("misplaced.yml"));
}

#[test]
fn overlapping_roots_exclude_settings_and_dictionaries_from_skips() {
    let dir = plan();
    let root = dir.path();
    let config = PLAN
        .replace("root: /events, template: '", "root: /, template: 'events/")
        .replace(
            "  paths:\n",
            "  paths:\n    dictionaries: { root: /catalog }\n",
        );
    fs::write(root.join("opentp.yaml"), config).unwrap();
    fs::write(root.join("events/auth/login.yaml"), EVENT).unwrap();
    fs::create_dir(root.join("catalog")).unwrap();
    fs::write(
        root.join("catalog/names.yml"),
        "opentp: 2026-09\ndict: { type: string, values: [login] }\n",
    )
    .unwrap();
    fs::write(root.join("settings.yml"), SETTINGS).unwrap();
    fs::write(root.join("catalogue.yml"), "[").unwrap();
    let data = report(
        root,
        &["--root", ".", "--cli-config", "settings.yml", "--json"],
        0,
    );
    assert_eq!(data["events"], 1);
    assert_eq!(data["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(data["warnings"][0]["event"], "catalogue.yml");
}

#[test]
fn literal_template_explains_why_the_exact_file_was_skipped() {
    let dir = plan();
    let root = dir.path();
    fs::write(
        root.join("opentp.yaml"),
        PLAN.replace("{area}/{name}", "auth/login"),
    )
    .unwrap();
    let file = root.join("events/auth/login.yaml");
    fs::write(&file, "[").unwrap();
    let data = report(root, &["validate", "--json"], 0);
    assert_eq!(data["events"], 0);
    let warning = &data["warnings"][0];
    assert_eq!(warning["rule"], "unmatchedEventPath");
    assert_eq!(warning["event"], "auth/login.yaml");
    let reason = warning["message"].as_str().unwrap();
    assert!(reason.contains("placeholder") && reason.contains("auth/login.yaml"));
    let (text, _) = run(root, &["fix"], 0);
    assert!(text.contains(reason));
    assert_eq!(fs::read_to_string(file).unwrap(), "[");
}

#[test]
fn invalid_template_reports_the_configuration_instead_of_skips() {
    let dir = plan();
    let root = dir.path();
    fs::write(root.join("opentp.yaml"), PLAN.replace("{area}", "{name}")).unwrap();
    fs::write(root.join("events/short.yaml"), "not: [valid").unwrap();
    let data = report(root, &["validate", "--json"], 1);
    assert_eq!(data["errors"][0]["path"], "spec.paths.events.template");
    assert_eq!(data["warnings"], json!([]));
}
