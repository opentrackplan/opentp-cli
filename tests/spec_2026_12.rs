//! Public, synthetic cases shared with opentp-spec. Every case is independent.
//! No checkout, network access, production installation or plan is required.
use opentp::{
    SPEC_VERSION as DEC, Spec,
    cli::{self, Options},
    config::plan::Plan,
    diagnostics::Log,
    generators, matching,
    model::{array, entries, strings, text},
    snapshot::Snapshot,
    validation::{
        Validator,
        schema::{self, File},
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command, sync::LazyLock};

static CORPUS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("data/spec-2026-12.json")).unwrap());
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
    assert_eq!(CORPUS["specVersion"], DEC);
    assert!(array(&CORPUS["cases"]).len() >= 182);
    for case in array(&CORPUS["cases"]) {
        let mut failed = vec![];
        for (path, document) in entries(&case["files"]) {
            let file = if path == "opentp.yaml" {
                File::Plan
            } else if path.starts_with("types/") || document.get("type").is_some() {
                File::Type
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
            if !schema::issues_in(Spec::December, file, value).is_empty() {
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
    if !array(&e["hits"]).is_empty() {
        let snapshot = Snapshot::inspect(&options(&plan.root), quiet()).unwrap();
        for hit in array(&e["hits"]) {
            check_hit(&snapshot, hit);
        }
    }
    if let Some(taxonomy) = e.get("taxonomy") {
        for format in ["json", "yaml"] {
            let (out, _) = output(&plan.root, &["generate", format], 0);
            let data = opentp::parser::parse(&out).unwrap().value;
            assert_eq!(data["events"][0]["taxonomy"], *taxonomy, "{id} {format}");
        }
    }
}

fn check_hit(snapshot: &Snapshot, case: &Value) {
    let result = matching::evaluate(
        snapshot,
        text(&case["target"]),
        case.get("hit").unwrap_or(&case["input"]),
        false,
        None,
    );
    let mut recognized = vec![];
    let mut valid = vec![];
    for row in result.matches {
        let key = json!([row.key, row.version]);
        recognized.push(key.clone());
        if row.validation == "valid" {
            valid.push(key);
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

#[test]
fn captured_traffic_and_exact_diagnostic_paths() {
    for name in ["orchard", "labels"] {
        let base = Path::new("tests/data/december");
        let samples: Value =
            serde_json::from_slice(&fs::read(base.join(format!("{name}.json"))).unwrap()).unwrap();
        let snapshot = Snapshot::inspect(&options(&base.join(name)), quiet()).unwrap();
        for case in array(&samples) {
            let result = matching::evaluate(&snapshot, "web", &case["input"], false, None);
            let id = &case["id"];
            assert_eq!(
                json!(result.outcome),
                case["outcome"],
                "{name}/{id}: {}",
                json!(result)
            );
            if result.outcome == "unmatched" {
                continue;
            }
            let row = &result.matches[0];
            if case["key"].is_string() {
                assert_eq!(row.key, case["key"], "{id}")
            }
            if let Some(extra) = case["extra"].as_u64() {
                assert_eq!(row.extra_count, extra as usize, "{id}")
            }
            if result.outcome == "invalid" {
                let expected = match id.as_str() {
                    Some("second-price") => Some(("types/Amount.yaml", json!(["minimum"]))),
                    Some("second") => Some(("types/Subject.yaml", json!(["enum"]))),
                    Some("bound") => Some((
                        "opentp.yaml",
                        json!([
                            "spec",
                            "events",
                            "payload",
                            "schema",
                            "item",
                            "properties",
                            "code",
                            "fragments",
                            "serial",
                            "minimum"
                        ]),
                    )),
                    _ => None,
                };
                if let Some((file, segments)) = expected {
                    let issue = &row.issues[0];
                    assert_eq!(
                        issue["source"],
                        json!({"file":file,"segments":segments}),
                        "{id}: {issue}"
                    );
                    assert!(
                        text(&issue["useSource"]["file"]).starts_with("events/"),
                        "{id}: {issue}"
                    );
                }
                assert!(
                    row.issues.iter().any(|e| e["code"] == case["code"]
                        && e["segments"] == case["segments"]
                        && e["fragment"] == case["fragment"]),
                    "{id}: {}",
                    json!(row)
                );
            }
        }
    }
}

const EVENT: &str = "events/auth/login.yaml";
fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let (stdout, _) = output(root, args, code);
    if stdout.trim().is_empty() {
        return Value::Null;
    }
    serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("{args:?}: {e}\n{stdout}"))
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

fn november() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, data) in snapshot(Path::new("tests/data/december/migration/before")) {
        write(dir.path(), &name, data)
    }
    dir
}
fn upgrade(root: &Path, args: &[&str], code: i32) -> Value {
    run(
        root,
        &[&["migrate", "--to", DEC, "--json"][..], args].concat(),
        code,
    )
}
#[test]
fn all_november_cases_have_a_safe_december_migration_outcome() {
    let old: Value = serde_json::from_str(include_str!("data/spec-2026-11.json")).unwrap();
    let mut migrated = 0;
    for case in array(&old["cases"]) {
        let id = text(&case["id"]);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (file, doc) in entries(&case["files"]) {
            save(root, file, doc);
        }
        let before = snapshot(root);
        let widened = matches!(
            id,
            "compatibleDictionary"
                | "itemWidening"
                | "dictNarrowed"
                | "nestedDictionaries"
                | "nestedEvents"
        );
        let rejected = case["result"] != "valid" || case["expect"]["exactInteger"].is_string();
        let code = if id == "missingRootVersion" {
            2
        } else {
            i32::from(rejected || widened)
        };
        let preview = upgrade(root, &["--dry-run"], code);
        assert_eq!(snapshot(root), before, "{id}");
        if code != 0 {
            if widened {
                assert!(
                    preview["blockers"].to_string().contains("used as number"),
                    "{id}: {preview}"
                );
            }
            upgrade(root, &[], code);
            assert_eq!(snapshot(root), before, "{id}");
            continue;
        }
        let ticket = preview["previewId"].as_str().unwrap();
        upgrade(root, &["--expect-preview", ticket], 0);
        let after = snapshot(root);
        assert_ne!(before, after, "{id}");
        assert_eq!(
            run(root, &["validate", "--offline", "--json"], 0)["success"],
            true,
            "{id}"
        );
        upgrade(root, &["--check"], 0);
        assert_eq!(snapshot(root), after, "{id}");
        migrated += 1;
    }
    assert_eq!(migrated, 42);
}

#[test]
fn one_review_matches_the_handwritten_tree_and_rejects_stale_preview() {
    let dir = november();
    let root = dir.path();
    let initial = snapshot(root);
    let preview = upgrade(root, &["--dry-run"], 0);
    let id = preview["previewId"].as_str().unwrap();
    assert_eq!(preview["apiChanges"].as_array().unwrap().len(), 2);
    assert_eq!(
        preview["types"]["AuthMethod"][0]["segments"]
            .as_array()
            .unwrap()
            .last()
            .unwrap(),
        "auth_method"
    );
    assert_eq!(preview["fileMap"].as_array().unwrap().len(), 6);
    assert_eq!(upgrade(root, &["--check"], 1)["previewId"], id);
    assert_eq!(initial, snapshot(root));
    write(
        root,
        "events/shop/signup.yaml",
        format!(
            "# edit\n{}",
            String::from_utf8_lossy(&initial["events/shop/signup.yaml"])
        ),
    );
    let edited = snapshot(root);
    assert!(
        upgrade(root, &["--expect-preview", id], 1)["blockers"]
            .to_string()
            .contains("Stale")
    );
    assert_eq!(edited, snapshot(root));
    write(
        root,
        "events/shop/signup.yaml",
        &initial["events/shop/signup.yaml"],
    );
    let report = upgrade(root, &["--expect-preview", id], 0);
    assert_eq!(report["summary"]["written"], true);
    let result = snapshot(root);
    assert_eq!(
        result,
        snapshot(Path::new("tests/data/december/migration/expected"))
    );
    assert_eq!(upgrade(root, &["--check"], 0)["summary"]["changed"], 0);
    assert_eq!(upgrade(root, &[], 0)["summary"]["written"], false);
    assert_eq!(result, snapshot(root));
    assert_eq!(run(root, &["validate", "--json"], 0)["events"], 2);
    output(root, &["migrate", "--to", "2026-11"], 2);
    assert_eq!(result, snapshot(root));
}
#[test]
fn documented_january_repair_preserves_the_example_and_webhook_binding() {
    let guide = include_str!("../docs/migrate.md").replace("\r\n", "\n");
    let example = |marker: &str| {
        guide
            .split_once(marker)
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0
    };
    for version in ["2026-09", DEC] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "opentp.yaml",
            r#"opentp: 2026-01
info: {title: Example, version: '1'}
spec:
  paths:
    events: {root: /events, template: '{area}/{name}.yaml'}
  events:
    taxonomy:
      area: {title: Area, type: string}
      name: {title: Name, type: string}
    payload:
      targets: {all: [web]}
      schema:
        event_category: {type: string}
        event_label: {type: string}
        dimension_1: {type: string}
"#,
        );
        write(root, EVENT, example("```yaml\n# 2026-01\n"));
        let mut args = vec!["migrate", "--json"];
        if version == DEC {
            args.extend(["--to", DEC]);
        }
        let before = snapshot(root);
        let blocked = run(root, &args, 1);
        assert!(blocked.to_string().contains("--accept-required-values"));
        assert_eq!(snapshot(root), before);
        args.push("--accept-required-values");
        if version == DEC {
            let blocked = run(root, &args, 1);
            assert!(
                blocked["blockers"]
                    .to_string()
                    .contains("empty January enum")
            );
            assert_eq!(snapshot(root), before);
            let reviewed = example("```yaml\n# 2026-01\n").replace("        enum: []\n", "");
            write(root, EVENT, reviewed);
        }
        run(root, &args, 0);
        let expected = example("```yaml\n# 2026-09\n").replacen("2026-09", version, 1);
        let parsed = |text: &str| opentp::parser::parse(text).unwrap().value;
        assert_eq!(
            parsed(&fs::read_to_string(root.join(EVENT)).unwrap()),
            parsed(&expected)
        );
        let settings = parsed(&fs::read_to_string(root.join("opentp.cli.yaml")).unwrap());
        assert_eq!(
            settings["checks"]["bindings"]["webhook-1"]["webhook"]["url"],
            "https://example.com/hooks/check"
        );
        assert_eq!(
            run(root, &["validate", "--offline", "--json"], 0)["events"],
            1
        );
    }
}

#[test]
fn january_decisions_and_explicit_september_input() {
    let dir = january();
    let root = dir.path();
    let initial = snapshot(root);
    let report = upgrade(root, &["--dry-run"], 1);
    assert_eq!(report["steps"].as_array().unwrap().len(), 3);
    assert!(!array(&report["presenceChanges"]).is_empty());
    assert_eq!(snapshot(root), initial);
    let report = upgrade(root, &["--accept-required-values"], 0);
    assert_eq!(report["summary"]["to"], DEC);
    assert!(
        fs::read_to_string(root.join("opentp.cli.yaml"))
            .unwrap()
            .contains(">=0.18 <0.19")
    );
    assert_eq!(upgrade(root, &["--check"], 0)["summary"]["changed"], 0);
    let dir = november();
    for (name, bytes) in snapshot(dir.path()) {
        let mut source = String::from_utf8(bytes)
            .unwrap()
            .replace("2026-11", "2026-09");
        if name.starts_with("events/") {
            source = source.replace("  payload:", "  taxonomy: {}\n  payload:")
        }
        write(dir.path(), &name, source);
    }
    let report = upgrade(dir.path(), &[], 0);
    assert_eq!(report["steps"].as_array().unwrap().len(), 2);
    let mut expected = snapshot(Path::new("tests/data/december/migration/expected"));
    for (name, data) in &mut expected {
        if name.starts_with("events/") {
            *data = String::from_utf8_lossy(data)
                .replace("  payload:", "  taxonomy: {}\n  payload:")
                .into_bytes()
        }
    }
    assert_eq!(snapshot(dir.path()), expected);
}
#[test]
fn conflicts_and_foreign_settings_never_publish() {
    for (name, contents) in [
        ("types/Unrelated.yaml", "keep: untouched"),
        ("types/AuthMethod.yaml", "occupied"),
        ("opentp.cli.yaml", "opentp: 2026-11\ncli: 0.17.0\n"),
        (
            "dictionaries/AuthMethod.yml",
            "opentp: 2026-11\ndict: {type: string, values: [yes]}",
        ),
        (
            "dictionaries/integer.yaml",
            "opentp: 2026-11\ndict: {type: string, values: [yes]}",
        ),
        (
            "dictionaries/A.yaml",
            "opentp: 2026-09\ndict: {type: string, values: [yes]}",
        ),
        (
            "dictionaries/B.yaml",
            "opentp: 2026-11\nx-v: X\ndict: {type: string, values: [yes], x-v: Y}",
        ),
    ] {
        let dir = november();
        write(dir.path(), name, contents);
        let before = snapshot(dir.path());
        for args in [vec![], vec!["--check"], vec!["--dry-run"]] {
            let report = upgrade(dir.path(), &args, 1);
            assert_eq!(report["summary"]["written"], false);
            assert!(!array(&report["blockers"]).is_empty(), "{report}");
            assert_eq!(snapshot(dir.path()), before)
        }
    }
}
#[test]
fn custom_root_and_bom_comments_and_crlf_survive() {
    let dir = november();
    let root = dir.path();
    fs::rename(root.join("dictionaries"), root.join("lookup")).unwrap();
    let before = fs::read_to_string(root.join("opentp.yaml"))
        .unwrap()
        .replace("/dictionaries", "/lookup")
        .replace(
            "type: string, dict: AuthMethod",
            "dict: AuthMethod, type: string",
        );
    write(root, "opentp.yaml", before);
    let name = "lookup/AuthMethod.yaml";
    let header = "# yaml-language-server: $schema=https://opentp.dev/schemas/";
    write(
        root,
        name,
        format!(
            "\u{feff}{header}2026-11/dict.schema.json\r\nopentp: '2026-11'\r\ndict: # keep me\r\n  type: string\r\n  values: [email, google, apple] # retain\r\n"
        ),
    );
    upgrade(root, &[], 0);
    let text = fs::read_to_string(root.join(name)).unwrap();
    assert!(text.starts_with(&format!("\u{feff}{header}2026-12/type.schema.json")));
    assert!(
        text.contains("# keep me\r\ntype: string\r\nenum: [email, google, apple] # retain\r\n"),
        "{text:?}"
    );
    assert!(!root.join("types").exists())
}

fn copy_example(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (file, data) in snapshot(&Path::new("tests/data/december").join(name)) {
        write(dir.path(), &file, data);
    }
    dir
}
fn edit(root: &Path, path: &str, f: impl FnOnce(&mut Value)) {
    let file = root.join(path);
    let mut doc = opentp::parser::parse(&fs::read_to_string(&file).unwrap())
        .unwrap()
        .value;
    f(&mut doc);
    fs::write(file, doc.to_string()).unwrap();
}

#[test]
fn declaration_and_effective_diffs_have_precise_semantic_impacts() {
    let root = copy_example("orchard");
    let compare = |code| {
        run(
            root.path(),
            &[
                "diff",
                "--json",
                "--base-dir",
                Path::new("tests/data/december/orchard")
                    .canonicalize()
                    .unwrap()
                    .to_str()
                    .unwrap(),
                "--fail-on",
                "breaking,new-overlap",
            ],
            code,
        )
    };
    let file = "types/Product.yaml";
    edit(root.path(), file, |v| {
        v["properties"]["variant"]["title"] = json!("Style")
    });
    let docs = compare(0);
    assert_eq!(docs["summary"]["affectedShapes"], 3, "{docs}");
    assert!(
        array(&docs["changes"])
            .iter()
            .all(|c| c["category"] == "documentation")
    );
    edit(root.path(), file, |v| {
        v["properties"]["sku.id"] = json!({"type":"string","required":true})
    });
    let report = compare(1);
    let added = array(&report["changes"])
        .iter()
        .find(|c| c["kind"] == "memberAdded")
        .unwrap();
    assert_eq!(added["category"], "breaking");
    assert_eq!(added["impactCount"], 3);
    assert_eq!(
        added["details"]["segments"],
        json!(["items",{"each":true},"sku.id"])
    );
    assert_eq!(
        added["afterSource"],
        json!({"file":file,"segments":["properties","sku.id"]})
    );
    assert!(!array(&added["effects"]).contains(&json!("recognition")));
    edit(root.path(), "types/AuthMethod.yaml", |v| {
        v["enum"] = json!(["google", "apple"])
    });
    let report = compare(1);
    let diff = array(&report["changes"])
        .iter()
        .find(|c| c["kind"] == "allowedValuesRestricted")
        .unwrap();
    assert_eq!(diff["impactCount"], 6, "{report}");
    assert_eq!(diff["afterSource"]["file"], "types/AuthMethod.yaml");
    for effect in ["recognition", "generatedApi", "producer"] {
        assert!(array(&diff["effects"]).contains(&json!(effect)));
    }
}

#[test]
fn typed_exports_and_client_api_keep_fixed_props_and_scope_refinements() {
    let root = copy_example("orchard");
    let base = root.path();
    edit(base, "types/Product.yaml", |v| {
        v["properties"]["kind"] = json!({"type":"string","value":"book"});
        v["properties"]["method"] = json!({"type":"AuthMethod"});
    });
    let args = ["generate", "json", "--target", "web"];
    let json = run(base, &args, 0);
    let yaml = output(base, &["generate", "yaml", "--target", "web"], 0).0;
    // Both 0 and 0.0 are numbers. Compare normalized JSON numbers without
    // weakening any key, string, boolean or ordering assertions.
    assert_eq!(
        opentp::parser::parse(&json.to_string()).unwrap().value,
        opentp::parser::parse(&yaml).unwrap().value
    );
    let purchase = array(&json["events"])
        .iter()
        .find(|e| e["key"] == "checkout::purchase")
        .unwrap();
    let item = &purchase["payload"]["web"]["fields"]["items"]["items"];
    assert_eq!(item["typeId"], "Product");
    assert_eq!(item["properties"]["kind"]["required"], true);
    assert_eq!(
        item["properties"]["method"]["enum"],
        json!(["email", "google", "apple"])
    );
    assert!(item.get("required").is_none());
    assert!(json.get("types").is_none());
    let full = run(base, &["generate", "json", "--full"], 0);
    assert_eq!(
        full["types"]["AuthMethod"]["enum"],
        item["properties"]["method"]["enum"]
    );
    assert!(full.get("dictionaries").is_none());
    for key in ["typeLimits", "typeParents", "titleFrom", "\"dict\""] {
        assert!(!full.to_string().contains(key), "{key}")
    }
    for (lang, marker) in [
        ("kotlin", "enum class AuthMethod("),
        ("swift", "enum AuthMethod {"),
        ("ts", "export type AuthMethod ="),
    ] {
        let text = output(base, &["generate", lang, "--target", "web"], 0).0;
        assert_eq!(text.matches(marker).count(), 1, "{lang}: {text}");
        assert!(text.contains("book"));
        assert!(!text.contains("kind: String"));
    }
    edit(base, "events/shop/checkout/purchase.yaml", |v| {
        v["event"]["payload"]["schema"]["items"]["items"] =
            json!({"properties":{"variant":{"required":true}}});
    });
    let scoped = output(base, &["generate", "kotlin", "--target", "web"], 0).0;
    assert!(scoped.contains("class CheckoutPurchaseItems("), "{scoped}");
    assert!(scoped.contains("val variant: String\n") || scoped.contains("val variant: String,"));
}

fn settings_for(name: &str) -> Value {
    let path = Path::new("tests/data/december/bindings").join(format!("{name}.yaml"));
    opentp::parser::parse(&fs::read_to_string(path).unwrap())
        .unwrap()
        .value
}

#[test]
fn providers_check_reachable_calls_but_all_declared_renames() {
    let root = copy_example("orchard");
    let base = root.path();
    let config = |v: &Value| write(base, "opentp.cli.yaml", v.to_string());
    let ga4 = settings_for("ga4");
    config(&ga4);
    let args = ["generate", "ts", "--target", "web", "-o", "out.ts"];
    output(base, &["validate"], 0);
    let mut scoped = args.to_vec();
    scoped.extend(["--taxonomy", "area=checkout"]);
    output(base, &scoped, 0);
    let pristine = fs::read(base.join("out.ts")).unwrap();
    assert!(output(base, &args, 1).1.contains("preferences"));
    for (from, to, reason) in [
        (json!(["items", "product_id"]), "id", "each"),
        (
            json!(["items",{"each":true},"price"]),
            "quantity",
            "both map",
        ),
        (
            json!(["items",{"each":true},"missing"]),
            "a.b",
            "unknown member",
        ),
        (
            json!(["transaction_id",{"each":true},"x"]),
            "id",
            "requires an array",
        ),
        (
            json!(["items",{"each":true},"price"]),
            "__proto__",
            "unsafe",
        ),
    ] {
        let mut bad = ga4.clone();
        bad["tracker"]["events"]["checkout::purchase"]["members"] = json!([{"from":from,"to":to}]);
        config(&bad);
        let error = output(
            base,
            &[
                "generate",
                "ts",
                "--target",
                "web",
                "--taxonomy",
                "area=auth",
            ],
            1,
        )
        .1;
        assert!(error.contains(reason), "{error}");
    }
    for (path, value, reason) in [
        ("event_name", "params.event_name", "fixed string"),
        ("transaction_id", "user_id", "unsupported event placement"),
        ("amount", "params.google_value", "reserved parameter"),
        ("amount", "params.a-b", "invalid"),
    ] {
        let mut bad = ga4.clone();
        bad["tracker"]["map"][path] = json!(value);
        config(&bad);
        let error = output(base, &scoped, 1).1;
        assert!(error.contains(reason), "{error}");
    }
    for name in ["google_a", "first_visit", "1event", &"a".repeat(41)] {
        let mut bad = ga4.clone();
        bad["tracker"]["events"]["checkout::purchase"]["wireName"] = json!(name);
        config(&bad);
        let error = output(base, &scoped, 1).1;
        assert!(error.contains("invalid or reserved"), "{error}")
    }
    for width in [39, 40] {
        let mut settings = ga4.clone();
        settings["tracker"]["events"]["checkout::purchase"]["wireName"] = json!("a".repeat(width));
        config(&settings);
        output(
            base,
            &[
                "generate",
                "ts",
                "--target",
                "web",
                "--taxonomy",
                "area=checkout",
            ],
            0,
        );
    }
    for provider in [
        "posthog",
        "ga4",
        "gtm",
        "mixpanel",
        "amplitude",
        "segment",
        "firebase",
    ] {
        config(&settings_for(provider));
        let lang = if provider == "firebase" {
            "ts"
        } else {
            "kotlin"
        };
        let err = output(
            base,
            &[
                "generate",
                lang,
                "--target",
                "web",
                "--taxonomy",
                "area=checkout",
            ],
            1,
        )
        .1;
        assert!(
            err.contains("not supported") && err.contains(provider),
            "{err}"
        );
    }
    assert_eq!(fs::read(base.join("out.ts")).unwrap(), pristine);
}

#[test]
fn parameter_and_item_limits_are_independent() {
    let root = copy_example("orchard");
    let base = root.path();
    write(base, "opentp.cli.yaml", settings_for("ga4").to_string());
    let args = [
        "generate",
        "ts",
        "--target",
        "web",
        "--taxonomy",
        "area=checkout",
    ];
    // The sample purchase has five params excluding the name.
    for count in [24, 25, 26] {
        edit(base, "opentp.yaml", |doc| {
            for n in 5..count {
                doc["spec"]["targets"]["all"]["schema"][format!("p{n}")] = json!({"type":"string"});
            }
        });
        let err = output(base, &args, i32::from(count > 25)).1;
        if count > 25 {
            assert!(err.contains("25 parameters"), "{err}")
        }
    }
    edit(base, "opentp.yaml", |doc| {
        doc["spec"]["targets"]["all"]["schema"]
            .as_object_mut()
            .unwrap()
            .remove("p25");
    });
    for count in [27, 28] {
        edit(base, "types/Product.yaml", |doc| {
            for n in 0..count {
                doc["properties"][format!("custom{n}")] = json!({"type":"string"})
            }
        });
        let err = output(base, &args, i32::from(count > 27)).1;
        if count > 27 {
            assert!(err.contains("27 custom"), "{err}")
        }
    }
}

#[test]
fn routing_changes_only_the_destination_and_has_no_recognition_effect() {
    let base = copy_example("orchard");
    let head = copy_example("orchard");
    let mut settings = settings_for("segment");
    write(base.path(), "opentp.cli.yaml", settings.to_string());
    settings["tracker"]["events"]["checkout::purchase"]["wireName"] = json!("Order Accepted");
    write(head.path(), "opentp.cli.yaml", settings.to_string());
    let diff = run(
        head.path(),
        &[
            "diff",
            "--json",
            "--base-dir",
            base.path().to_str().unwrap(),
            "--fail-on",
            "breaking",
        ],
        1,
    );
    let change = &diff["changes"][0];
    assert_eq!(change["kind"], "trackerPlacement", "{diff}");
    assert_eq!(change["details"]["field"], "event_name");
    assert_eq!(change["impactCount"], 3);
    assert!(!array(&change["effects"]).contains(&json!("recognition")));
}

#[test]
fn upgrade_preserves_composite_paths_aliases_versions_and_literal_business_keys() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "opentp.yaml",
        r#"opentp: 2026-11
info: {title: Labels, version: "1"}
spec:
  paths:
    events: {root: /events, template: "{name}.yaml"}
    dictionaries: {root: /dictionaries}
  events:
    taxonomy:
      name:
        title: Display name
        type: string
        template: "{verb} - {subject} - {detail}"
        fragments:
          verb: {title: Verb, type: string, dict: Verb}
          subject: {title: Subject, type: string, dict: Subject}
          detail: {title: Detail, type: string, required: true}
    payload:
      targets: {all: [web]}
      schema:
        dict: &code {type: string, dict: Verb, x-extra: {dict: literal}}
        copy: *code
        kinds:
          type: array
          items: {type: string, dict: Subject}
        event_name: {type: string}
x-extra: {schema: {name: {dict: never-edit}}}
"#,
    );
    write(
        root,
        "opentp.cli.yaml",
        "opentp: 2026-11\nkeygen: {template: '{verb}::{subject}'}\n",
    );
    for (name, values) in [
        ("Verb", "[Open, Close]"),
        ("Subject", "[Panel, Tab]"),
        ("Unused", "['001', '002']"),
    ] {
        write(
            root,
            &format!("dictionaries/{name}.yml"),
            format!("opentp: 2026-11\ndict: {{type: string, values: {values}}}\n"),
        );
    }
    let event = "events/Open - Panel - Cart - Summary.yaml";
    write(
        root,
        event,
        r#"opentp: 2026-11
event:
  key: Open::Panel
  payload:
    current: stable
    stable: v2
    v1:
      schema:
        dict: {}
        copy: {}
        kinds: {}
        event_name: {value: old}
    v2:
      $ref: v1
      schema:
        event_name: {value: new}
"#,
    );
    let unchanged = b"unrelated: yes\n";
    write(root, "notes/other.yaml", unchanged);
    let before = run(root, &["generate", "json", "--full"], 0);
    let preview = upgrade(root, &["--dry-run"], 0);
    assert_eq!(preview["types"]["Unused"], json!([]));
    let report = upgrade(
        root,
        &["--expect-preview", preview["previewId"].as_str().unwrap()],
        0,
    );
    assert_eq!(report["summary"]["written"], true);
    let after = run(root, &["generate", "json", "--full"], 0);
    assert_eq!(
        after["events"][0]["taxonomy"],
        before["events"][0]["taxonomy"]
    );
    assert_eq!(after["events"][0]["key"], "Open::Panel");
    assert_eq!(fs::read(root.join("notes/other.yaml")).unwrap(), unchanged);
    let text = fs::read_to_string(root.join("opentp.yaml")).unwrap();
    for token in [
        "&code",
        "copy: *code",
        "dict: literal",
        "dict: never-edit",
        "title: Verb, type: Verb",
        "items: {type: Subject}",
    ] {
        assert!(text.contains(token), "{token} missing in {text}");
    }
    assert!(root.join("types/Unused.yml").exists());
    assert!(
        fs::read_to_string(root.join(event))
            .unwrap()
            .contains("stable: v2")
    );
    assert_eq!(upgrade(root, &["--check"], 0)["summary"]["changed"], 0);
}

