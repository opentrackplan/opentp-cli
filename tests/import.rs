use opentp::{
    cli::{self, Command, Options},
    config::plan::Plan,
    diagnostics::Log,
    import::{propose, write},
};
use std::{fs, path::Path};

const CONFIG: &str = r#"opentp: 2026-09
info: { title: Import, version: 1.0.0 }
spec:
  paths:
    events: { root: /events, template: "{area}/{event}.yaml" }
  events:
    taxonomy:
      area: { title: Area, type: string, required: true }
      event: { title: Event, type: string, required: true }
    payload:
      targets: { all: [web] }
      schema:
        action: { type: string }
"#;
fn open(root: &Path) -> Plan {
    let options = Options {
        command: Command::Import,
        root: root.into(),
        ..Default::default()
    };
    cli::open(&options, Log::new("fatal", false).unwrap()).unwrap()
}
fn fixture() -> (tempfile::TempDir, Plan) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(dir.join("opentp.yaml"), CONFIG).unwrap();
    fs::write(
        dir.join("opentp.cli.yaml"),
        "opentp: 2026-09\nkeygen:\n  template: '{area}::{event}'\n",
    )
    .unwrap();
    fs::create_dir(dir.join("events")).unwrap();
    let p = open(dir);
    (temp, p)
}
fn event(key: &str, action: &str) -> String {
    format!(
        "opentp: 2026-09\nevent:\n  key: {key}\n  taxonomy: {{}}\n  payload:\n    schema:\n      action: {{ value: {action} }}\n"
    )
}
#[test]
fn writes_and_rechecks_after_preflight() {
    let (_temp, plan) = fixture();
    let a = event("catalog::filters", "Filter");
    let b = event("crm::open", "Open");
    let stream = format!("{a}---\n{b}");
    let prop = propose(&plan, &stream, true, &[]).unwrap();
    assert!(prop.errors.is_empty());
    assert_eq!(
        prop.events
            .iter()
            .map(|e| (&*e.file, &*e.key, e.replaces))
            .collect::<Vec<_>>(),
        [
            ("events/catalog/filters.yaml", "catalog::filters", false),
            ("events/crm/open.yaml", "crm::open", false)
        ]
    );
    let late = plan.root.join("events/crm/open.yaml");
    fs::create_dir(late.parent().unwrap()).unwrap();
    fs::write(&late, "created after planning").unwrap();
    let err = write(&plan, &prop).unwrap_err();
    assert!(
        err.contains("EEXIST") && err.contains("Already written: events/catalog/filters.yaml"),
        "{err}"
    );
    assert_eq!(fs::read_to_string(&late).unwrap(), "created after planning");
    assert_eq!(
        fs::read_to_string(plan.root.join(&prop.events[0].file)).unwrap(),
        a
    );
    let next = propose(&plan, &b, true, &[]).unwrap();
    fs::write(&late, "changed by another writer").unwrap();
    assert!(write(&plan, &next).unwrap_err().contains("changed since"));
    assert_eq!(
        fs::read_to_string(&late).unwrap(),
        "changed by another writer"
    );
    let final_batch = propose(&plan, &b, true, &[]).unwrap();
    write(&plan, &final_batch).unwrap();
    assert_eq!(fs::read_to_string(&late).unwrap(), b);
    assert_eq!(open(&plan.root).events.len(), 2)
}
#[test]
fn import_needs_original_path_values_after_key_transforms() {
    let (dir, _) = fixture();
    let root = dir.path();
    fs::write(
        root.join("opentp.yaml"),
        CONFIG.replace("title: Area,", "title: Area, enum: ['Product Catalog'],"),
    )
    .unwrap();
    fs::write(
        root.join("opentp.cli.yaml"),
        "opentp: 2026-09\nkeygen:\n  template: '{area | slug}::{event}'\n  transforms:\n    slug: [lower, { replace: { from: ' ', to: '_' } }]\n",
    )
    .unwrap();
    let plan = open(root);
    let input = event("product_catalog::filters", "Filter");
    let missing = propose(&plan, &input, true, &[]).unwrap();
    assert_eq!(missing.errors.len(), 1, "{missing:?}");
    let issue = &missing.errors[0];
    assert_eq!(issue.path, "taxonomy.area");
    assert!(issue.message.contains("not in allowed values"));
    assert!(issue.message.contains("event.taxonomy.area"), "{issue:?}");
    assert!(write(&plan, &missing).is_err());
    assert!(fs::read_dir(plan.events_dir()).unwrap().next().is_none());

    let bad = input.replace("taxonomy: {}", "taxonomy: { area: product_catalog }");
    let explicit = propose(&plan, &bad, false, &[]).unwrap();
    assert_eq!(explicit.errors.len(), 1);
    assert!(!explicit.errors[0].message.contains("event.taxonomy.area"));

    let good = input.replace("taxonomy: {}", "taxonomy: { area: Product Catalog }");
    let ready = propose(&plan, &good, false, &[]).unwrap();
    assert!(ready.errors.is_empty(), "{ready:?}");
    assert_eq!(ready.events[0].file, "events/Product Catalog/filters.yaml");
    write(&plan, &ready).unwrap();
    assert_eq!(
        fs::read_to_string(root.join(&ready.events[0].file)).unwrap(),
        good
    );
}
#[test]
fn overlap_in_batch_and_on_disk() {
    let (_temp, plan) = fixture();
    let a = event("crm::one", "Open");
    write(&plan, &propose(&plan, &a, false, &[]).unwrap()).unwrap();
    let current = open(&plan.root);
    let batch = format!(
        "{}---\n{}",
        event("crm::two", "Open"),
        event("crm::three", "Open")
    );
    let prop = propose(&current, &batch, false, &[]).unwrap();
    assert!(prop.errors.is_empty());
    assert_eq!(prop.warnings.len(), 3);
    let strict = propose(&current, &batch, false, &["overlap".into()]).unwrap();
    assert_eq!(strict.errors.len(), 3);
    assert!(strict.events.is_empty());
    assert!(write(&current, &strict).is_err());
    assert_eq!(open(&plan.root).events.len(), 1)
}
#[cfg(unix)]
#[test]
fn aliases_and_symlinks() {
    use std::os::unix::fs::symlink;
    let (_temp, plan) = fixture();
    let outside = tempfile::tempdir().unwrap();
    let dir = plan.events_dir();
    fs::create_dir(dir.join("crm")).unwrap();
    symlink("crm", dir.join("alias")).unwrap();
    let source = format!(
        "{}---\n{}",
        event("crm::open", "Open"),
        event("alias::open", "Other")
    );
    for force in [false, true] {
        let proposal = propose(&plan, &source, force, &[]).unwrap();
        assert!(proposal.events.is_empty());
        assert_eq!(proposal.errors.len(), 1);
        assert!(
            proposal.errors[0]
                .message
                .contains("destination of document 1")
        );
        assert!(!dir.join("crm/open.yaml").exists())
    }
    symlink(outside.path(), dir.join("out")).unwrap();
    let proposal = propose(&plan, &event("out::create", "Create"), true, &[]).unwrap();
    assert!(proposal.events.is_empty());
    assert!(write(&plan, &proposal).is_err());
    assert!(!outside.path().join("create.yaml").exists());
    let proposal = propose(&plan, &event("safe::create", "Create"), true, &[]).unwrap();
    symlink(outside.path(), dir.join("safe")).unwrap();
    assert!(write(&plan, &proposal).is_err());
    assert!(!outside.path().join("create.yaml").exists());
}
#[test]
fn cli_import_fix_and_validate() {
    let (dir, _) = fixture();
    let root = dir.path();
    let cli = |args: &[&str]| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_opentp"));
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("OPENTP_")
            {
                cmd.env_remove(key);
            }
        }
        let output = cmd
            .current_dir(root)
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["errors"], serde_json::json!([]));
        report
    };

    let first = event("catalog::filters", "Filter");
    let second = event("crm::open", "Open");
    let batch = format!("{first}---\n{second}");
    fs::write(root.join("batch.yaml"), &batch).unwrap();
    let a = root.join("events/catalog/filters.yaml");
    let b = root.join("events/crm/open.yaml");
    let preview = cli(&["import", "batch.yaml", "--dry-run"]);
    assert_eq!(preview["documents"], 2);
    assert_eq!(preview["written"], false);
    assert!(!a.exists() && !b.exists());

    let result = cli(&["import", "batch.yaml"]);
    assert_eq!(result["written"], true);
    assert_eq!(result["events"], preview["events"]);
    assert_eq!(fs::read_to_string(&a).unwrap(), first);
    assert_eq!(fs::read_to_string(&b).unwrap(), second);
    assert_eq!(cli(&["validate"])["events"], 2);

    for command in [&["fix"][..], &["validate", "--fix"]] {
        let edited = second.replace("crm::open", "stale # keep this comment");
        fs::write(&b, &edited).unwrap();
        let fixed = cli(command);
        assert_eq!(fixed["events"], 2);
        let text = fs::read_to_string(&b).unwrap();
        assert!(
            text.contains("crm::open") && text.contains("# keep this comment"),
            "{text}"
        );
        assert_eq!(cli(&["validate"]), fixed);
        assert_eq!(cli(command), fixed);
        assert_eq!(fs::read_to_string(&b).unwrap(), text);
        assert_eq!(fs::read_to_string(&a).unwrap(), first);
        assert_eq!(fs::read_to_string(root.join("batch.yaml")).unwrap(), batch);
    }
}
