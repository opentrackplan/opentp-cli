use opentp::cli::{Command, Options};
use std::path::{Path, PathBuf};
use std::process::Command as Process;

fn parse(line: &str) -> Options {
    Options::parse(
        line.split_whitespace().map(str::to_owned).collect(),
        "/plan".into(),
    )
    .unwrap()
}

#[test]
fn arguments_and_defaults() {
    // Linking the library and parsing argv are independent of starting a command.
    let empty = parse("");
    assert_eq!(empty.command, Command::Validate);
    assert_eq!(empty.root, Path::new("/plan"));
    assert!(!empty.allow_plugins && empty.fail_on.is_empty());
    let o = parse(
        "-r ./a -v validate --json --external-rules r1 --external-rules=r2 --external-transforms t1",
    );
    assert_eq!(o.root, Path::new("./a"));
    assert!(o.verbose && o.json);
    assert_eq!(o.external_rules, [PathBuf::from("r1"), PathBuf::from("r2")]);
    assert_eq!(o.external_transforms, [PathBuf::from("t1")]);
    assert_eq!(parse("--root=./b -f").command, Command::Fix);
    assert!(parse("fix --json").json);
    let imported = parse("import task.yaml --force");
    assert!(imported.force);
    assert_eq!(
        imported.import_file.as_deref(),
        Some(Path::new("task.yaml"))
    );
    let o = parse("--cli-config ci/opentp.cli.yaml --allow-plugins --fail-on overlap");
    assert!(o.allow_plugins);
    assert_eq!(
        o.cli_config.as_deref(),
        Some(Path::new("ci/opentp.cli.yaml"))
    );
    assert_eq!(o.fail_on, ["overlap"]);
    assert_eq!(
        parse("fix --fail-on=unknownCheck,overlap --fail-on overlap").fail_on,
        ["unknownCheck", "overlap"]
    );
    let o = parse(
        "mcp -r ./plan --external-rules r --external-transforms t --fail-on unknownCheck --allow-plugins",
    );
    assert_eq!(o.command, Command::Mcp);
    assert_eq!(o.root, Path::new("./plan"));
    assert_eq!(o.external_rules, [PathBuf::from("r")]);
    assert_eq!(o.external_transforms, [PathBuf::from("t")]);
    assert_eq!(o.fail_on, ["unknownCheck"]);
    assert!(o.allow_plugins);
}
#[test]
fn named_and_configured_generators() {
    for line in [
        "generate json -o x.json",
        "generate -o x.json json",
        "-o x.json generate json",
        "generate --output=x.json json",
    ] {
        let o = parse(line);
        assert_eq!(o.command, Command::Generate);
        assert_eq!(o.generator.as_deref(), Some("json"));
        assert_eq!(o.output.as_deref(), Some("x.json"));
    }
    let template = parse(
        "generate template --file t.hbs --external-generators g --external-transforms=t --cli-config=x.yml --allow-plugins",
    );
    assert_eq!(template.file.as_deref(), Some("t.hbs"));
    assert_eq!(template.external_generators, [PathBuf::from("g")]);
    assert_eq!(template.external_transforms, [PathBuf::from("t")]);
    assert!(template.allow_plugins);
    assert_eq!(template.cli_config.as_deref(), Some(Path::new("x.yml")));
    assert_eq!(
        parse("generate json --taxonomy area=auth --taxonomy=area=crm --taxonomy x=a=b").taxonomy,
        [
            ("area".into(), "auth".into()),
            ("area".into(), "crm".into()),
            ("x".into(), "a=b".into())
        ]
    );
    let ts = parse("generate ts --target web -o e.ts");
    assert_eq!(ts.target.as_deref(), Some("web"));
    assert_eq!(ts.output.as_deref(), Some("e.ts"));
    for (flags, expected) in [
        ("", None),
        ("--no-pretty", Some(false)),
        ("--no-pretty --pretty", Some(true)),
        ("--pretty --no-pretty", Some(false)),
    ] {
        assert_eq!(parse(&format!("generate json {flags}")).pretty, expected)
    }
    for line in ["generate", "generate --allow-plugins"] {
        let o = parse(line);
        assert_eq!(o.command, Command::Generate);
        assert!(
            o.generator.is_none() && o.output.is_none() && o.target.is_none() && o.pretty.is_none()
        );
    }
}

#[test]
fn help_version_and_usage() {
    for line in [
        "help",
        "validate -h",
        "generate --help",
        "help --root x -v",
        "validate extra --help",
        "help extra --help",
        "mcp --help",
    ] {
        assert_eq!(parse(line).command, Command::Help);
    }
    for line in ["version", "-V", "--version", "generate json --version"] {
        assert_eq!(parse(line).command, Command::Version);
    }
    for line in [
        ["valdiate", ""],
        ["help", "validate"],
        ["version", "foo"],
        ["validate", ""],
    ] {
        let out = Process::new(env!("CARGO_BIN_EXE_opentp"))
            .args(line.iter().filter(|s| !s.is_empty()))
            .env("OPENTP_LOG_LEVEL", "incorrect")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.stdout.is_empty() && err.contains("Usage: opentp"));
        assert!(err.contains(match line[0] {
            "valdiate" => "Unknown command 'valdiate'",
            "validate" => "Invalid OPENTP_LOG_LEVEL",
            _ => "Unexpected argument",
        }))
    }
    for (flag, marker) in [("--help", "Exit codes:"), ("-V", "opentp v")] {
        let out = Process::new(env!("CARGO_BIN_EXE_opentp"))
            .arg(flag)
            .env("OPENTP_LOG_LEVEL", "incorrect")
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty());
        assert!(String::from_utf8_lossy(&out.stdout).contains(marker))
    }
}

#[test]
fn invalid_arguments() {
    let cases: Vec<(Vec<String>, String)> =
        serde_json::from_str(include_str!("compat/invalid-arguments.json")).unwrap();
    assert_eq!(cases.len(), 34);
    for (i, (args, message)) in cases.into_iter().enumerate() {
        let err = Options::parse(args, PathBuf::new()).unwrap_err();
        assert!(
            err.contains(&message),
            "TS-{:04} {err} did not contain {message}",
            45 + i
        );
    }
}
#[test]
fn migrate_arguments() {
    let opts = parse("migrate --check --dry-run --json -v --root ./plan");
    assert_eq!(opts.command, Command::Migrate);
    assert!(opts.check && opts.dry_run && opts.json && opts.verbose);
    assert_eq!(opts.root, Path::new("./plan"));
    let plain = parse("migrate");
    assert!(!plain.check && !plain.dry_run);
    for (args, message) in [
        ("migrate --fix", "--fix"),
        (
            "migrate --fail-on overlap",
            "Option '--fail-on' cannot be used with 'migrate'",
        ),
        (
            "validate --check",
            "Option '--check' cannot be used with 'validate'",
        ),
        ("generate json --dry-run", "--dry-run"),
        ("migrate now", "Unexpected argument 'now'"),
    ] {
        let err = Options::parse(
            args.split_whitespace().map(str::to_owned).collect(),
            PathBuf::new(),
        )
        .unwrap_err();
        assert!(err.contains(message), "{err}");
    }
}