#[test]
fn conflicting_parents_and_integer_widening_do_not_publish() {
    for number in [true, false] {
        let dir = november();
        let root = dir.path();
        let mut config = fs::read_to_string(root.join("opentp.yaml")).unwrap();
        let reason = if number {
            write(
                root,
                "dictionaries/Qty.yaml",
                "opentp: 2026-11\ndict: {type: integer, values: [1, 2]}\n",
            );
            config.push_str("        size: {type: number, dict: Qty}\n");
            "used as number"
        } else {
            for (name, values) in [
                ("Partner", "[google, apple, other]"),
                ("Shared", "[google, apple]"),
            ] {
                write(
                    root,
                    &format!("dictionaries/{name}.yaml"),
                    format!("opentp: 2026-11\ndict: {{type: string, values: {values}}}\n"),
                );
            }
            config.push_str("        second: {type: string, dict: Partner}\n");
            let name = "events/shop/signup.yaml";
            write(
                root,
                name,
                fs::read_to_string(root.join(name)).unwrap().replace(
                    "auth_method: {required: true}",
                    "auth_method: {dict: Shared}\n      second: {dict: Shared}",
                ),
            );
            "incompatible parents"
        };
        write(root, "opentp.yaml", config);
        let before = snapshot(root);
        let report = upgrade(root, &[], 1);
        assert!(report["blockers"].to_string().contains(reason), "{report}");
        assert_eq!(snapshot(root), before);
    }
}

