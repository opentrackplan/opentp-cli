//! Public, synthetic cases shared with opentp-spec. Every case is independent.
//! No checkout, network access, production installation or plan is required.
use opentp::{
    SPEC_VERSION as NOV, Spec,
    cli::{self, Options},
    config::plan::Plan,
    diagnostics::Log,
    generators,
    mcp::Store,
    model::{array, entries, strings, text},
    resolver::effective,
    validation::{
        Validator,
        fields::{deprecated, presence, value_problems},
        overlap::{predicates, value_token},
        schema::{self, File},
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command, sync::LazyLock};

static CORPUS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("data/spec-2026-11.json")).unwrap());
const EVENT: &str = "events/auth/login.yaml";
const TO: [&str; 2] = ["--to", NOV];
const APPROVE: &str = "--accept-required-values";

fn write(root: &Path, path: &str, data: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
fn save(root: &Path, file: &str, value: &Value) {
    if let Some(raw) = value.as_str() {
        write(root, file, raw)
    } else {
        write(root, file, format!("{value}\n"))
    }
}
fn fixture(id: &str) -> tempfile::TempDir {
    let case = array(&CORPUS["cases"])
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    for (name, doc) in entries(&case["files"]) {
        save(dir.path(), name, doc);
    }
    dir
}
fn output(root: &Path, args: &[&str], code: i32) -> (String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_opentp"));
    for key in [
        "OPENTP_ROOT",
        "OPENTP_LOG_LEVEL",
        "OPENTP_ALLOW_PLUGINS",
        "OPENTP_PLUGIN_RUNTIME",
    ] {
        command.env_remove(key);
    }
    let out = command.current_dir(root).args(args).output().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        out.status.code(),
        Some(code),
        "{args:?}\n{stdout}\n{stderr}"
    );
    (stdout, stderr)
}
fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let (stdout, _) = output(root, args, code);
    if stdout.trim().is_empty() {
        return Value::Null;
    }
    serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("{args:?}: {e}\n{stdout}"))
}
fn options(root: &Path) -> Options {
    Options {
        root: root.to_owned(),
        ..Default::default()
    }
}
fn quiet() -> Log {
    Log::new("fatal", false).unwrap()
}

#[test]
fn shared_schema_cases() {
    assert_eq!(CORPUS["specVersion"], NOV);
    assert!(array(&CORPUS["cases"]).len() >= 145);
    for case in array(&CORPUS["cases"]) {
        let mut failed = vec![];
        for (path, document) in entries(&case["files"]) {
            let file = if path == "opentp.yaml" {
                File::Plan
            } else if document.get("dict").is_some() {
                File::Dict
            } else {
                File::Event
            };
            let raw;
            let value = if let Some(source) = document.as_str() {
                raw = serde_json::from_str::<Value>(source).unwrap();
                &raw
            } else {
                document
            };
            if !schema::issues_in(Spec::November, file, value).is_empty() {
                failed.push(path.as_str());
            }
        }
        let mut expected = strings(&case["structural"]).collect::<Vec<_>>();
        expected.sort();
        failed.sort();
        assert_eq!(failed, expected, "{}", case["id"]);
    }
}

fn projection(plan: &Plan, case: &Value) {
    let e = &case["expect"];
    if e.is_null() || e.get("skipped").is_some() {
        return;
    }
    let event = &plan.events[0];
    let payload = generators::payload(plan, event);
    let id = &case["id"];
    if let Some(taxonomy) = e.get("taxonomy") {
        assert_eq!(event.taxonomy, *taxonomy, "{id}");
    }
    if let Some(targets) = e.get("targets") {
        assert_eq!(
            json!(entries(&payload).map(|(k, _)| k).collect::<Vec<_>>()),
            *targets,
            "{id}"
        );
    }
    if let Some(current) = e.get("current") {
        assert_eq!(payload["web"]["current"], *current, "{id}");
    }
    if let Some(versions) = e.get("versions") {
        let mut keys = entries(&payload["web"]["versions"])
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>();
        let mut expected = strings(versions).collect::<Vec<_>>();
        keys.sort();
        expected.sort();
        assert_eq!(keys, expected, "{id}");
    }
    for (target, fields) in entries(&e["values"]) {
        for (field, expected) in entries(fields) {
            assert_eq!(payload[target]["fields"][field]["value"], *expected, "{id}");
        }
    }
    if let Some(name) = e["omittedExample"].as_str() {
        let field = &payload["web"]["fields"][name];
        assert!(
            field.is_object() && field.get("example").is_none(),
            "{id}: {field}"
        );
    }
    for hit in array(&e["hits"]) {
        check_hit(plan, hit);
    }
}

