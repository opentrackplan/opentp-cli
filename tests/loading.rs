use opentp::{
    config::{self, TOOL_FILES, files::dictionaries},
    diagnostics::Log,
};
use std::fs;
use std::process::Command;

fn run(root: &std::path::Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_opentp"))
        .arg("validate")
        .arg("--root")
        .arg(root)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn traversal_visits_siblings_in_name_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Insert in reverse order. A global string sort would put auth.yaml
    // before auth/enum.yaml and change the order of per-file diagnostics.
    for rel in [
        "z.yml",
        "auth.yaml",
        "auth/login.yaml",
        "auth/enum.yaml",
        "a.yaml",
    ] {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let names = config::files::scan(root, root)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "a.yaml",
            "auth/enum.yaml",
            "auth/login.yaml",
            "auth.yaml",
            "z.yml"
        ]
    );
}

#[test]
fn config_discovery_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(run(root).contains("opentp.yaml not found"));
    let file = root.join("opentp.yaml");
    fs::write(&file, "opentp: 2026-01\n").unwrap();
    fs::write(root.join("opentp.cli.yaml"), "opentp: 2026-09\n").unwrap();
    assert!(run(root).contains("Run \"opentp migrate\""));
    fs::write(&file, "opentp: 2025-01\n").unwrap();
    assert!(run(root).contains("Unsupported OpenTrackPlan schema version '2025-01'"));
    fs::write(&file, "opentp: 2026-09\n").unwrap();
    assert!(run(root).contains("Missing required field: info"));
    fs::write(&file,"opentp: 2026-09\ninfo: { title: test, version: '1' }\nspec:\n  paths: {events: {root: /events, template: '{event}.yaml'}}\n  events: {taxonomy: {}, payload: {targets: {all: [test]}}}\n").unwrap();
    let doc = config::load(root, None, Log::new("", false).unwrap()).unwrap();
    assert_eq!(doc.value["opentp"], "2026-09");
    fs::write(root.join("opentp.yml"), "x: y").unwrap();
    assert!(run(root).contains("Both opentp.yaml and opentp.yml exist"));
    assert_eq!(
        TOOL_FILES,
        [
            "opentp.yaml",
            "opentp.yml",
            "opentp.cli.yaml",
            "opentp.cli.yml"
        ]
    );
}
#[test]
fn dictionary_discovery() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for tool in TOOL_FILES {
        fs::write(root.join(tool), "opentp: 2026-09").unwrap()
    }
    for (name, values) in [
        ("areas.yml", "auth, settings"),
        ("teams.yaml", "web"),
        ("teams.yml", "mobile"),
    ] {
        fs::write(
            root.join(name),
            format!("opentp: 2026-09\ndict:\n  type: string\n  values: [{values}]\n"),
        )
        .unwrap();
    }
    let (dicts, errors) = dictionaries(root, root, false).unwrap();
    assert_eq!(dicts.len(), 2);
    assert_eq!(dicts["areas"], ["auth", "settings"]);
    assert_eq!(dicts["teams"], ["web"]);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].event, "dictionaries/teams.yml");
    assert_eq!(
        errors[0].message,
        "Both teams.yaml and teams.yml exist; keep one (teams.yaml is used)"
    );
    fs::write(
        root.join("old.yaml"),
        "opentp: 2026-01\nx-opentp: {}\ndict:\n  type: string\n  values: [a]\n",
    )
    .unwrap();
    for (pinned, expected) in [
        (false, "Run \"opentp migrate\""),
        (true, "Pin a plan ref whose files are all on 2026-09."),
    ] {
        let (dicts, issues) = dictionaries(root, root, pinned).unwrap();
        assert_eq!(dicts["old"], ["a"]);
        assert_eq!(issues.len(), 3);
        assert_eq!(issues[0].path, "x-opentp");
        assert_eq!(issues[1].path, "opentp");
        assert!(issues[1].message.contains(expected));
    }
}