#[test]
fn a_new_unreferenced_dictionary_invalidates_a_preview_and_stays_out_of_generated_apis() {
    let dir = november();
    let root = dir.path();
    let id = upgrade(root, &["--dry-run"], 0)["previewId"]
        .as_str()
        .unwrap()
        .to_owned();
    write(
        root,
        "dictionaries/Region.yml",
        "opentp: 2026-11\ndict: {type: string, values: [North]}\n",
    );
    let before = snapshot(root);
    let stale = upgrade(root, &["--expect-preview", &id], 1);
    assert!(stale["blockers"].to_string().contains("Stale"), "{stale}");
    assert_eq!(snapshot(root), before);
    upgrade(root, &[], 0);
    assert!(root.join("types/Region.yml").is_file());
    let (api, _) = output(root, &["generate", "kotlin", "--target", "android"], 0);
    assert!(!api.contains("Region"));
}

#[test]
fn child_constraints_change_validity_but_only_disjoint_top_level_domains_remove_overlap() {
    let dir = copy_example("orchard");
    let root = dir.path();
    let first = "events/shop/checkout/purchase.yaml";
    let next = "events/shop/checkout/repeat.yaml";
    fs::copy(root.join(first), root.join(next)).unwrap();
    edit(root, next, |doc| {
        doc["event"]["key"] = json!("checkout::repeat");
        doc["event"]["payload"]["schema"]["items"]["items"] =
            json!({"properties":{"price":{"minimum":100}}});
    });
    let overlaps = || run(root, &["overlap", "--target", "web", "--json"], 0);
    let initial = overlaps();
    assert_eq!(initial["keyPairs"], 1, "{initial}");
    let row = &initial["pairs"][0]["relations"][0];
    assert_eq!(row["kind"], "identical", "{row}");
    let replay = |hit: &Value| {
        write(root, "capture.json", hit.to_string());
        run(
            root,
            &["match", "capture.json", "--json", "--target", "web"],
            1,
        )
    };
    let witness = replay(&row["example"]);
    assert_eq!(witness["recognizedKeys"], 2);
    assert_eq!(witness["outcome"], "ambiguous");
    let orders: Value = serde_json::from_str(include_str!("data/december/orchard.json")).unwrap();
    let order = array(&orders).iter().find(|c| c["id"] == "order").unwrap();
    let outcome = replay(&order["input"]);
    assert_eq!(outcome["outcome"], "ambiguous");
    assert_eq!(outcome["validKeys"], 1);
    for (name, currency) in [(first, "USD"), (next, "EUR")] {
        edit(root, name, |doc| {
            doc["event"]["payload"]["schema"]["currency"]["enum"] = json!([currency]);
        });
    }
    assert_eq!(overlaps()["keyPairs"], 0);
    assert_eq!(
        run(
            root,
            &["match", "capture.json", "--json", "--target", "web"],
            0
        )["outcome"],
        "matched"
    );
}