/// The corpus uses scalar fields without external bindings. Exercise the
/// actual recognition predicate and then test presence, types and bounds.
fn check_hit(p: &Plan, case: &Value) {
    let id = text(&case["target"]);
    let hit = &case["hit"];
    let mut recognized = vec![];
    let mut valid = vec![];
    for e in &p.events {
        let resolved = e.resolved(&p.config, &p.dicts);
        let Some(t) = resolved.targets.get(id) else {
            continue;
        };
        let all = predicates(e, &p.config, &p.bases, &p.dicts);
        for term in &all[id] {
            if !term
                .predicate
                .constrained
                .iter()
                .all(|(k, set)| set.contains(&value_token(&hit[k])))
            {
                continue;
            }
            let key = json!([e.key, t.versioned.then_some(&term.version)]);
            recognized.push(key.clone());
            let v = &t.versions[&term.version];
            let exempt = v.meta.as_ref().is_some_and(deprecated);
            let fields = effective(v, &p.bases[id], &p.dicts);
            if fields.iter().all(|(&name, item)| {
                let field = &item.field;
                let value = &hit[name];
                assert!(!field["checks"].is_object() && field["type"] != "array");
                if value.is_null() {
                    field["required"] != true && presence(field, !exempt).is_none()
                } else {
                    value_problems(value, field, &p.dicts).is_empty()
                }
            }) {
                valid.push(key);
            }
        }
    }
    for (mut actual, expected) in [(recognized, "recognized"), (valid, "valid")] {
        actual.sort_by_key(Value::to_string);
        let mut wanted = array(&case[expected]).to_vec();
        wanted.sort_by_key(Value::to_string);
        assert_eq!(actual, wanted, "{} {expected}", case["name"]);
    }
}

#[test]
fn shared_semantics_and_effective_outputs() {
    for case in array(&CORPUS["cases"]) {
        let id = text(&case["id"]);
        let root = fixture(id);
        let expected = text(&case["result"]);
        let plan = cli::open(&options(root.path()), quiet());
        let plan = match plan {
            Err(message)
                if expected == "structure"
                    && strings(&case["structural"]).any(|p| p == "opentp.yaml") =>
            {
                assert!(message.contains("opentp"), "{id}: {message}");
                continue;
            }
            result => result.unwrap_or_else(|e| panic!("{id}: {e}")),
        };
        let validator = Validator::new(&plan, &[], false);
        let issues = validator.all();
        let errors = issues.iter().filter(|i| i.is_error()).collect::<Vec<_>>();
        let blocked = generators::load_errors(&plan, &validator.tracker);
        if let Some(token) = case["expect"]["exactInteger"].as_str() {
            assert!(
                errors
                    .iter()
                    .any(|e| e.message.contains("precision") && e.message.contains(token)),
                "{id}: {errors:?}"
            );
            assert!(!blocked.is_empty());
            continue;
        }
        assert_eq!(errors.is_empty(), expected == "valid", "{id}: {errors:?}");
        assert_eq!(blocked.is_empty(), errors.is_empty(), "{id}: {blocked:?}");
        if expected == "valid" {
            if let Some(skipped) = case["expect"].get("skipped") {
                assert_eq!(
                    json!(
                        issues
                            .iter()
                            .filter(|i| i.rule.as_deref() == Some("unmatchedEventPath"))
                            .map(|i| format!("events/{}", i.event))
                            .collect::<Vec<_>>()
                    ),
                    *skipped
                );
            }
            if let Some(overlap) = case["expect"]["overlap"].as_bool() {
                assert_eq!(
                    issues.iter().any(|i| i.rule.as_deref() == Some("overlap")),
                    overlap,
                    "{id}"
                );
            }
            projection(&plan, case);
        } else if expected != "structure" {
            assert!(
                errors.iter().any(|i| i.rule.as_deref() == Some(expected)),
                "{id} needs {expected}: {errors:?}"
            );
        }
    }
}
fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let file = entry.unwrap().path();
            if file.is_dir() {
                dirs.push(file);
            } else {
                files.insert(
                    opentp::config::files::slash(file.strip_prefix(root).unwrap()),
                    fs::read(file).unwrap(),
                );
            }
        }
    }
    files
}

fn september(id: &str) -> tempfile::TempDir {
    let dir = fixture(id);
    for (path, data) in snapshot(dir.path()) {
        write(
            dir.path(),
            &path,
            String::from_utf8(data)
                .unwrap()
                .replace("2026-11", "2026-09"),
        );
    }
    dir
}

fn migrate(root: &Path, flags: &[&str], code: i32) -> Value {
    run(root, &[&["migrate", "--json"][..], flags].concat(), code)
}

