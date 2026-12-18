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
    assert!(!log.contains("nested"), "{log}");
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
    for unsafe_path in [
        "../outside",
        ".git/data",
        "/etc/test",
        "C:/outside",
        "//host/share/output",
    ] {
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

#[test]
fn three_languages_use_the_same_current_events_and_owned_arguments() {
    let dir = Path::new("tests/clients/plan");
    for lang in ["kotlin", "swift", "ts"] {
        let mobile = generated(dir, &[lang, "--target", "android"]);
        for term in [
            "authMethod",
            "experimentGroup",
            "stepIndex",
            "isTrial",
            "methods",
            "session",
            "locale",
            "experiment",
        ] {
            assert!(mobile.contains(term), "{lang}: {term}");
        }
        assert!(!mobile.contains("Replaced by v2"));
        assert!(!mobile.contains("platform: "));
        let login = generated(dir, &[lang, "--target", "web"]);
        assert!(login.contains("authMethod") && !login.contains("stepIndex"));
        let selected = generated(dir, &[lang, "--target", "ios", "--taxonomy", "area=auth"]);
        assert!(selected.contains("authMethod") && !selected.contains("stepIndex"));
        let empty = generated(
            dir,
            &[lang, "--target", "ios", "--taxonomy", "area=unknown"],
        );
        assert!(!empty.is_empty());
        assert!(!empty.contains("authMethod") && !empty.contains("stepIndex"));
        assert!(status(dir, &[lang], 1).contains("--target"));
        status(dir, &[lang, "--target", "mobile"], 2);
        status(dir, &[lang, "--target", "web", "--full"], 2);
    }
}

#[test]
fn large_dictionary_literals_are_emitted_once_across_scalar_and_array_parameters() {
    let tmp = client_fixture();
    let dir = tmp.path();
    let mut values = vec!["email".to_string(), "phone".into(), "google".into()];
    values.extend((0..300).map(|i| format!("m_{i}")));
    let dict = json!({"opentp":"2026-11","dict":{"type":"string","values":values}});
    fs::write(dir.join("dictionaries/methods.yaml"), dict.to_string()).unwrap();

    for lang in ["kotlin", "swift"] {
        let code = generated(dir, &[lang, "--target", "android"]);
        assert!(code.contains("AuthMethod") && code.contains("Methods"));
        assert_eq!(code.matches("\"m_299\"").count(), 1, "{lang}");
    }
}

#[test]
fn native_modes_are_typed_and_use_the_correct_tracker_api() {
    let dir = Path::new("tests/clients/plan");
    for lang in ["kotlin", "swift"] {
        let source =
            |config| generated(dir, &[lang, "--target", "android", "--cli-config", config]);
        let self_describing = source("opentp.cli.yaml");
        let structured = source("structured.yaml");
        let callback = source("generic.yaml");
        for s in [&self_describing, &structured] {
            for part in [
                "TrackerController",
                "SelfDescribingJson",
                "tracker.track",
                "iglu:com.example/session/jsonschema/1-0-0",
            ] {
                assert!(s.contains(part), "{lang} {part}");
            }
            assert!(!s.contains("platform"));
        }
        assert!(self_describing.contains("SelfDescribing("));
        assert!(structured.contains("Structured("));
        assert!(!structured.contains("iglu:com.example/interaction"));
        assert!(!callback.to_lowercase().contains("snowplow"));
        assert!(callback.contains("\"auth::login\", __data"));
        for s in [&self_describing, &structured, &callback] {
            for part in if lang == "kotlin" {
                [
                    "public fun login(authMethod: AuthLogin.AuthMethod",
                    "experimentGroup: String? = null",
                    "stepIndex: Long",
                    "List<OnboardingStepView.Methods>?",
                    "EMAIL(\"email\")",
                ]
            } else {
                [
                    "public func login(authMethod: AuthLogin.AuthMethod",
                    "experimentGroup: String? = nil",
                    "stepIndex: Int64",
                    "[OnboardingStepView.Methods]?",
                    "case .email: return \"email\"",
                ]
            } {
                assert!(s.contains(part), "{lang}: {part}");
            }
        }
    }
}

#[test]
fn native_literal_escaping_domains_and_deprecation_work_without_a_binding() {
    let dir = Path::new("tests/clients/edge");
    for lang in ["kotlin", "swift"] {
        let s = generated(dir, &[lang]);
        assert!(!s.to_lowercase().contains("snowplow"));
        assert_eq!(s.matches("ping()").count(), 1);
        assert!(s.contains("draft("));
        assert!(s.contains("9007199254740991") && s.contains("你好"));
        assert!(!s.lines().any(|l| l.starts_with("// no injected")));
        for item in if lang == "kotlin" {
            [
                "`when`(",
                "`class`: ShopWhen.Class",
                "NEGATIVE_1(-1L)",
                "@Deprecated(",
                r"\${kotlin}",
                "emptyList<Any>()",
            ]
        } else {
            [
                "when(",
                "`class`: ShopWhen.Class",
                "case .negative_1: return Int64(-1)",
                "@available(*, deprecated",
                r"\\(swift)",
                "[Any]()",
            ]
        } {
            assert!(s.contains(item), "{lang}: {item}");
        }
    }
}

#[test]
fn kotlin_packages_are_validated_in_both_entry_points() {
    let tmp = client_fixture();
    let dir = tmp.path();
    let file = dir.join("opentp.cli.yaml");
    for value in [
        "com.2d",
        "abc..def",
        "com.class",
        "_",
        "__",
        "app.",
        "example-name",
        "ui\nfun x()",
        ".abc",
        "com.when",
        "kotlin.analytics",
        "java.client",
    ] {
        let msg = status(
            dir,
            &["kotlin", "--target", "android", "--package", value],
            2,
        );
        assert!(msg.contains("package"), "{value:?}: {msg}");
        fs::write(&file,json!({"opentp":"2026-11","generate":{"run":[{"generator":"kotlin","target":"android","package":value,"output":"a.kt"}]}}).to_string()).unwrap();
        status(dir, &["--check"], 2);
        fs::remove_file(&file).unwrap();
    }
    let body = generated(
        dir,
        &[
            "kotlin",
            "--target",
            "ios",
            "--package",
            "com.example._tests2",
        ],
    );
    assert!(body.contains("package com.example._tests2\n"));
    for args in [
        &["swift", "--package", "a.b"][..],
        &["ts", "--package", "a.b"],
        &["--package", "a.b"],
    ] {
        status(dir, args, 2);
    }
    fs::write(file,"opentp: 2026-11\ngenerate:\n  run: [{generator: swift, target: ios, output: out, package: test}]\n").unwrap();
    assert!(status(dir, &[], 2).contains("package"));
}

#[test]
fn configured_app_runs_and_named_checks_match_every_language_without_any_sdk() {
    let tmp = client_fixture();
    let dir = tmp.path();
    let config = dir.join("opentp.cli.yaml");
    let text = fs::read_to_string(&config).unwrap().replace(
        "generator: kotlin,",
        "generator: kotlin, package: app.testing,",
    );
    fs::write(&config, &text).unwrap();
    let missing = status(dir, &["--check"], 1);
    assert!(missing.contains("5 missing") && !dir.join("out").exists());
    status(dir, &[], 0);
    let ok = status(dir, &["--check"], 0);
    assert!(ok.contains("5 current"));
    let file = dir.join("out/Analytics.kt");
    let bytes = fs::read(&file).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("package app.testing"));
    status(
        dir,
        &[
            "kotlin",
            "--target",
            "android",
            "--package",
            "app.testing",
            "--check",
            "-o",
            "out/Analytics.kt",
        ],
        0,
    );
    status(
        dir,
        &[
            "kotlin",
            "--target",
            "android",
            "--check",
            "-o",
            "out/Analytics.kt",
        ],
        1,
    );
    assert_eq!(fs::read(&file).unwrap(), bytes);
    fs::write(
        &config,
        text.replace("contexts.session.experiment", "contexts.session.test"),
    )
    .unwrap();
    let log = status(dir, &["--check"], 1);
    assert!(log.contains("2 current, 3 outdated, 0 missing"), "{log}");
    for name in ["Analytics.kt", "Analytics.swift", "Analytics.ts"] {
        assert!(
            log.lines()
                .any(|row| row.contains(name) && row.contains("OUTDATED"))
        );
    }
}