#[test]
fn logical_depth_and_fanout_are_bounded_before_recursive_expansion() {
    for (kind, depth, ok) in [
        ("linear", 63, true),
        ("linear", 64, true),
        ("linear", 65, false),
        ("aliases", 96, true),
        ("aliases", 97, false),
        ("diamond", 20, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "opentp.yaml",
            r#"opentp: 2026-12
info: {title: Graph, version: "1"}
spec:
  paths:
    types: {root: /types}
    events: {root: /events, template: "{name}.yaml"}
  events:
    taxonomy: {name: {type: string}}
    payload:
      targets: {all: [web]}
      schema: {a: {type: T0, required: true}}
"#,
        );
        write(
            root,
            "events/a.yaml",
            "opentp: 2026-12\nevent: {key: test, payload: {schema: {a: {}}}}\n",
        );
        let mut hit = r#""ok""#.to_owned();
        for index in (0..depth).rev() {
            let name = format!("T{}", index + 1);
            let mut field = if index == depth - 1 {
                json!({"type":"string"})
            } else if kind == "aliases" {
                json!({"type":name})
            } else {
                hit = format!(r#"{{"a":{hit}}}"#);
                let mut properties = json!({"a":{"type":name,"required":true}});
                if kind == "diamond" {
                    properties["b"] = properties["a"].clone();
                }
                json!({"type":"object","properties":properties})
            };
            field["opentp"] = json!(DEC);
            write(root, &format!("types/T{index}.yaml"), field.to_string());
        }
        let report = run(root, &["validate", "--json"], i32::from(!ok));
        assert_eq!(report["success"], ok, "{report}");
        if !ok {
            assert!(
                report["errors"].to_string().contains("exceeds"),
                "{kind} {depth} {report}"
            );
            continue;
        }
        write(root, "input.json", format!(r#"{{"a":{hit}}}"#));
        assert_eq!(
            run(
                root,
                &["match", "input.json", "--target", "web", "--json"],
                0
            )["outcome"],
            "matched"
        );
        let (json, _) = output(root, &["generate", "json"], 0);
        assert!(json.contains("T0"));
        let (kotlin, _) = output(root, &["generate", "kotlin", "--target", "web"], 0);
        assert!(!kotlin.is_empty());
    }
}

#[test]
fn import_protects_existing_and_new_type_paths_inside_the_event_tree() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "opentp.yaml",
        r#"opentp: 2026-12
info: {title: Store, version: "1"}
spec:
  paths:
    events: {root: /events, template: "{area}/{name}.yaml"}
    types: {root: /events/types}
  events:
    taxonomy: {area: {type: string}, name: {type: string}}
    payload:
      targets: {all: [web]}
      schema: {code: {type: Code}}
"#,
    );
    write(
        root,
        "events/types/Code.yaml",
        "opentp: 2026-12\ntype: string\n",
    );
    write(
        root,
        EVENT,
        "opentp: 2026-12\nevent: {key: start, payload: {schema: {code: {value: start}}}}\n",
    );
    assert_eq!(run(root, &["validate", "--json"], 0)["events"], 1);
    for name in ["Code", "NewType"] {
        save(
            root,
            "batch.yaml",
            &json!({"opentp":DEC, "event":{
                "key":"new","taxonomy":{"area":"types","name":name}, "payload":{"schema":{"code":{"value":"new"}}}
            }}),
        );
        let before = snapshot(root);
        let report = run(root, &["import", "batch.yaml", "--force", "--json"], 1);
        assert!(
            report.to_string().contains("reserved for types"),
            "{report}"
        );
        assert_eq!(snapshot(root), before);
    }
}

#[test]
fn composite_fragments_feed_fix_import_and_ordinary_hits_without_rewriting_types() {
    let dir = copy_example("labels");
    let root = dir.path();
    let original = "events/Open - Panel - Cart - Summary.yaml";
    let input = fs::read_to_string(root.join(original))
        .unwrap()
        .replace("cart::open", "'outdated' # owned by the plan author");
    write(root, original, &input);
    write(
        root,
        "opentp.cli.yaml",
        "opentp: 2026-12\nkeygen: {template: '{subject}::{verb}'}\n",
    );
    write(
        root,
        "events/notes/draft.yaml",
        "# not under the event template\n",
    );
    let before = snapshot(root);
    let repaired = run(root, &["fix", "--json"], 0);
    assert_eq!(repaired["events"], 1);
    assert!(
        array(&repaired["warnings"])
            .iter()
            .any(|w| w["rule"] == "unmatchedEventPath")
    );
    let fixed = fs::read_to_string(root.join(original)).unwrap();
    assert_eq!(fixed, input.replace("outdated", "Panel::Open"));
    for (name, value) in before {
        if name != original {
            assert_eq!(fs::read(root.join(name)).unwrap(), value);
        }
    }
    let batch = concat!(
        "opentp: 2026-12\nevent:\n  key: Screen::Close # batch note\n",
        "  taxonomy: {name: Close - Screen - Summary}\n",
        "  payload:\n    schema:\n      event_name: {value: closed}\n      label: {required: true}\n"
    );
    let file = "events/Close - Screen - Summary.yaml";
    let preview = |status| {
        run(
            root,
            &["import", "task.yaml", "--dry-run", "--json"],
            status,
        )
    };
    write(root, "task.yaml", batch.replace("Screen", "BadGroup"));
    let bad = preview(1);
    assert_eq!(bad["errors"][0]["path"], "taxonomy.subject");
    assert!(
        text(&bad["errors"][0]["message"]).contains("type 'Subject'"),
        "{bad}"
    );
    assert!(!root.join(file).exists());
    let refused = run(root, &["import", "types/Subject.yaml", "--json"], 1);
    assert_eq!(refused["written"], false);
    write(root, "task.yaml", batch);
    let review = preview(0);
    assert_eq!(review["events"][0]["file"], file);
    let apply = |proposal: &Value, status| {
        run(
            root,
            &[
                "import",
                "task.yaml",
                "--expect-preview",
                text(&proposal["previewId"]),
                "--json",
            ],
            status,
        )
    };
    write(
        root,
        "types/Subject.yaml",
        "opentp: 2026-12\ntype: string\nenum: [Panel, Screen, Page]\n",
    );
    let before = snapshot(root);
    assert_eq!(apply(&review, 1)["written"], false);
    assert_eq!(snapshot(root), before);
    assert_eq!(apply(&preview(0), 0)["written"], true);
    assert_eq!(fs::read_to_string(root.join(file)).unwrap(), batch);
    let all = run(root, &["generate", "json"], 0);
    let item = array(&all["events"])
        .iter()
        .find(|e| e["key"] == "Screen::Close")
        .unwrap();
    for (key, value) in [
        ("subject", "Screen"),
        ("verb", "Close"),
        ("detail", "Summary"),
    ] {
        assert_eq!(item["taxonomy"][key], value);
    }
    write(
        root,
        "hit.json",
        r#"{"event_name":"closed","label":"Open - Page - Offer"}"#,
    );
    let hit = run(root, &["match", "hit.json", "--json"], 0);
    assert_eq!(hit["outcome"], "matched");
}

#[test]
fn taxonomy_waivers_are_local_to_a_capture_or_its_parent_and_never_waive_the_hit() {
    let dir = copy_example("labels");
    let root = dir.path();
    let path = "events/Open - Panel - Cart - Summary.yaml";
    let check = |status| run(root, &["validate", "--json"], status);
    write(
        root,
        "types/Subject.yaml",
        "opentp: 2026-12\ntype: string\nenum: [Screen]\n",
    );
    write(
        root,
        "types/Verb.yaml",
        "opentp: 2026-12\ntype: string\nenum: [Close]\n",
    );
    assert_eq!(array(&check(1)["errors"]).len(), 2);
    edit(root, path, |v| {
        v["event"]["ignore"] = json!([{"path":"taxonomy.subject"}])
    });
    let errors = check(1);
    assert_eq!(array(&errors["errors"]).len(), 1);
    assert_eq!(errors["errors"][0]["path"], "taxonomy.verb");
    edit(root, path, |v| {
        v["event"]["ignore"] = json!([{"path":"taxonomy.name"}])
    });
    check(0);
    write(
        root,
        "hit.json",
        r#"{"event_name":"opened","label":"Open - Panel - Offer"}"#,
    );
    let hit = run(root, &["match", "hit.json", "--json"], 1);
    assert_eq!(hit["outcome"], "invalid");
    let issues = array(&hit["matches"][0]["issues"]);
    assert_eq!(issues.len(), 2);
    for (issue, fragment) in issues.iter().zip(["verb", "subject"]) {
        assert_eq!(issue["fragment"], fragment);
        assert_eq!(issue["segments"], json!(["label"]));
        assert_eq!(issue["code"], "enum");
    }
}
