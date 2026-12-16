use opentp::{
    SPEC_VERSION, VERSION,
    config::{
        application::{Project, merge, project},
        files::absolute,
        settings,
    },
    diagnostics::Log,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[test]
fn merge_permissions() {
    let plan = json!({"opentp":SPEC_VERSION,"plan":"../elsewhere","keygen":{"template":"{area}::{event}","plugins":["./transforms"]},
        "checks":{"plugins":["./checks"],"bindings":{"shared":{"rule":"pattern","params":"^plan"},"plan-only":{"rule":"min-length","params":2},"plan-hook":{"webhook":{"url":"https://plan.example.com/check"}}},"severity":{"overlap":"warning","unknownCheck":"error"}},
        "tracker":{"type":"snowplow","event":"event-uri","contexts":{"dimensions":"dimensions-uri"},"map":{"dimension_*":"contexts.dimensions","application_id":"atomic.app_id"},
        "setBy":{"app":["application_id","user_id"],"tracker":["platform"]},"targets":{"ios":{"map":{"os_version":"contexts.dimensions"}}}},
        "generate":{"plugins":["./generators"],"run":[{"generator":"json","output":"plan.json"}]},"mcp":{"tools":["describe"]}});
    let app = json!({"opentp":SPEC_VERSION,"plan":"../tracker","keygen":{"template":"{event}"},
        "checks":{"bindings":{"shared":{"rule":"pattern","params":"^app"}},"severity":{"overlap":"off"}},
        "tracker":{"type":"snowplow","map":{"application_id":"event.app"},"setBy":{"app":["user_id"]}}});
    assert_eq!(
        merge(&app, &plan),
        json!({"opentp":SPEC_VERSION,"plan":"../tracker","tracker":{"type":"snowplow","event":"event-uri","contexts":{"dimensions":"dimensions-uri"},
        "map":{"dimension_*":"contexts.dimensions","application_id":"event.app"},"setBy":{"app":["user_id"],"tracker":["platform"]},"targets":{"ios":{"map":{"os_version":"contexts.dimensions"}}}},
        "checks":{"bindings":{"shared":{"rule":"pattern","params":"^app"},"plan-only":{"rule":"min-length","params":2}},"severity":{"overlap":"off","unknownCheck":"error"}}})
    );
    let app = json!({"opentp":SPEC_VERSION,"plan":"../tracker","checks":{"plugins":["./app-checks"]},"generate":{"run":[{"generator":"yaml","output":"app.yaml"}]},"mcp":{"tools":["search"]}});
    let result = merge(&app, &plan);
    assert_eq!(result["checks"]["plugins"], json!(["./app-checks"]));
    for name in ["generate", "mcp", "plan"] {
        assert_eq!(result[name], app[name])
    }
    assert!(result.get("keygen").is_none());
    let mut keys = app.clone();
    keys["keygen"] = json!({"template":"{event}"});
    assert_eq!(merge(&keys, &Value::Null), app);
    let tracker = json!({"type":"ga4"});
    assert_eq!(
        merge(&json!({"tracker":tracker}), &plan)["tracker"],
        tracker
    );
}

fn open(root: &Path) -> Result<Project, String> {
    project(root, None, None, Log::new("fatal", false).unwrap())
}
#[test]
fn local_reference() {
    let app = absolute(Path::new("tests/data/application"));
    let plan = absolute(Path::new("tests/data/tracker"));
    let file = app.join("opentp.cli.yaml");
    assert_eq!(
        settings::application(&app, None).unwrap(),
        Some(file.clone())
    );
    assert_eq!(settings::application(&plan, None).unwrap(), None);
    let p = open(&app).unwrap();
    assert_eq!(p.pinned.as_deref(), Some("../tracker"));
    assert_eq!(p.root, plan);
    assert_eq!(p.settings.dir, app);
    assert_eq!(p.settings.path, Some(file));
    assert_eq!(
        opentp::config::find(&p.root),
        Some(plan.join("opentp.yaml"))
    );
    assert_eq!(
        settings::find(&plan, None).unwrap(),
        Some(plan.join("opentp.cli.yaml"))
    );
    assert!(p.plan_plugins.is_empty() && p.plan_webhooks.is_empty());
    assert_eq!(
        p.tracker_origin,
        json!({"app":{"type":"snowplow","map":{"step_index":"contexts.dimensions"}},"planLabel":"opentp.cli.yaml of the plan '../tracker'"})
    );
    let value = p.settings.value;
    assert!(value.get("keygen").is_none());
    assert_eq!(value["tracker"]["type"], "snowplow");
    assert_eq!(value["tracker"]["map"]["application_id"], "atomic.app_id");
    assert_eq!(value["tracker"]["map"]["step_index"], "contexts.dimensions");
    assert_eq!(value["checks"], json!({"severity":{"overlap":"error"}}));
}
#[test]
fn reject_invalid_settings() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let app = dir.join("application");
    let plan = dir.join("tracker");
    fs::create_dir_all(&app).unwrap();
    fs::create_dir_all(&plan).unwrap();
    let file = app.join("opentp.cli.yaml");
    let plan_file = plan.join("opentp.cli.yaml");
    let valid = "opentp: 2026-09\nplan: ../tracker\n";
    let label = "opentp.cli.yaml of the plan '../tracker'";
    let fails = |msg: &str| assert_eq!(open(&app).err().as_deref(), Some(msg));
    for (body,msg) in [
        (format!("{valid}cli: '<0.10'"),format!("cli: this plan needs opentp <0.10, but this is opentp {VERSION} (install a matching version, e.g. with OPENTP_VERSION)")),
        (format!("{valid}mcp: {{write: true}}"),"mcp.write: write tools are not supported yet".into()),
        (valid.replace("tracker","missing-plan"),format!("plan: directory not found: {}",dir.join("missing-plan").display())),
        (valid.replace("../tracker","https://example.com/acme/plan.git"),"plan: 'https://example.com/acme/plan.git' looks like a URL: write a git URL as git+ssh://, git+https:// or git+file:// with #<tag or commit SHA>, e.g. git+https://example.com/acme/plan.git#<tag or commit SHA>".into()),
        (valid.replace("../tracker","git+ssh://git@example.com/acme/plan.git"),"plan: a git URL needs #<tag or commit SHA> at the end, e.g. git+ssh://***@example.com/acme/plan.git#v1.0.0".into()),
        (valid.into(),format!("plan: no opentp.yaml in {}",plan.display()))
    ]{
        fs::write(&file,body).unwrap();fails(&format!("opentp.cli.yaml: {msg}"));
    }
    fs::copy("tests/data/tracker/opentp.yaml", plan.join("opentp.yaml")).unwrap();
    fs::write(&file, valid.replace("2026-09", "2026-08")).unwrap();
    fails(
        "opentp.cli.yaml: opentp: '2026-08' does not match the plan's opentp '2026-09' (the pinned plan ../tracker)",
    );
    fs::write(&file, valid).unwrap();
    for (body, msg) in [
        (
            "opentp: 2026-08",
            "opentp: '2026-08' does not match the plan's opentp '2026-09' (opentp.yaml)".into(),
        ),
        (
            "opentp: 2026-09\ncli: '>=99'",
            format!(
                "cli: this plan needs opentp >=99, but this is opentp {VERSION} (install a matching version, e.g. with OPENTP_VERSION)"
            ),
        ),
        (
            "opentp: 2026-09\nkeygens: {}",
            "keygens: Unknown key 'keygens' (extensions start with 'x-')".into(),
        ),
    ] {
        fs::write(&plan_file, body).unwrap();
        fails(&format!("{label}: {msg}"));
    }
    fs::write(plan.join("opentp.cli.yml"), "opentp: 2026-09").unwrap();
    fails(&format!(
        "{label}: Both opentp.cli.yaml and opentp.cli.yml exist in {}; keep one",
        plan.display()
    ));
    fs::copy("tests/data/tracker/opentp.yaml", app.join("opentp.yaml")).unwrap();
    fails(settings::MIXED);
    assert_eq!(
        settings::load(&app, None, Some(SPEC_VERSION), Log::default()).unwrap_err(),
        settings::MIXED
    )
}