#[test]
fn native_collision_and_literal_errors_never_replace_an_existing_file() {
    let tmp = client_fixture();
    let dir = tmp.path();
    let config = dir.join("opentp.yaml");
    let plan = fs::read_to_string(&config).unwrap();
    let event = dir.join("events/onboarding/step_view.yaml");
    let body = fs::read_to_string(&event).unwrap();
    let out = dir.join("existing");
    fs::write(&out, "intact").unwrap();
    for lang in ["swift", "kotlin"] {
        let args = [lang, "--target", "ios", "-o", "existing"];
        for collision in ["auth", "auth.login", "auth::login::more", "authLogin"] {
            fs::write(&event, body.replace("onboarding::step_view", collision)).unwrap();
            let err = status(dir, &args, 1);
            assert!(
                err.contains("auth::login") && err.contains(collision) && err.contains("ios"),
                "{err}"
            );
        }
        fs::write(&event, &body).unwrap();
        fs::write(
            &config,
            plan.replace(
                "is_trial: {type: boolean}",
                "is_trial: {type: boolean, name: stepIndex}",
            ),
        )
        .unwrap();
        let err = status(dir, &args, 1);
        assert!(
            err.contains("step_index") && err.contains("is_trial"),
            "{err}"
        );
        fs::write(&config, &plan).unwrap();
        fs::write(
            &event,
            body.replace("required: true, example: 0", "value: 9007199254740992"),
        )
        .unwrap();
        let err = status(dir, &args, 1);
        assert!(err.contains("step_index") && err.contains("range"), "{err}");
        fs::write(&event, &body).unwrap();
        let dict = dir.join("dictionaries/methods.yaml");
        let before = fs::read_to_string(&dict).unwrap();
        fs::write(&dict, before.replace("phone, google", "a-b, a_b")).unwrap();
        let err = status(dir, &args, 1);
        assert!(err.contains("a-b") && err.contains("a_b"), "{err}");
        fs::write(&dict, before).unwrap();
        assert_eq!(fs::read_to_string(&out).unwrap(), "intact");
    }
}

