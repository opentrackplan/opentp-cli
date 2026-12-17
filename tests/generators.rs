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