#[test]
fn explicit_upgrade_preserves_headers_source_and_exclusions() {
    let dir = september("compatibleDictionary");
    let root = dir.path();
    let file = fs::read_to_string(root.join(EVENT)).unwrap();
    let doc: Value = serde_json::from_str(&file).unwrap();
    let yaml = format!(
        "# Heading\r\nopentp: '2026-09' # header\r\nx-tool: &a [1, 2]\r\nx-copy: *a\r\nevent: {}\r\n",
        doc["event"]
    );
    write(root, EVENT, yaml);
    write(
        root,
        "opentp.cli.yml",
        "opentp: \"2026-09\"\n# keep this pin\ncli: \">=0.12 <0.13\"\n",
    );
    write(root, "events/lost.yml", [0xff, 0x1]);
    let unchanged = migrate(root, &["--check"], 0);
    assert_eq!(unchanged["summary"]["changed"], 0);
    assert!(unchanged.get("steps").is_none());
    write(root, "templates/another.yaml", "opentp: 2026-01\nbroken: [");
    let before = snapshot(root);
    let preview = migrate(root, &["--to=2026-11", "--dry-run"], 0);
    assert_eq!(preview["summary"]["ready"], true);
    assert_eq!(preview["summary"]["changed"], 4);
    assert_eq!(preview["steps"], json!([{"from":"2026-09","to":NOV}]));
    assert_eq!(preview["summary"]["written"], false);
    assert_eq!(preview["blockers"], json!([]));
    let pending = migrate(root, &["--to", NOV, "--check"], 1);
    assert_eq!(preview["inventory"], pending["inventory"]);
    assert_eq!(pending["summary"]["ready"], true);
    assert_eq!(before, snapshot(root));
    let written = migrate(root, &TO, 0);
    assert_eq!(written["summary"]["written"], true);
    assert_eq!(preview["inventory"], written["inventory"]);
    assert_eq!(array(&written["inventory"]).len(), 6);
    let after = snapshot(root);
    for (name, data) in before {
        if matches!(name.as_str(), "events/lost.yml" | "templates/another.yaml") {
            assert_eq!(after[&name], data);
        } else {
            assert_eq!(
                after[&name],
                String::from_utf8(data)
                    .unwrap()
                    .replace("2026-09", NOV)
                    .as_bytes(),
                "{name}"
            );
        }
    }
    for flags in [&[][..], &TO[..], &["--check"][..]] {
        let repeated = migrate(root, flags, 0);
        assert_eq!(repeated["summary"]["from"], NOV);
        assert_eq!(repeated["summary"]["to"], NOV);
        assert_eq!(repeated["summary"]["written"], false);
        assert_eq!(repeated["changed"], json!([]));
    }
    assert_eq!(after, snapshot(root));
    assert_eq!(run(root, &["validate", "--json"], 0)["events"], 1);
}

fn january() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "opentp.yaml",
        r#"opentp: "2026-01"
info: { title: Route, version: '2026-01' }
spec:
  paths:
    events: { root: /events, template: '{area}/{name}.yaml' }
  events:
    taxonomy:
      area: {title: Area, type: string}
      name: {title: Name, type: string}
    x-opentp:
      keygen: { template: '{area}::{name}' }
    payload:
      targets: { all: [web, ios] }
      schema:
        action: {type: string, required: true}
        method: {type: string, required: false}
"#,
    );
    write(
        dir.path(),
        EVENT,
        "opentp: 2026-01\nevent:\n  key: auth::login\n  taxonomy: {} # retained\n  payload:\n    schema:\n      action: {value: login}\n      method: {value: email}\n",
    );
    dir
}

#[test]
fn january_uses_one_review_and_matches_the_staged_route() {
    let copy = january();
    let root = copy.path();
    let before = snapshot(root);
    for flags in [
        &TO[..],
        &["--to", NOV, "--dry-run"][..],
        &["--to", NOV, "--check"][..],
    ] {
        let result = migrate(root, flags, 1);
        assert_eq!(result["summary"]["ready"], false, "{result}");
        assert_eq!(result["summary"]["written"], false);
        assert_eq!(
            result["steps"],
            json!([{"from":"2026-01","to":"2026-09"},{"from":"2026-09","to":NOV}])
        );
        assert_eq!(
            result["presenceChanges"][0]["targets"],
            json!(["web", "ios"])
        );
        assert_eq!(result["presenceChanges"][0]["field"], "method");
        assert_eq!(before, snapshot(root));
    }
    let approved = migrate(root, &["--to", NOV, APPROVE], 0);
    assert_eq!(approved["summary"]["written"], true);
    assert_eq!(approved["created"][0]["kind"], "cli-config");
    let other = january();
    migrate(other.path(), &[APPROVE], 0);
    let staged = migrate(other.path(), &TO, 0);
    let setting = "opentp.cli.yaml";
    assert!(
        array(&approved["warnings"])
            .iter()
            .all(|w| w["path"] != "cli")
    );
    assert!(
        array(&staged["warnings"])
            .iter()
            .any(|w| w["path"] == "cli")
    );
    let direct = fs::read_to_string(root.join(setting)).unwrap();
    let preserved = fs::read_to_string(other.path().join(setting)).unwrap();
    assert!(direct.contains("cli: \">=0.12.2 <0.13\""));
    assert!(preserved.contains("cli: \">=0.12 <0.13\""));
    // A user making the intermediate upgrade must review the existing range.
    write(
        other.path(),
        setting,
        preserved.replacen(">=0.12 <0.13", ">=0.12.2 <0.13", 1),
    );
    assert_eq!(snapshot(root), snapshot(other.path()));
    assert_eq!(
        run(root, &["generate", "json"], 0)["info"]["version"],
        "2026-01"
    );
    assert_eq!(migrate(root, &["--check"], 0)["summary"]["changed"], 0);
}