#[test]
fn unsupported_trackers_and_incomplete_bindings_fail_closed() {
    let tmp = client_fixture();
    let dir = tmp.path();
    for (tracker, hint) in [
        ("type: amplitude", "amplitude"),
        ("type: snowplow", "tracker.event"),
    ] {
        fs::write(
            dir.join("opentp.cli.yaml"),
            format!("opentp: 2026-11\ntracker:\n  {tracker}\n"),
        )
        .unwrap();
        for lang in ["ts", "kotlin", "swift"] {
            let msg = status(dir, &[lang, "--target", "android"], 1);
            assert!(msg.contains(hint), "{msg}");
        }
        assert!(generated(dir, &["json"]).contains("auth::login"));
    }
}

fn edge_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("events/shop")).unwrap();
    for file in ["opentp.yaml", "events/shop/when.yaml"] {
        fs::copy(
            Path::new("tests/clients/edge").join(file),
            dir.path().join(file),
        )
        .unwrap();
    }
    dir
}

#[test]
fn every_client_rejects_duplicate_and_overlapping_destinations_in_either_order() {
    // The September profile can load a binding that is ambiguous at emission.
    let tmp = edge_fixture();
    let dir = tmp.path();
    for (a, b) in [
        ("nested", "nested.value"),
        ("nested.value", "nested"),
        ("nested", "nested"),
    ] {
        fs::write(dir.join("opentp.cli.yaml"), format!(
            "opentp: 2026-09\ntracker:\n  type: generic\n  map:\n    step: {a}\n    class: {b}\n"
        )).unwrap();
        for lang in ["ts", "kotlin", "swift"] {
            let log = status(dir, &[lang, "-o", "unsafe"], 1);
            for required in [
                "shop::when",
                "mobile",
                "step",
                "class",
                "conflicting tracker paths",
            ] {
                assert!(log.contains(required), "{lang}: {log}");
            }
            assert!(!dir.join("unsafe").exists());
        }
    }
}

