use opentp::{
    generators::typescript::{export_name, property_key},
    parser,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn generate(root: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_opentp"));
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("OPENTP_")
        {
            command.env_remove(name);
        }
    }
    // A standalone generator must also work without any external executables.
    let empty = tempfile::tempdir().unwrap();
    command
        .env("PATH", empty.path())
        .current_dir(root)
        .arg("generate")
        .args(args)
        .output()
        .unwrap()
}

fn generated(root: &Path, args: &[&str]) -> String {
    let output = generate(root, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn export_names_and_object_keys_are_safe_identifiers() {
    for (key, name) in [
        ("auth::login", "authLogin"),
        ("app::catalog::sort_column", "appCatalogSortColumn"),
        ("3rd-party::item-2", "_3rdPartyItem_2"),
        ("class", "class_"),
        ("default", "default_"),
        ("api::école", "apiÉcole"),
        ("checkout::Ⅳ", "checkoutⅣ"),
    ] {
        assert_eq!(export_name(key).as_deref(), Some(name), "{key}");
    }
    for key in ["", "---", "::", "🎯"] {
        assert!(export_name(key).is_none());
    }
    for key in ["field", "a$b", "_x", "école"] {
        assert_eq!(property_key(key, true), key);
    }
    assert_eq!(property_key("__proto__", true), r#"["__proto__"]"#);
    assert_eq!(property_key("__proto__", false), "__proto__");
    for key in ["1st", "pay-method", "line\nbreak", r#"a"b"#] {
        assert_eq!(property_key(key, true), json!(key).to_string());
    }
}

#[test]
fn export_formats_agree_on_typed_fields_and_target_selection() {
    let root = Path::new("tests/data/coverage-valid");
    let raw = generated(root, &["json"]);
    let data: Value = serde_json::from_str(&raw).unwrap();
    let yaml = parser::parse(&generated(root, &["yaml"])).unwrap().value;
    // Use the same scalar representation for both complete documents.
    assert_eq!(parser::parse(&raw).unwrap().value, yaml);
    assert_eq!(data["events"].as_array().unwrap().len(), 4);
    let filtered = generated(
        root,
        &[
            "json",
            "--no-pretty",
            "--taxonomy",
            "priority_level=2",
            "--taxonomy",
            "is_internal=false",
        ],
    );
    assert_eq!(filtered.lines().count(), 1);
    let subset: Value = serde_json::from_str(&filtered).unwrap();
    let events = subset["events"].as_array().unwrap();
    assert!(!events.is_empty());
    assert!(events.len() < 4);
    for e in events {
        assert!(data["events"].as_array().unwrap().contains(e));
        assert_eq!(e["taxonomy"]["priority_level"], 2);
        assert_eq!(e["taxonomy"]["is_internal"], false);
    }
    let tracker = Path::new("tests/data/tracker");
    for (args, message) in [
        (&["ts"][..], "choose one with --target"),
        (&["ts", "--target", "missing"][..], "unknown target"),
    ] {
        let bad = generate(tracker, args);
        assert!(!bad.status.success());
        assert!(bad.stdout.is_empty());
        let diagnostic = String::from_utf8_lossy(&bad.stderr);
        assert!(diagnostic.contains(message), "{diagnostic}");
    }
    let web = generated(tracker, &["ts", "--target", "web"]);
    let ios = generated(tracker, &["ts", "--target", "ios"]);
    assert!(web.contains(r#"authMethod?: "email" | "google";"#));
    assert!(web.contains("stepIndex: number;"));
    assert!(!web.contains("deviceIsWebview"));
    assert!(ios.contains("deviceIsWebview?: boolean;"));
    assert!(ios.contains("isWebview: params.deviceIsWebview"));
}

#[test]
fn ambiguous_event_names_cannot_replace_generated_code() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let events = root.join("events/auth");
    fs::create_dir_all(&events).unwrap();
    let cases: Value = serde_json::from_str(include_str!("compat/contracts.json")).unwrap();
    let inputs = &cases["inputs"];
    fs::write(
        root.join("opentp.yaml"),
        inputs["examples/simple/opentp.yaml"].as_str().unwrap(),
    )
    .unwrap();
    let login = inputs["examples/simple/events/auth/login_click.yaml"]
        .as_str()
        .unwrap();
    fs::write(events.join("login_click.yaml"), login).unwrap();
    assert!(generated(root, &["ts"]).contains("trackAuthLoginClick"));
    fs::write(
        events.join("login__click.yaml"),
        login.replace("login_click", "login__click"),
    )
    .unwrap();
    let file = root.join("analytics.ts");
    fs::write(&file, b"previous").unwrap();
    let output = generate(root, &["ts", "-o", "analytics.ts"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("both the function 'trackAuthLoginClick'"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(&file).unwrap(), b"previous");
}

#[test]
fn same_view_separates_plan_fields_history_and_tracker_requirements() {
    let root = Path::new("tests/clients/plan");
    let plain = generated(root, &["json"]);
    let doc: Value = serde_json::from_str(&plain).unwrap();
    let login = &doc["events"][0];
    assert_eq!(login["taxonomy"], json!({"area":"auth","action":"login"}));
    assert_eq!(login["payload"]["android"]["version"], "v2");
    let methods = json!(["email", "phone", "google"]);
    assert_eq!(
        login["payload"]["web"]["fields"]["auth_method"]["enum"],
        methods
    );
    assert_eq!(
        doc["events"][1]["payload"]["ios"]["fields"]["methods"]["items"]["enum"],
        methods
    );
    assert!(doc["events"][1]["payload"].get("web").is_none());
    for name in ["structured.yaml", "generic.yaml"] {
        assert_eq!(generated(root, &["json", "--cli-config", name]), plain);
    }
    let full: Value =
        serde_json::from_str(&generated(root, &["json", "--target", "web", "--full"])).unwrap();
    let all = &full["events"][0];
    assert_eq!(full["events"].as_array().unwrap().len(), 1);
    assert_eq!(all["payload"]["all"]["v2"]["$ref"], "v1");
    assert_eq!(
        all["effectivePayload"]["ios"]["versions"]["v1"]["deprecated"],
        true
    );
    assert_eq!(
        all["effectivePayload"]["android"]["fields"]["auth_method"]["dict"],
        "methods"
    );
}

#[test]
fn structured_required_columns_never_widen_to_undefined() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.yaml");
    for (field, opposite) in [("se_category", "se_action"), ("se_action", "se_category")] {
        let config = include_str!("clients/plan/structured.yaml")
            .replace("atomic.se_category", &format!("atomic.{opposite}"))
            .replace(
                "step_index: atomic.se_action",
                &format!("step_index: atomic.{field}"),
            )
            .replace(
                "auth_method: atomic.se_action",
                &format!("auth_method: atomic.{field}"),
            )
            .replace(
                "is_trial: contexts.session.trial",
                "is_trial: atomic.se_label",
            );
        fs::write(&settings, config).unwrap();
        let code = generated(
            Path::new("tests/clients/plan"),
            &[
                "ts",
                "--target",
                "ios",
                "--cli-config",
                settings.to_str().unwrap(),
            ],
        );
        assert!(
            code.contains(&format!("{}: String(params.stepIndex),", &field[3..])),
            "{code}"
        );
        assert!(
            code.contains(
                "label: params.isTrial === undefined ? undefined : String(params.isTrial)"
            )
        );
    }
}

fn client_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let src = Path::new("tests/clients/plan");
    for name in [
        "opentp.yaml",
        "opentp.cli.yaml",
        "generic.yaml",
        "structured.yaml",
        "dictionaries/methods.yaml",
        "events/auth/login.yaml",
        "events/onboarding/step_view.yaml",
    ] {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(src.join(name), path).unwrap();
    }
    dir
}

fn status(dir: &Path, args: &[&str], code: i32) -> String {
    let output = generate(dir, args);
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{args:?} {diagnostic}");
    assert!(output.stdout.is_empty());
    diagnostic.into_owned()
}

#[test]
fn check_compares_exact_bytes_without_creating_or_touching_outputs() {
    let tmp = client_fixture();
    let dir = tmp.path();
    let file = dir.join("sub/out.json");
    let args = [
        "json",
        "--no-pretty",
        "-o",
        "sub/out.json",
        "--target",
        "web",
    ];
    let check = [args.as_slice(), &["--check"]].concat();
    assert!(status(dir, &check, 1).contains("MISSING"));
    assert!(!dir.join("sub").exists());
    status(dir, &args, 0);
    let mtime = || fs::metadata(&file).unwrap().modified().unwrap();
    let before = mtime();
    assert!(status(dir, &check, 0).contains("OK"));
    assert_eq!(before, mtime());
    let saved = fs::read_to_string(&file).unwrap();
    for other in [
        String::new(),
        saved.trim().into(),
        saved.replace('\n', "\r\n"),
        format!("\u{feff}{saved}"),
        format!("{saved}PRIVATE_MARKER"),
    ] {
        fs::write(&file, &other).unwrap();
        let before = mtime();
        let log = status(dir, &check, 1);
        assert!(log.contains("OUTDATED") && !log.contains("PRIVATE_MARKER"));
        assert_eq!(fs::read_to_string(&file).unwrap(), other);
        assert_eq!(before, mtime());
        assert_eq!(fs::read_dir(dir.join("sub")).unwrap().count(), 1);
    }
    assert!(status(dir, &["yaml", "--check", "-o", "sub"], 1).contains("regular file"));
    for args in [
        &["json", "--check"][..],
        &["--check", "--target", "web"],
        &["json", "--check", "-o", "x", "--dry-run"],
        &["json", "--check", "--json"],
    ] {
        status(dir, args, 2);
    }
}

#[test]
fn configured_check_uses_settings_directory_and_reports_all_drift_in_order() {
    let tmp = client_fixture();
    let dir = tmp.path();
    let configs = dir.join("nested");
    fs::create_dir(&configs).unwrap();
    let settings = configs.join("settings.yaml");
    fs::write(configs.join("test.tpl"), "{{info.title}}").unwrap();
    let runs = r#"opentp: 2026-11
generate:
  run:
    - {generator: json, output: out/one.json, full: true}
    - {generator: template, file: test.tpl, output: out/two.txt}
    - {generator: yaml, output: out/three.yaml}
    - {generator: ts, target: web, output: out/four.ts}
"#;
    fs::write(&settings, runs).unwrap();
    let args = ["--cli-config", "nested/settings.yaml"];
    let check = ["--check", "--cli-config", "nested/settings.yaml"];
    status(dir, &args, 0);
    status(dir, &check, 0);
    let output = configs.join("out");
    fs::write(output.join("one.json"), "old").unwrap();
    fs::remove_file(output.join("two.txt")).unwrap();
    fs::write(output.join("four.ts"), "private").unwrap();
    let log = status(dir, &check, 1);
    assert!(log.contains("1 current, 2 outdated, 1 missing"), "{log}");
    let names = ["one.json", "two.txt", "three.yaml", "four.ts"];
    assert!(names.iter().map(|name| log.find(name).unwrap()).is_sorted());
    assert!(!output.join("two.txt").exists());
    assert_eq!(
        fs::read_to_string(output.join("four.ts")).unwrap(),
        "private"
    );
    assert!(!dir.join("out").exists());
    fs::write(&settings, runs.replace("out/four.ts", "out/./one.json")).unwrap();
    assert!(status(dir, &check, 2).contains("Duplicate"));
    for unsafe_path in ["../outside", ".git/data"] {
        fs::write(&settings, runs.replace("out/three.yaml", unsafe_path)).unwrap();
        status(dir, &check, 2);
    }
}

#[cfg(unix)]
#[test]
fn check_rejects_an_escaping_link_and_never_opens_a_socket() {
    let tmp = client_fixture();
    let dir = tmp.path();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.join("escape")).unwrap();
    fs::write(
        dir.join("opentp.cli.yaml"),
        "opentp: 2026-11\ngenerate:\n  run: [{generator: yaml, output: escape/stale}]\n",
    )
    .unwrap();
    assert!(status(dir, &["--check"], 2).contains("leaves the directory"));
    let _socket = std::os::unix::net::UnixListener::bind(dir.join("test.socket")).unwrap();
    assert!(status(dir, &["json", "--check", "-o", "test.socket"], 1).contains("regular file"));
}
