//! Breaking change in 0.12. Old plugin declarations must never be silently
//! ignored, especially by commands that write a plan or export files.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn command(path: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_opentp"));
    cmd.current_dir(path).stdin(Stdio::null());
    for name in std::env::vars_os().map(|(key, _)| key) {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("OPENTP_")
        {
            cmd.env_remove(name);
        }
    }
    cmd
}

fn assert_rejected(cmd: &mut Command, name: &str) {
    let result = cmd.output().unwrap();
    let message = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(2), "{cmd:?}: {message}");
    assert!(result.stdout.is_empty(), "{cmd:?}");
    assert!(message.contains(name), "{name}: {message}");
    assert!(
        message.contains("JavaScript plugins are no longer supported") && message.contains("Rust"),
        "{message}"
    );
}

#[test]
fn removed_flags_and_environment() {
    let temp = tempfile::tempdir().unwrap();
    for (flag, action) in [
        ("--allow-plugins", "validate"),
        ("--external-transforms", "fix"),
        ("--external-rules", "validate"),
        ("--external-generators", "generate"),
    ] {
        for args in [
            vec![flag.into(), action.to_string()],
            vec![action.into(), format!("{flag}=./custom")],
        ] {
            assert_rejected(command(temp.path()).args(&args), flag);
        }
    }
    for (key, value) in [
        ("OPENTP_ALLOW_PLUGINS", "1"),
        ("OPENTP_PLUGIN_RUNTIME", "./untrusted"),
    ] {
        assert_rejected(command(temp.path()).env(key, value).arg("mcp"), key);
    }
    let output = command(temp.path()).arg("--help").output().unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(!help.contains("plugin") && !help.contains("--external-"));
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for item in fs::read_dir(root).unwrap() {
        let path = item.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot(&path));
        } else {
            files.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    files
}

fn fixture(dir: &Path, name: &str) {
    let source = Path::new("tests/data").join(name);
    for (file, bytes) in snapshot(&source) {
        let dest = dir.join(file.strip_prefix(&source).unwrap());
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, bytes).unwrap();
    }
}

#[test]
fn removed_settings_stop_writes() {
    for section in ["keygen", "checks", "generate"] {
        for args in [
            &["fix"][..],
            &["validate", "--fix"],
            &["import", "batch.yaml", "--force"],
            &["migrate"],
            &["generate", "json", "-o", "existing.json"],
            &["mcp"],
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            fixture(
                root,
                if args[0] == "migrate" {
                    "migrate-2026-01"
                } else {
                    "coverage-valid"
                },
            );
            fs::write(root.join("batch.yaml"), "opentp: 2026-09\n").unwrap();
            fs::write(root.join("existing.json"), "original\n").unwrap();
            let extra = if section == "keygen" {
                "  template: '{event}'\n"
            } else {
                ""
            };
            fs::write(
                root.join("opentp.cli.yaml"),
                format!("opentp: 2026-09\n{section}:\n{extra}  plugins: [custom]\n"),
            )
            .unwrap();
            let before = snapshot(root);
            assert_rejected(command(root).args(args), &format!("{section}.plugins"));
            assert_eq!(before, snapshot(root), "{section} {args:?}");
        }
    }
}

#[test]
fn pinned_plan_settings_are_checked() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fixture(&root.join("tracker"), "tracker");
    fixture(&root.join("app"), "application");
    fs::write(
        root.join("tracker/opentp.cli.yaml"),
        "opentp: 2026-09\nchecks: {plugins: [./custom]}\n",
    )
    .unwrap();
    assert_rejected(
        command(&root.join("app")).arg("validate"),
        "of the plan '../tracker': checks.plugins",
    );
}
#[test]
fn unknown_rule_cannot_be_provided_by_a_late_plugin() {
    // Removing only the plugin list must not bypass a dangling binding on export.
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fixture(root, "coverage-valid");
    let settings = root.join("opentp.cli.yaml");
    fs::write(
        settings,
        "opentp: 2026-09\nkeygen: { template: '{event}' }\nchecks:\n  bindings:\n    ticket: { rule: old-custom-rule }\n",
    )
    .unwrap();
    fs::write(root.join("export.json"), "original\n").unwrap();
    let before = snapshot(root);
    for args in [
        &["validate"][..],
        &["fix"],
        &["generate", "json", "-o", "export.json"],
        &["mcp"],
    ] {
        let output = command(root).args(args).output().unwrap();
        let err = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {err}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(
            err.contains("checks.bindings.ticket.rule: unknown rule 'old-custom-rule'"),
            "{args:?}: {err}"
        );
        assert!(err.contains("built-in check or a webhook binding"));
        assert_eq!(before, snapshot(root), "{args:?}");
    }
}