#[test]
fn january_item_replacement_cannot_silently_inherit_bounds() {
    let copy = january();
    let root = copy.path();
    let config = fs::read_to_string(root.join("opentp.yaml")).unwrap();
    write(
        root,
        "opentp.yaml",
        format!("{config}        tags: {{type: array, items: {{type: string, minLength: 4}}}}\n"),
    );
    let source = fs::read_to_string(root.join(EVENT)).unwrap();
    write(
        root,
        EVENT,
        format!("{source}      tags: {{type: array, items: {{type: string}}}}\n"),
    );
    let before = snapshot(root);
    for mode in [vec![], vec!["--dry-run"], vec!["--check"]] {
        let report = migrate(root, &[&TO[..], &[APPROVE], &mode].concat(), 1);
        let paths = array(&report["blockers"])
            .iter()
            .filter_map(|row| row["path"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                "payload.web.schema.tags.items",
                "payload.ios.schema.tags.items"
            ],
            "{report}"
        );
        assert_eq!(report["summary"]["written"], false);
        assert_eq!(snapshot(root), before);
    }
    // An explicit choice in January now agrees with inheritance on both targets.
    write(
        root,
        EVENT,
        format!("{source}      tags: {{type: array, items: {{type: string, minLength: 2}}}}\n"),
    );
    assert_eq!(
        migrate(root, &["--to", NOV, APPROVE], 0)["summary"]["written"],
        true
    );
    let result = run(root, &["generate", "json"], 0);
    for target in ["web", "ios"] {
        assert_eq!(
            result["events"][0]["effectivePayload"][target]["fields"]["tags"]["items"]["minLength"],
            2
        );
    }
}

#[test]
fn blockers_never_write_and_cannot_be_waived_by_presence_approval() {
    for id in [
        "shadow",
        "sameAlias",
        "selfRef",
        "duplicateExt",
        "fragmentShared",
        "bounds",
        "ignoredContradiction",
        "templatePathVsFile",
        "unknownDictionary",
        "missingEventVersion",
        "numberBoundary",
        "missingReplacement",
    ] {
        let dir = september(id);
        let before = snapshot(dir.path());
        for mode in [vec![], vec!["--dry-run"], vec!["--check"]] {
            let blocked = migrate(dir.path(), &[&TO[..], &[APPROVE], &mode].concat(), 1);
            assert!(!array(&blocked["blockers"]).is_empty(), "{id}: {blocked}");
            assert_eq!(blocked["summary"]["ready"], false);
            assert_eq!(blocked["summary"]["written"], false);
            assert_eq!(before, snapshot(dir.path()), "{id}");
        }
    }
}

#[test]
fn audit_records_exception_scope_and_stale_examples() {
    let dir = september("ignoreTarget");
    let report = migrate(dir.path(), &["--dry-run", "--to", NOV], 0);
    assert_eq!(array(&report["exceptions"][0]["coverage"]).len(), 2);
    let dir = september("exampleRefined");
    let report = migrate(dir.path(), &["--dry-run", "--to", NOV], 0);
    assert!(text(&report["semanticChanges"][0]["path"]).ends_with("code.example"));
    assert_eq!(report["summary"]["ready"], true);
    let dir = september("baseline");
    let root = dir.path();
    let setting = "opentp: 2026-09\ncli: '<0.10'\n";
    write(root, "opentp.cli.yaml", setting);
    let before = snapshot(root);
    assert_eq!(migrate(root, &TO, 1)["summary"]["ready"], false);
    assert_eq!(before, snapshot(root));
    write(root, "opentp.cli.yaml", "opentp: 2026-09\n");
    let mut doc: Value = serde_json::from_slice(&before[EVENT]).unwrap();
    doc["event"]["ignore"] = json!([{"path":"opentp","reason":"Original reason"}]);
    save(root, EVENT, &doc);
    let report = migrate(root, &TO, 0);
    assert_eq!(report["exceptions"][0]["status"], "obsolete");
    assert!(
        fs::read_to_string(root.join(EVENT))
            .unwrap()
            .contains("Original reason")
    );
}

