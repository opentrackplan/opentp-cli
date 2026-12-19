mod support;
use serde_json::{Value, json};
use std::fs;
use support::*;

const CONFIG: &str = r#"opentp: 2026-11
info: {title: Test, version: "1"}
spec:
  paths:
    events: {root: /contracts, template: "{area}/{action}.yaml"}
    dictionaries: {root: /lookup}
  events:
    taxonomy:
      area: {title: Area, type: string, required: true}
      action: {title: Action, type: string, required: true}
    payload:
      targets: {all: [web]}
      schema:
        'scope.x[0]': {type: string, enum: [a,b]}
        channel: {type: string, checks: {external-proof: true}}
  targets:
    all:
      schema:
        event_name: {type: string, policy: fixed}
        shared: {type: string, checks: {custom: true}}
"#;
const LOGIN: &str = r#"opentp: 2026-11
event:
  key: auth::login
  aliases:
    - {key: auth::login}
  payload:
    current: 'v1.0'
    'v1.0':
      schema:
        event_name: {value: login}
        'scope.x[0]': {description: '😄🔥π', value: c}
"#;

#[test]
fn validate_positions_are_literal_relative_and_optional() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::create_dir_all(p.join("contracts/auth")).unwrap();
    fs::create_dir_all(p.join("lookup")).unwrap();
    fs::write(p.join("opentp.yml"), CONFIG).unwrap();
    fs::write(
        p.join("tool.yml"),
        "opentp: 2026-11\nkeygen: {template: '{invalid}'}\n",
    )
    .unwrap();
    fs::write(
        p.join("lookup/countries.yml"),
        "opentp: 2026-11\ndict:\n  type: string\n  values: [GB, 3]\n",
    )
    .unwrap();
    fs::write(
        p.join("contracts/auth/login.yaml"),
        format!("\u{feff}{}", LOGIN.replace('\n', "\r\n")),
    )
    .unwrap();
    fs::write(
        p.join("contracts/auth/bad.yaml"),
        "---\nopentp: 2026-11\n---\ninvalid: true\n",
    )
    .unwrap();
    fs::write(p.join("contracts/other.yaml"), "plain").unwrap();
    let mut args = vec![
        "validate",
        "--json",
        "--offline",
        "--cli-config",
        "tool.yml",
    ];
    let plain = run(p, &args, 1);
    args.push("--locations");
    let mut located = run(p, &args, 1);
    let at = |path: &str| {
        let row = located["errors"]
            .as_array()
            .unwrap()
            .iter()
            .chain(located["warnings"].as_array().unwrap())
            .find(|r| r["path"] == path)
            .unwrap_or_else(|| panic!("{path} in {located}"));
        assert!(row["code"].is_string());
        row["location"].clone()
    };
    assert_eq!(
        at("keygen.template"),
        json!({"file":"tool.yml","segments":["keygen","template"],"line":2,"column":10})
    );
    assert_eq!(
        at("dict.values[1]"),
        json!({"file":"lookup/countries.yml","segments":["dict","values",1],"line":4,"column":16})
    );
    assert_eq!(
        at("event.aliases[0].key"),
        json!({"file":"contracts/auth/login.yaml","segments":["event","aliases",0,"key"],"line":5,"column":8})
    );
    assert_eq!(
        at("payload.web.v1.0.schema.scope.x[0].value"),
        json!({"file":"contracts/auth/login.yaml","segments":["event","payload","v1.0","schema","scope.x[0]","value"],"line":11,"column":44})
    );
    assert_eq!(
        at("spec.events.payload.schema.channel.checks.external-proof")["file"],
        "opentp.yml"
    );
    assert_eq!(
        at("spec.targets.all.schema.shared.checks.custom")["line"],
        20
    );
    assert_eq!(
        at(""),
        json!({"file":"contracts/auth/bad.yaml","segments":[]})
    );
    assert!(
        located["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["location"] == json!({"file":"contracts/other.yaml","segments":[]}))
    );
    for group in ["errors", "warnings"] {
        for row in located[group].as_array_mut().unwrap() {
            let obj = row.as_object_mut().unwrap();
            obj.remove("code");
            obj.remove("location");
        }
    }
    assert_eq!(plain, located);
    let other = tempfile::tempdir().unwrap();
    let external = other.path().join("outside.yml");
    fs::copy(p.join("tool.yml"), &external).unwrap();
    args[4] = external.to_str().unwrap();
    let located = run(p, &args, 1);
    let settings = located["errors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["path"] == "keygen.template")
        .unwrap();
    assert!(settings.get("location").is_none());
}

#[test]
fn diff_preserves_prior_sources_and_marks_each_side_including_deletions() {
    let base = fixture("recognizedHits");
    let head = fixture("widenedHits");
    let mut args = vec![
        "diff",
        "--json",
        "--base-dir",
        base.path().to_str().unwrap(),
        "--fail-on",
        "new-overlap",
    ];
    let plain = run(head.path(), &args, 1);
    args.push("--locations");
    let mut located = run(head.path(), &args, 1);
    for row in located["changes"].as_array_mut().unwrap() {
        for side in ["before", "after"] {
            let point = row
                .as_object_mut()
                .unwrap()
                .remove(&format!("{side}Location"))
                .unwrap();
            let source = &row[format!("{side}Source")];
            assert_eq!(source["file"], point["file"]);
            assert_eq!(source["segments"], point["segments"]);
            assert_eq!(point["line"], 1);
            assert!(point["column"].as_u64().unwrap() > 1);
        }
    }
    for pair in located["newOverlaps"].as_array_mut().unwrap() {
        let sites = pair.as_object_mut().unwrap().remove("locations").unwrap();
        for (k, v) in pair["keys"]
            .as_array()
            .unwrap()
            .iter()
            .zip(sites.as_array().unwrap())
        {
            let file = head.path().join(v["file"].as_str().unwrap());
            let doc: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
            assert_eq!(doc["event"]["key"], *k);
            assert_eq!(v["segments"], json!(["event", "key"]));
        }
    }
    assert_eq!(located, plain);
    fs::remove_file(head.path().join("events/auth/partner.yaml")).unwrap();
    let data = run(head.path(), &args, 0);
    assert!(
        data["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |row| row["beforeLocation"]["file"] == "events/auth/partner.yaml"
                    && row.get("afterLocation").is_none()
            )
    );
}

#[test]
fn locations_are_opt_in_for_two_json_commands_only() {
    let dir = fixture("recognizedHits");
    for args in [
        &["validate", "--locations"][..],
        &["validate", "--json", "--locations", "--fix"],
        &["fix", "--json", "--locations"],
        &["diff", "--format", "markdown", "--locations"],
        &["overlap", "--json", "--locations"],
        &["generate", "json", "--locations"],
    ] {
        let (_, err) = invoke(dir.path(), args, b"", 2);
        assert!(err.contains("--locations"));
    }
}