#[test]
fn clients_keep_a_literal_dot_in_one_segment_and_escape_documentation() {
    let tmp = edge_fixture();
    let dir = tmp.path();
    let plan = dir.join("opentp.yaml");
    let event = dir.join("events/shop/when.yaml");
    for file in [&plan, &event] {
        let data = fs::read_to_string(file)
            .unwrap()
            .replace("first-time:", "page.url:")
            .replace("shop::when", "shop*/when");
        fs::write(file, data).unwrap();
    }
    for lang in ["ts", "kotlin", "swift"] {
        let source = generated(dir, &[lang]);
        assert!(source.contains("\"page.url\""), "{lang}: {source}");
        assert!(!source.lines().any(|s| {
            s.trim_start_matches([' ', '*'])
                .trim_start()
                .starts_with("`shop*/when")
        }));
    }
    for file in [&plan, &event] {
        let data = fs::read_to_string(file)
            .unwrap()
            .replace("page.url:", "'!!':");
        fs::write(file, data).unwrap();
    }
    assert!(generated(dir, &["ts"]).contains(r#"params["!!"]"#));
}

#[test]
fn checking_a_large_template_reads_the_last_byte_and_reports_later_render_errors() {
    let tmp = client_fixture();
    let dir = tmp.path();
    let large = "☃".repeat(90_000);
    fs::write(dir.join("long.txt"), &large).unwrap();
    let path = dir.join("opentp.cli.yaml");
    let runs = "opentp: 2026-11\ngenerate:\n  run:\n    - {generator: template, file: long.txt, output: out.txt}\n    - {generator: kotlin, target: android, output: app.kt}\n";
    fs::write(&path, runs).unwrap();
    status(dir, &[], 0);
    status(dir, &["--check"], 0);
    let out = dir.join("out.txt");
    let mut bytes = fs::read(&out).unwrap();
    assert!(bytes.len() >= large.len());
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&out, &bytes).unwrap();
    assert!(status(dir, &["--check"], 1).contains("OUTDATED"));
    fs::write(path, format!("{runs}tracker: {{type: amplitude}}\n")).unwrap();
    let log = status(dir, &["--check"], 1);
    assert!(
        log.contains("OUTDATED")
            && log.contains("generate.run[1]")
            && !log.contains("Checked 2 outputs"),
        "{log}"
    );
    assert_eq!(fs::read(out).unwrap(), bytes);
}

#[test]
fn public_client_signatures_avoid_receiver_names_and_protected_examples() {
    let edge = Path::new("tests/clients/edge");
    let kotlin = generated(edge, &["kotlin"]);
    assert!(kotlin.contains("fun toString_(") && kotlin.contains("fun hashCode_()"));
    let swift = generated(edge, &["swift"]);
    assert!(swift.contains("func toString(self_: String?"));
    for body in [swift, kotlin] {
        assert!(body.contains("\"__proto__\"") && body.contains("\"self\""));
    }
    let tmp = client_fixture();
    let dir = tmp.path();
    let event = dir.join("events/auth/login.yaml");
    let login = fs::read_to_string(&event).unwrap();
    fs::write(
        &event,
        login.replace(
            "dimension_1: {}",
            "dimension_1: {pii: {kind: id}, example: PRIVATE_EXAMPLE}",
        ),
    )
    .unwrap();
    for lang in ["ts", "kotlin", "swift"] {
        let body = generated(dir, &[lang, "--target", "web"]);
        assert!(body.contains("experimentGroup") && !body.contains("PRIVATE_EXAMPLE"));
    }
}

#[test]
fn reject_unrepresentable_kotlin_call_signatures_before_writing() {
    let tmp = edge_fixture();
    let dir = tmp.path();
    let config = dir.join("opentp.yaml");
    let event = dir.join("events/shop/when.yaml");
    let base = fs::read_to_string(&config).unwrap();
    let write = |count, required| {
        let mut plan = base.clone();
        let mut body = String::from(
            "opentp: 2026-09\nevent:\n  taxonomy: {}\n  key: wide\n  payload:\n    schema:\n",
        );
        for i in 0..count {
            plan.push_str(&format!("        n{i}: {{type: integer}}\n"));
            body.push_str(&format!("      n{i}: {{required: {required}}}\n"));
        }
        fs::write(&config, plan).unwrap();
        fs::write(&event, body).unwrap();
    };
    for (valid, required) in [(127, true), (245, false)] {
        write(valid, required);
        assert!(generated(dir, &["kotlin"]).contains("fun wide("));
        write(valid + 1, required);
        let err = status(dir, &["kotlin", "-o", "large.kt"], 1);
        assert!(
            err.contains("wide") && err.contains("mobile") && err.contains("JVM parameter slots"),
            "{err}"
        );
        assert!(!dir.join("large.kt").exists());
    }
}