#[test]
fn decimal_precision_and_strict_headers_gate_every_writer() {
    let dir = fixture("numberBoundary");
    let root = dir.path();
    let out = run(root, &["validate", "--json"], 1);
    assert!(out["errors"].to_string().contains("9007199254740993"));
    run(root, &["generate", "json", "--output", "out.json"], 1);
    assert!(!root.join("out.json").exists());
    let dir = fixture("quotedId");
    let out = run(dir.path(), &["generate", "json"], 0);
    assert_eq!(
        out["events"][0]["effectivePayload"]["web"]["fields"]["code"]["value"],
        "9007199254740993"
    );
    let dir = fixture("missingEventVersion");
    let root = dir.path();
    write(
        root,
        "opentp.cli.yaml",
        "opentp: 2026-11\nkeygen: {template: '{area}::{name}'}\n",
    );
    let before = snapshot(root);
    run(root, &["fix", "--json"], 1);
    run(root, &["generate", "json", "--output", "out.json"], 1);
    assert_eq!(before, snapshot(root));
    write(root, "opentp.cli.yaml", "cli: '>=0.12'\n");
    run(root, &["validate"], 2);
    write(root, "opentp.cli.yaml", "opentp: 2026-09\n");
    run(root, &["validate"], 2);
}

#[test]
fn import_fix_application_and_mcp_share_the_root_profile() {
    let dir = fixture("missingTaxonomy");
    let root = dir.path();
    write(
        root,
        "opentp.cli.yaml",
        "opentp: 2026-11\nkeygen: {template: '{area}::{name}'}\n",
    );
    run(root, &["fix", "--json"], 0);
    let text = fs::read_to_string(root.join(EVENT)).unwrap();
    assert!(text.contains("auth::login"));
    assert!(!text.contains("taxonomy"));
    write(
        root,
        "batch.yaml",
        "opentp: 2026-11\nevent:\n  key: auth::signup\n  payload: {schema: {code: {value: signup}}}\n",
    );
    let report = run(root, &["import", "batch.yaml", "--json"], 0);
    assert_eq!(report["written"], true);
    assert_eq!(run(root, &["validate", "--json"], 0)["events"], 2);
    let file = "events/auth/signup.yaml";
    assert_eq!(
        fs::read(root.join(file)).unwrap(),
        fs::read(root.join("batch.yaml")).unwrap()
    );
    write(
        root,
        "stale.yaml",
        "opentp: 2026-09\nevent:\n  key: auth::signup\n  taxonomy: {}\n  ignore: [{path: opentp}]\n  payload: {schema: {code: {value: signup}}}\n",
    );
    let before = snapshot(root);
    run(root, &["import", "stale.yaml", "--json", "--force"], 1);
    assert_eq!(before, snapshot(root));
    write(root, "app/opentp.cli.yaml", "opentp: 2026-11\nplan: ..\n");
    let before = snapshot(root);
    for explicit in [false, true] {
        let report = opentp::migrate::migrate_to(
            &root.join("app"),
            None,
            opentp::migrate::Mode::Write,
            false,
            explicit,
        );
        assert_eq!(report.exit_code, 2);
        assert!(
            report
                .usage_error
                .unwrap()
                .contains("migrate edits the plan repository")
        );
        assert_eq!(snapshot(root), before);
    }
    assert_eq!(
        run(&root.join("app"), &["generate", "json"], 0)["opentp"],
        NOV
    );
    write(root, "app/opentp.cli.yaml", "opentp: 2026-09\nplan: ..\n");
    run(&root.join("app"), &["validate"], 2);
    let (mut store, groups) = Store::start(&options(root), quiet()).unwrap();
    let snap = store.current().unwrap();
    assert_eq!(
        snap.call(groups, "describe_plan", &json!({})).unwrap()["opentp"],
        NOV
    );
    let draft = snap
        .call(
            groups,
            "validate_event_draft",
            &json!({"path":file,"yaml":fs::read_to_string(root.join("stale.yaml")).unwrap()}),
        )
        .unwrap();
    assert_eq!(draft["valid"], false);
    let dir = fixture("versionSentinel");
    let (mut store, groups) = Store::start(&options(dir.path()), quiet()).unwrap();
    let data = store
        .current()
        .unwrap()
        .call(
            groups,
            "get_event",
            &json!({"key":"login","version":"__unversioned__"}),
        )
        .unwrap();
    assert_eq!(data["payload"][0]["current"], "__unversioned__");
}

