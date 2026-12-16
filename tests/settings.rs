use opentp::{SPEC_VERSION, cli::Options, config::settings::*, diagnostics::Log, model::*, parser};
use serde_json::{Value, json};
use std::fs;

#[test]
fn discovery_and_precedence() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let a = dir.join(LABEL);
    let b = dir.join("opentp.cli.yml");
    assert_eq!(find(dir, None).unwrap(), None);
    let log = Log::new("", false).unwrap();
    assert!(load(dir, None, None, log).unwrap().path.is_none());
    fs::write(&b, "opentp: 2026-09\n").unwrap();
    assert_eq!(find(dir, None).unwrap().as_ref(), Some(&b));
    let full = include_str!("../src/cliconfig/index.spec.ts")
        .split_once("const FULL = `")
        .unwrap()
        .1
        .split_once("`;")
        .unwrap()
        .0
        .replace("\u{24}{cliRange()}", ">=0.11 <0.12")
        .replace("\\$", "$");
    fs::write(&a, full).unwrap();
    assert_eq!(
        find(dir, None).unwrap_err(),
        format!(
            "Both opentp.cli.yaml and opentp.cli.yml exist in {}; keep one",
            dir.display()
        )
    );
    assert_eq!(find(dir, Some(&a)).unwrap().as_ref(), Some(&a));
    let child = dir.join("child");
    fs::create_dir(&child).unwrap();
    assert!(find(&child, None).unwrap().is_none());
    assert!(
        find(dir, Some(std::path::Path::new("not-a-settings-file.yaml")))
            .unwrap_err()
            .ends_with(&format!(
                "{}{}not-a-settings-file.yaml",
                std::env::current_dir().unwrap().display(),
                std::path::MAIN_SEPARATOR
            ))
    );
    fs::remove_file(b).unwrap();
    let settings = load(dir, None, Some(SPEC_VERSION), log).unwrap();
    assert_eq!(settings.path, Some(a));
    assert_eq!(settings.dir, dir);
    let v = &settings.value;
    assert_eq!(v["opentp"], "2026-09");
    assert_eq!(
        v["checks"]["bindings"]["usr-prefix"],
        json!({"rule":"starts-with","params":"usr_"})
    );
    assert_eq!(v["generate"]["run"][1]["target"], "web");
    assert_eq!(v["generate"]["run"][1]["events"]["area"], "auth");
    assert_eq!(v["x-acme-team"], "analytics");
    for (name, expected) in [("keygen", "transforms"), ("generate", "generators")] {
        assert_eq!(
            settings.dir.join(text(&v[name]["plugins"][0])),
            dir.join(expected)
        )
    }
    assert_eq!(groups(v), GROUPS);
    assert_eq!(groups(&Value::Null), GROUPS);
    for rule in ["unknownCheck", "overlap"] {
        assert_eq!(severity(&Value::Null, &[], rule), Severity::Warning);
        assert_eq!(severity(v, &["overlap".into()], rule), Severity::Error);
    }
    assert_eq!(severity(v, &[], "unknownCheck"), Severity::Error);
    assert_eq!(severity(v, &[], "overlap"), Severity::Warning);
    assert!(!Options::plugins_allowed(false, None));
    assert!(Options::plugins_allowed(true, None));
    assert!(Options::plugins_allowed(false, Some("1")));
    assert!(!Options::plugins_allowed(false, Some("true")));
}
#[test]
fn invalid_settings() {
    for (yaml, expected) in [
        (
            "keygens: {}",
            "keygens: Unknown key 'keygens' (extensions start with 'x-')",
        ),
        ("search: {}", "search: 'search' is not supported yet"),
        (
            "cli: '>=0.10'",
            "opentp: Invalid input: expected string, received undefined",
        ),
        (
            "opentp: '2026'",
            "opentp: Expected an OpenTrackPlan version YYYY-MM",
        ),
        (
            "keygen: {transforms: {}}",
            "keygen.template: Invalid input: expected string, received undefined",
        ),
        (
            "mcp: {tools: [describe, write]}",
            r#"mcp.tools[1]: Invalid option: expected one of "describe"|"search"|"validate"|"generate""#,
        ),
        (
            "mcp: {tools: []}",
            "mcp.tools: List at least one tool group (describe, search, validate, generate), or leave out mcp.tools to serve all",
        ),
        (
            "mcp: {write: true}",
            "mcp.write: write tools are not supported yet",
        ),
        (
            "mcp: {write: 'no'}",
            "mcp.write: Invalid input: expected false",
        ),
        (
            "checks: {severity: {overlap: loud}}",
            r#"checks.severity.overlap: Invalid option: expected one of "off"|"warning"|"error""#,
        ),
        (
            "checks: {bindings: {1st: {rule: pattern}}}",
            "checks.bindings.1st: Invalid check id: it must start with a letter and contain only letters, digits, '_', '.' or '-'",
        ),
        (
            "generate: {run: [{output: x.json}]}",
            "generate.run[0].generator: Invalid input: expected string, received undefined",
        ),
        ("- a list", "expected a mapping with 'opentp'"),
        (
            "checks: {bindings: {email: {webhook: {method: POST}}}}",
            "checks.bindings.email.webhook.url: Invalid input: expected string, received undefined",
        ),
        (
            "tracker: {type: unknown}",
            "tracker.type: Expected type snowplow, ga4, amplitude, segment or generic",
        ),
    ] {
        let prefix =
            if yaml.starts_with("opentp:") || yaml.starts_with("cli:") || yaml.starts_with('-') {
                ""
            } else {
                "opentp: 2026-09\n"
            };
        let doc = parser::parse(&format!("{prefix}{yaml}\n")).unwrap();
        assert_eq!(
            check_shape(&doc, LABEL).unwrap_err(),
            format!("{LABEL}: {expected}"),
            "{yaml}"
        );
    }
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), "opentp: 2026-09\nkeygen: [\n").unwrap();
    let err = read_settings(file.path(), LABEL).unwrap_err();
    assert!(
        err.starts_with("opentp.cli.yaml: Invalid YAML at line ") && err.contains(", column "),
        "{}",
        err
    );
}
#[test]
fn versions() {
    let v = json!({"opentp":"2026-09","cli":">=0.10 <0.11"});
    check(&v, Some("2026-09"), "0.10.3", false).unwrap();
    check(&v, None, "0.10.0-rc.1", false).unwrap();
    let error = check(
        &json!({"opentp":"2026-08","cli":"^0.11"}),
        Some("2026-09"),
        "0.10.0",
        false,
    )
    .unwrap_err();
    assert_eq!(
        error,
        "opentp.cli.yaml: opentp: '2026-08' does not match the plan's opentp '2026-09' (opentp.yaml)\n✗ opentp.cli.yaml: cli: this plan needs opentp ^0.11, but this is opentp 0.10.0 (install a matching version, e.g. with OPENTP_VERSION)"
    );
    check(&json!({"opentp":"2026-08"}), None, "0.11.0", false).unwrap();
    assert!(
        range_problem(&json!("not a range"), "0.11.0", LABEL)
            .unwrap()
            .contains("not a valid version range")
    );
}
#[test]
fn published_schema() {
    let body = include_str!("../schemas/opentp.cli.schema.json");
    assert_eq!(
        body,
        fs::read_to_string("schemas/opentp.cli.schema.json").unwrap()
    );
    let schema: Value = serde_json::from_str(body).unwrap();
    assert_eq!(
        schema["$id"],
        "https://opentp.dev/schemas/cli/opentp.cli.schema.json"
    );
    assert_eq!(schema["$schema"], "http://json-schema.org/draft-07/schema#");
    assert_eq!(schema["patternProperties"], json!({"^x-":{}}));
    let properties = &schema["properties"];
    assert_eq!(
        properties["opentp"]["pattern"],
        "^[0-9]{4}-(0[1-9]|1[0-2])$"
    );
    assert!(properties["opentp"].get("const").is_none());
    let mcp = &properties["mcp"]["properties"];
    assert_eq!(mcp["tools"]["minItems"], 1);
    assert_eq!(mcp["write"]["const"], false);
    fn closed(node: &Value) {
        if node.get("properties").is_some() {
            assert_eq!(node["additionalProperties"], false)
        }
        for (_, v) in entries(node) {
            closed(v)
        }
        for v in array(node) {
            closed(v)
        }
    }
    closed(&schema);
}
#[test]
fn tracker_shape() {
    use opentp::config::tracker::paths::iglu;
    let check = |s: &str| {
        let doc = parser::parse(&format!("opentp: 2026-09\ntracker:\n{s}\n")).unwrap();
        check_shape(&doc, LABEL).map(|_| doc.value["tracker"].clone())
    };
    let tracker=check("  type: snowplow\n  event: iglu:com.acme/event/jsonschema/1-0-0\n  contexts: {dimensions: iglu:com.acme/dimensions/jsonschema/1-0-0}\n  map: {dimension_*: contexts.dimensions, application_id: atomic.app_id}\n  setBy: {app: [user_id], tracker: [platform]}\n  targets: {ios: {map: {device_is_webview: contexts.mobile_context.isWebview}, contexts: {mobile_context: iglu:com.acme/mobile_context/jsonschema/1-0-0}}}").unwrap();
    assert_eq!(tracker["type"], "snowplow");
    assert_eq!(tracker["map"]["dimension_*"], "contexts.dimensions");
    assert_eq!(
        tracker["targets"]["ios"]["contexts"]["mobile_context"],
        "iglu:com.acme/mobile_context/jsonschema/1-0-0"
    );
    for ty in ["ga4", "amplitude", "segment", "generic"] {
        let v=check(&format!("  type: {ty}\n  map: {{user_id: user_id}}\n  setBy: {{tracker: [platform]}}\n  targets: {{web: {{map: {{auth_method: auth}}}}}}")).unwrap();
        assert_eq!(v["type"], ty)
    }
    for (yaml, err) in [
        (
            "type: mixpanel",
            "tracker.type: Expected type snowplow, ga4, amplitude, segment or generic",
        ),
        (
            "map: {}",
            "tracker.type: Expected type snowplow, ga4, amplitude, segment or generic",
        ),
        (
            "type: generic\n  mapping: {}",
            "tracker: Unrecognized key: \"mapping\"",
        ),
        (
            "type: generic\n  setBy: {user: [user_id]}",
            "tracker.setBy: Unrecognized key: \"user\"",
        ),
        (
            "type: snowplow\n  targets: {ios: {setBy: {app: [user_id]}}}",
            "tracker.targets.ios: Unrecognized key: \"setBy\"",
        ),
        (
            "type: snowplow\n  targets: {ios: {event: x}}",
            "tracker.targets.ios: Unrecognized key: \"event\"",
        ),
        (
            "type: generic\n  map: {a: 1}",
            "tracker.map.a: Invalid input: expected string, received number",
        ),
        (
            "type: generic\n  setBy: {app: user_id}",
            "tracker.setBy.app: Invalid input: expected array, received string",
        ),
        (
            "[snowplow]",
            "tracker: Invalid input: expected object, received array",
        ),
    ] {
        assert_eq!(
            check(&format!("  {yaml}")).unwrap_err(),
            format!("{LABEL}: {err}")
        )
    }
    assert_eq!(check("  type: ga4\n  event: x\n  contexts: {dims: y}\n  targets: {web: {contexts: {dims: y}}}").unwrap()["event"],"x");
    for uri in [
        "iglu:com.acme/event/jsonschema/1-0-0",
        "iglu:com.acme-data/mobile_context/jsonschema/10-0-12",
    ] {
        assert!(iglu(uri))
    }
    for uri in [
        "iglu:com.acme/event/jsonschema/1-0",
        "iglu:com.acme/event/avro/1-0-0",
        "iglu:/event/jsonschema/1-0-0",
        "iglu:com acme/event/jsonschema/1-0-0",
        "com.acme/event/jsonschema/1-0-0",
        "iglu:com.acme/event/jsonschema/1-0-0\n",
    ] {
        assert!(!iglu(uri))
    }
}