#[test]
fn proposed_keys_must_preserve_aliases_and_successors() {
    let settings = "opentp: 2026-11\nkeygen: {template: '{area}::{name}'}\n";
    let dir = fixture("validReplacement");
    let root = dir.path();
    write(root, "opentp.cli.yaml", settings);
    let before = snapshot(root);
    let report = run(root, &["fix", "--json"], 1);
    assert!(
        array(&report["errors"])
            .iter()
            .any(|e| e["rule"] == "replacement"),
        "{report}"
    );
    assert_eq!(before, snapshot(root));

    let dir = fixture("uniqueAlias");
    let root = dir.path();
    write(root, "opentp.cli.yaml", settings);
    let mut event: Value = serde_json::from_slice(&fs::read(root.join(EVENT)).unwrap()).unwrap();
    event["event"]["aliases"][0]["key"] = json!("auth::login");
    save(root, EVENT, &event);
    let before = snapshot(root);
    let report = run(root, &["fix", "--json"], 1);
    assert!(
        array(&report["errors"])
            .iter()
            .any(|e| e["rule"] == "historyAlias"),
        "{report}"
    );
    assert_eq!(before, snapshot(root));

    event["event"]["key"] = json!("auth::login");
    event["event"]["aliases"][0]["key"] = json!("auth::signup");
    save(root, EVENT, &event);
    run(root, &["validate", "--json"], 0);
    write(
        root,
        "batch.yaml",
        "opentp: 2026-11\nevent:\n  key: auth::signup\n  payload: {schema: {code: {value: signup}}}\n",
    );
    let before = snapshot(root);
    let report = run(root, &["import", "batch.yaml", "--force", "--json"], 1);
    assert!(
        report["errors"].to_string().contains("auth::signup"),
        "{report}"
    );
    assert_eq!(before, snapshot(root));
}

#[test]
fn legacy_profile_is_unchanged_and_never_chosen_for_a_newer_root() {
    for id in [
        "shadow",
        "bounds",
        "ignoreVersion",
        "sameAlias",
        "templatePathVsFile",
    ] {
        let dir = september(id);
        assert_eq!(
            run(dir.path(), &["validate", "--json"], 0)["success"],
            true,
            "{id}"
        );
    }
    let dir = fixture("baseline");
    let root = dir.path();
    let before = snapshot(root);
    for args in [
        vec!["validate", "--to", NOV],
        vec!["migrate", "--to", "2026-09"],
        vec!["migrate", "--to", NOV, "--to", NOV],
        vec!["migrate", "--to", "2027-01"],
    ] {
        run(root, &args, 2);
    }
    assert_eq!(before, snapshot(root));
    assert_eq!(migrate(root, &[], 0)["summary"]["to"], NOV);
    write(root, "opentp.yaml", "opentp: 2027-01\n");
    run(root, &["validate"], 2);
    run(root, &["migrate", "--to", NOV], 2);
}
#[test]
fn nested_roots_and_selected_settings_have_one_owner() {
    let dir = fixture("missingTaxonomy");
    let root = dir.path();
    let mut config: Value =
        serde_json::from_slice(&fs::read(root.join("opentp.yaml")).unwrap()).unwrap();
    config["spec"]["paths"]["dictionaries"] = json!({"root":"/events/dicts"});
    save(root, "opentp.yaml", &config);
    let params = ["--cli-config", "events/tools/local.yaml", "--json"];
    write(root, "events/tools/local.yaml", "opentp: 2026-11\n");
    write(
        root,
        "events/dicts/codes.yaml",
        "opentp: 2026-11\ndict:\n  type: string\n  values: [login]\n",
    );
    let validate = [&["validate"][..], &params].concat();
    let report = run(root, &validate, 0);
    assert_eq!(report["events"], 1);
    for (area, name) in [("dicts", "codes"), ("dicts", "new"), ("tools", "local")] {
        save(
            root,
            "batch.yaml",
            &json!({"opentp":NOV, "event":{
                "key":"new","taxonomy":{"area":area,"name":name}, "payload":{"schema":{"code":{"value":"new"}}}
            }}),
        );
        let before = snapshot(root);
        let report = run(
            root,
            &[&["import", "batch.yaml", "--force"][..], &params].concat(),
            1,
        );
        assert!(
            report.to_string().contains("reserved for dictionaries"),
            "{report}"
        );
        assert_eq!(snapshot(root), before);
    }
    config["spec"]["paths"]["dictionaries"]["root"] = "/events/.".into();
    save(root, "opentp.yaml", &config);
    assert!(
        run(root, &validate, 1)
            .to_string()
            .contains("roots must be distinct")
    );
    let bad = migrate(
        root,
        &["--check", "--cli-config", "events/tools/local.yaml"],
        1,
    );
    assert_eq!(bad["summary"]["ready"], false);
}

#[test]
fn interrupted_and_ambiguous_migrations_stop_before_writing() {
    let dir = september("compatibleDictionary");
    let root = dir.path();
    fs::rename(root.join("events"), root.join("renamed")).unwrap();
    let before = snapshot(root);
    let report = migrate(root, &TO, 1);
    assert_eq!(report["summary"]["from"], "2026-09");
    assert_eq!(report["summary"]["ready"], false);
    assert_eq!(snapshot(root), before);

    let dir = january();
    let root = dir.path();
    let config = fs::read_to_string(root.join("opentp.yaml"))
        .unwrap()
        .replace(
            "title: Area, type: string",
            "title: Area, type: string, enum: []",
        );
    write(root, "opentp.yaml", config);
    let before = snapshot(root);
    let blocked = migrate(root, &["--to", NOV, "--accept-required-values"], 1);
    assert!(
        array(&blocked["blockers"])
            .iter()
            .any(|e| e["path"] == "spec.events.taxonomy.area.enum"),
        "{blocked}"
    );
    assert_eq!(snapshot(root), before);

    let dir = september("compatibleDictionary");
    let root = dir.path();
    write(root, "opentp.cli.yaml", "opentp: 2026-11\n");
    let before = snapshot(root);
    let mixed = migrate(root, &TO, 1);
    assert!(mixed["blockers"].to_string().contains("2026-09"));
    assert_eq!(snapshot(root), before);
}

#[test]
fn linked_files_cannot_redirect_a_reviewed_migration() {
    let dir = september("compatibleDictionary");
    let root = dir.path();
    let alias = root.join("events/skip.yaml");
    fs::hard_link(root.join(EVENT), &alias).unwrap();
    let before = snapshot(root);
    let result = migrate(root, &TO, 1);
    assert!(!array(&result["blockers"]).is_empty());
    assert_eq!(snapshot(root), before);
    #[cfg(unix)]
    {
        fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(root.join(EVENT), root.join("copy.yml")).unwrap();
        let before = snapshot(root);
        let result = migrate(root, &TO, 1);
        assert!(result["blockers"].to_string().contains("symbolic link"));
        assert_eq!(snapshot(root), before);
    }
}

#[test]
fn version_help_and_errors_identify_both_readers() {
    let dir = fixture("baseline");
    let root = dir.path();
    let (version, _) = output(root, &["--version"], 0);
    assert_eq!(
        version,
        format!(
            "opentp v{} (spec 2026-11)\nSchemas: https://opentp.dev/schemas/2026-11\nAlso reads: 2026-09\n",
            opentp::VERSION
        )
    );
    let (help, _) = output(root, &["--help"], 0);
    for text in [
        "(spec 2026-11)",
        "Also reads: 2026-09",
        "2026-01 to 2026-09 by default",
        "--to 2026-11",
    ] {
        assert!(help.contains(text), "{text}");
    }
    assert!(!help.contains("draft"));
    let (_, err) = output(root, &["migrate", "--to", "2026-12"], 2);
    assert!(err.contains("Use --to 2026-11"), "{err}");
    let file = fs::read_to_string(root.join(EVENT)).unwrap();
    for other in ["2026-01", "2026-09", "2026-12"] {
        write(root, EVENT, file.replace(NOV, other));
        let before = snapshot(root);
        let invalid = run(root, &["validate", "--json"], 1);
        assert!(
            invalid["errors"].to_string().contains("2026-11"),
            "{invalid}"
        );
        assert_eq!(migrate(root, &TO, 1)["summary"]["written"], false);
        assert_eq!(before, snapshot(root));
    }
    for other in ["2026-01", "2026-12", "2027-01"] {
        write(root, "opentp.yaml", format!("opentp: {other}\n"));
        let (_, err) = output(root, &["validate"], 2);
        for version in [other, "2026-09", NOV] {
            assert!(err.contains(version), "{err}");
        }
        if other == "2026-01" {
            assert!(err.contains("opentp migrate --to 2026-11"));
        }
    }
}

#[test]
fn existing_ranges_are_reviewed_without_rewriting_them() {
    let settings = "tools/selected.yaml";
    let args = ["--to", NOV, "--cli-config", settings];
    for (pin, warn) in [
        (">=0.12 <0.13", true),
        ("*", true),
        ("0.11.0 || ^0.12.2", true),
        (">0.12.1", false),
        (">=0.12.2 <0.13", false),
        (opentp::VERSION, false),
        ("", false),
    ] {
        let dir = september("baseline");
        let root = dir.path();
        let mut contents = "opentp: '2026-09'\n# repository policy\n".to_string();
        if !pin.is_empty() {
            contents.push_str(&format!("cli: \"{pin}\"\n"));
        }
        write(root, settings, &contents);
        let before = snapshot(root);
        let unchanged = migrate(root, &["--check", "--cli-config", settings], 0);
        assert!(array(&unchanged["warnings"]).is_empty());
        let check_warning = |r: &Value| {
            assert_eq!(r["summary"]["ready"], true, "{r}");
            assert_eq!(r["summary"]["warnings"], usize::from(warn), "{pin} {r}");
            if warn {
                let w = &r["warnings"][0];
                assert_eq!(w["file"], settings);
                assert_eq!(w["path"], "cli");
                for part in [pin, ">=0.12.2 <0.13", NOV] {
                    assert!(text(&w["message"]).contains(part), "{w}");
                }
            }
        };
        let preview = migrate(root, &[&args[..], &["--dry-run"]].concat(), 0);
        check_warning(&preview);
        let check = migrate(root, &[&args[..], &["--check"]].concat(), 1);
        check_warning(&check);
        let (_, err) = output(root, &[&["migrate", "--dry-run"][..], &args].concat(), 0);
        assert_eq!(err.contains("allows CLI versions older"), warn, "{err}");
        assert_eq!(snapshot(root), before);
        let applied = migrate(root, &args, 0);
        check_warning(&applied);
        assert_eq!(applied["inventory"], preview["inventory"]);
        assert_eq!(
            fs::read_to_string(root.join(settings)).unwrap(),
            contents.replace("2026-09", NOV)
        );
        let after = snapshot(root);
        let again = migrate(root, &[&args[..], &["--check"]].concat(), 0);
        check_warning(&again);
        assert_eq!(again["summary"]["changed"], 0);
        assert_eq!(snapshot(root), after);
    }
    let dir = september("baseline");
    let result = migrate(dir.path(), &TO, 0);
    assert_eq!(result["created"], json!([]));
    assert_eq!(result["warnings"], json!([]));
    assert!(!dir.path().join("opentp.cli.yaml").exists());
}

#[test]
fn incompatible_plan_and_application_pins_fail_before_any_write() {
    for pin in ["0.12.1", ">=0.13"] {
        let dir = september("baseline");
        let root = dir.path();
        write(
            root,
            "opentp.cli.yaml",
            format!("opentp: 2026-09\ncli: '{pin}'\n"),
        );
        let before = snapshot(root);
        for flags in [
            &TO[..],
            &["--to", NOV, "--dry-run"],
            &["--to", NOV, "--check"],
        ] {
            let blocked = migrate(root, flags, 1);
            assert_eq!(blocked["summary"]["ready"], false);
            assert_eq!(blocked["summary"]["written"], false);
            assert_eq!(blocked["warnings"], json!([]));
            assert!(
                blocked["blockers"]
                    .to_string()
                    .contains("this plan needs opentp")
            );
        }
        output(root, &["validate"], 2);
        assert_eq!(snapshot(root), before);

        let dir = fixture("baseline");
        let root = dir.path();
        let app = root.join("app");
        for (plan_pin, app_pin, status) in [
            (pin, ">=0.12.2 <0.13", 2),
            (">=0.12.2 <0.13", pin, 2),
            (">=0.12 <0.13", ">=0.12.2 <0.13", 0),
        ] {
            write(
                root,
                "opentp.cli.yaml",
                format!("opentp: {NOV}\ncli: '{plan_pin}'\n"),
            );
            write(
                &app,
                "opentp.cli.yaml",
                format!("opentp: {NOV}\nplan: ..\ncli: '{app_pin}'\n"),
            );
            let before = snapshot(root);
            for args in [["validate", "--json"], ["generate", "json"]] {
                let (stdout, stderr) = output(&app, &args, status);
                if status != 0 {
                    assert!(stderr.contains("this plan needs opentp"), "{stderr}");
                    assert!(stdout.is_empty());
                }
            }
            output(&app, &["migrate", "--to", NOV], 2);
            assert_eq!(snapshot(root), before);
        }
    }
}

#[test]
fn editor_urls_are_preserved_and_stale_hints_are_reported() {
    for (version, warn) in [("2026-09", true), ("latest", true), ("2026-11", false)] {
        let dir = september("baseline");
        let root = dir.path();
        let head = format!(
            "# yaml-language-server: $schema=https://opentp.dev/schemas/{version}/event.schema.json\n"
        );
        let body = fs::read_to_string(root.join(EVENT)).unwrap();
        write(root, EVENT, format!("{head}{body}"));
        write(
            root,
            "opentp.cli.yaml",
            "# yaml-language-server: $schema=https://opentp.dev/schemas/cli/opentp.cli.schema.json\nopentp: 2026-09\n",
        );
        let preview = migrate(root, &["--to", NOV, "--dry-run"], 0);
        let result = migrate(root, &TO, 0);
        assert_eq!(preview["warnings"], result["warnings"]);
        assert_eq!(result["summary"]["warnings"], usize::from(warn));
        if warn {
            assert_eq!(result["warnings"][0]["file"], EVENT);
            assert!(text(&result["warnings"][0]["message"]).contains("/schemas/2026-11/"));
        }
        assert_eq!(
            fs::read_to_string(root.join(EVENT)).unwrap(),
            head + &body.replace("2026-09", NOV)
        );
    }
}
