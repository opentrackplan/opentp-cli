use crate::{checks::TOOL_RULES, config::settings::REMOVED_PLUGINS};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Command {
    #[default]
    Validate,
    Init,
    Fix,
    Generate,
    Match,
    Coverage,
    Overlap,
    Diff,
    Serve,
    Import,
    Migrate,
    Mcp,
    Help,
    Version,
}

#[derive(Clone, Debug, Default)]
pub struct CoverageOptions {
    pub input: Option<PathBuf>,
    pub metrics: Option<std::net::SocketAddr>,
    pub follow: bool,
    pub window: Option<i64>,
    pub limit: Option<u64>,
    pub workers: Option<usize>,
}

#[derive(Clone, Default, Debug)]
pub struct InitOptions {
    pub targets: Vec<String>,
    pub title: Option<String>,
    pub event_field: Option<String>,
}

#[derive(Clone, Default, Debug)]
pub struct Options {
    pub command: Command,
    pub coverage: CoverageOptions,
    pub init: InitOptions,
    pub root: PathBuf,
    pub cli_config: Option<PathBuf>,
    pub verbose: bool,
    pub json: bool,
    pub locations: bool,
    pub fail_on: Vec<String>,
    pub check: bool,
    pub offline: bool,
    pub dry_run: bool,
    pub accept_required_values: bool,
    pub to_november: bool,
    pub to_december: bool,
    pub force: bool,
    pub expect_preview: Option<String>,
    pub import_file: Option<PathBuf>,
    pub generator: Option<String>,
    pub package: Option<String>,
    pub output: Option<String>,
    pub file: Option<String>,
    pub target: Option<String>,
    pub full: bool,
    pub hit: Option<PathBuf>,
    pub expect: Option<String>,
    pub event: Option<String>,
    pub current_only: bool,
    pub base: Option<String>,
    pub base_dir: Option<PathBuf>,
    pub markdown: bool,
    pub port: Option<u16>,
    pub pretty: Option<bool>,
    pub taxonomy: Vec<(String, String)>,
}

struct Flag {
    name: String,
    raw: String,
    value: Option<String>,
}

const NAMED: &[&str] = &[
    "full",
    "output",
    "package",
    "file",
    "target",
    "taxonomy",
    "pretty",
    "no-pretty",
];
const STRINGS: &[&str] = &[
    "coverage",
    "window",
    "limit",
    "workers",
    "base",
    "base-dir",
    "title",
    "event-field",
    "expect-preview",
    "expect",
    "event",
    "format",
    "port",
    "to",
    "root",
    "cli-config",
    "fail-on",
    "output",
    "package",
    "file",
    "target",
    "taxonomy",
];
const SWITCHES: &[&str] = &[
    "offline",
    "follow",
    "locations",
    "json",
    "full",
    "current-only",
    "fix",
    "check",
    "dry-run",
    "accept-required-values",
    "verbose",
    "force",
    "help",
    "version",
    "pretty",
    "no-pretty",
];
const SHORT: &[(char, &str)] = &[
    ('r', "root"),
    ('o', "output"),
    ('f', "fix"),
    ('v', "verbose"),
    ('h', "help"),
    ('V', "version"),
];

fn tokens(args: Vec<String>) -> Result<(Vec<Flag>, Vec<String>), String> {
    let mut flags = vec![];
    let mut words = vec![];
    let mut it = args.into_iter().peekable();
    while let Some(arg) = it.next() {
        if arg == "--" {
            words.extend(it);
            break;
        }
        if arg == "-" || !arg.starts_with('-') {
            words.push(arg);
            continue;
        }
        let mut push = |name: &str, raw: String, inline: Option<String>| -> Result<(), String> {
            if matches!(
                name,
                "allow-plugins" | "external-rules" | "external-transforms" | "external-generators"
            ) {
                return Err(format!(
                    "Option '{raw}' was removed in opentp 0.12. {REMOVED_PLUGINS}"
                ));
            }
            if matches!(
                name,
                "source" | "connections" | "partitions" | "since" | "from" | "until" | "checkpoint"
            ) {
                return Err(format!(
                    "Unknown option '--{name}'. Select records upstream and pipe processed JSONL into 'opentp coverage -'."
                ));
            }
            let value = if name == "metrics" {
                match inline {
                    Some(v) => Some(v),
                    None if it
                        .peek()
                        .is_some_and(|v| v.parse::<std::net::SocketAddr>().is_ok()) =>
                    {
                        it.next()
                    }
                    None => Some("127.0.0.1:9108".into()),
                }
            } else if STRINGS.contains(&name) {
                if inline.is_some() {
                    inline
                } else {
                    let Some(v) = it.next() else {
                        let description = SHORT
                            .iter()
                            .find(|f| f.1 == name)
                            .map(|(c, _)| format!("-{c}, "))
                            .unwrap_or_default();
                        return Err(format!(
                            "Option '{description}--{name} <value>' argument missing"
                        ));
                    };
                    if v.len() > 1 && v.starts_with('-') {
                        let hint = if raw.starts_with("--") {
                            format!("'{raw}=-XYZ'")
                        } else {
                            format!("'--{name}=-XYZ' or '{raw}-XYZ'")
                        };
                        return Err(format!(
                            "Option '{raw}' argument is ambiguous.\nDid you forget to specify the option argument for '{raw}'?\nTo specify an option argument starting with a dash use {hint}."
                        ));
                    }
                    Some(v)
                }
            } else if SWITCHES.contains(&name) {
                if inline.is_some() {
                    return Err(format!("Option '{raw}' does not take an argument"));
                }
                None
            } else {
                return Err(format!("Unknown option '{raw}'"));
            };
            flags.push(Flag {
                name: name.to_owned(),
                raw,
                value,
            });
            Ok(())
        };
        if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = long
                .split_once('=')
                .map_or((long, None), |(n, v)| (n, Some(v.to_owned())));
            push(name, format!("--{name}"), value)?;
        } else {
            let mut chars = arg[1..].chars();
            while let Some(c) = chars.next() {
                let name = SHORT
                    .iter()
                    .find(|t| t.0 == c)
                    .ok_or_else(|| format!("Unknown option '-{c}'"))?
                    .1;
                let takes = STRINGS.contains(&name);
                let rest = chars.as_str();
                push(
                    name,
                    format!("-{c}"),
                    (takes && !rest.is_empty()).then(|| rest.to_string()),
                )?;
                if takes {
                    break;
                }
            }
        }
    }
    Ok((flags, words))
}

impl Options {
    pub fn parse(args: Vec<String>, root: PathBuf) -> Result<Self, String> {
        let (flags, words) = tokens(args)?;
        let mut words = words.into_iter();
        let cmd = words.next().unwrap_or_else(|| "validate".into());
        let command = match cmd.as_str() {
            "validate" => Command::Validate,
            "init" => Command::Init,
            "fix" => Command::Fix,
            "generate" => Command::Generate,
            "match" => Command::Match,
            "coverage" => Command::Coverage,
            "overlap" => Command::Overlap,
            "diff" => Command::Diff,
            "serve" => Command::Serve,
            "mcp" => Command::Mcp,
            "import" => Command::Import,
            "migrate" => Command::Migrate,
            "help" => Command::Help,
            "version" => Command::Version,
            _ => return Err(format!("Unknown command '{cmd}'")),
        };
        let mut o = Self {
            command,
            root,
            ..Self::default()
        };
        let has = |name: &str| flags.iter().any(|f| f.name == name);
        if matches!(command, Command::Help | Command::Version)
            && !has("help")
            && !has("version")
            && let Some(w) = words.next()
        {
            return Err(format!("Unexpected argument '{w}'"));
        }
        if has("help") || command == Command::Help {
            o.command = Command::Help;
            return Ok(o);
        }
        if has("version") || command == Command::Version {
            o.command = Command::Version;
            return Ok(o);
        }

        if command == Command::Migrate && has("expect-preview") && (has("dry-run") || has("check"))
        {
            return Err("--expect-preview requires a December migration apply".into());
        }
        if has("expect-preview") && has("dry-run") {
            return Err(
                "Use --expect-preview only when applying an import, without --dry-run".into(),
            );
        }
        if has("offline") && has("fix") {
            return Err("--offline cannot be used with --fix".into());
        }
        if has("base") && has("base-dir") {
            return Err("Use either --base or --base-dir".into());
        }
        if has("locations")
            && (!has("json") || has("fix") || !matches!(command, Command::Validate | Command::Diff))
        {
            return Err("--locations requires validate --json or diff --json without --fix".into());
        }
        if has("format") && has("json") {
            return Err("Use either --format or --json".into());
        }
        let mut named = None;
        let mut seen = std::collections::HashSet::new();
        for Flag { name, raw, value } in flags {
            let flag = name.as_str();
            if command == Command::Init && flag != "target" && !seen.insert(name.clone()) {
                return Err(format!("Specify --{flag} only once"));
            }
            if matches!(
                command,
                Command::Match
                    | Command::Overlap
                    | Command::Diff
                    | Command::Serve
                    | Command::Coverage
            ) && flag != "fail-on"
                && !seen.insert(name.clone())
            {
                return Err(format!("Specify --{flag} only once"));
            }
            let ok = match flag {
                "root" | "verbose" => true,
                "cli-config" => !matches!(command, Command::Init | Command::Diff),
                "title" | "event-field" => command == Command::Init,
                "target" if command == Command::Init => true,
                "target" => matches!(
                    command,
                    Command::Match
                        | Command::Overlap
                        | Command::Generate
                        | Command::Coverage
                        | Command::Serve
                ),
                "current-only" => matches!(command, Command::Match | Command::Overlap),
                "event" => command == Command::Overlap,
                "expect" => command == Command::Match,
                "base" | "base-dir" | "format" => command == Command::Diff,
                "port" | "coverage" => command == Command::Serve,
                "metrics" | "window" | "follow" | "workers" => {
                    matches!(command, Command::Serve | Command::Coverage)
                }
                "limit" => command == Command::Coverage,
                "offline" => matches!(command, Command::Validate | Command::Generate),
                "fix" => matches!(command, Command::Validate | Command::Fix),
                "locations" => matches!(command, Command::Validate | Command::Diff),
                "json" => !matches!(command, Command::Generate | Command::Mcp | Command::Serve),
                "check" => matches!(command, Command::Migrate | Command::Generate),
                "accept-required-values" | "to" => command == Command::Migrate,
                "dry-run" => matches!(command, Command::Migrate | Command::Import | Command::Init),
                "force" => command == Command::Import,
                "expect-preview" => matches!(command, Command::Import | Command::Migrate),
                "fail-on" => matches!(
                    command,
                    Command::Validate | Command::Fix | Command::Mcp | Command::Diff
                ),
                _ => command == Command::Generate,
            };
            if !ok {
                return Err(format!("Option '{raw}' cannot be used with '{cmd}'"));
            }
            if value.as_deref() == Some("") {
                return Err(format!("Option '{raw}' needs a non-empty value"));
            }
            if NAMED.contains(&flag) {
                named.get_or_insert(raw);
            }
            let v = value.unwrap_or_default();
            match flag {
                "package" => o.package = Some(v),
                "root" => o.root = v.into(),
                "cli-config" => o.cli_config = Some(v.into()),
                "verbose" => o.verbose = true,
                "locations" => o.locations = true,
                "json" => o.json = true,
                "full" => o.full = true,
                "current-only" => o.current_only = true,
                "expect" => o.expect = Some(v),
                "event" => o.event = Some(v),
                "base" => o.base = Some(v),
                "base-dir" => o.base_dir = Some(v.into()),
                "coverage" => o.coverage.input = Some(v.into()),
                "metrics" => {
                    o.coverage.metrics = Some(v.parse().map_err(
                        |_| "--metrics expects an IP address and port such as 127.0.0.1:9108",
                    )?)
                }
                "window" => o.coverage.window = Some(crate::coverage::config::window_seconds(&v)?),
                "follow" => o.coverage.follow = true,
                "limit" => {
                    o.coverage.limit = Some(
                        v.parse()
                            .ok()
                            .filter(|n| (1..=9_007_199_254_740_991).contains(n))
                            .ok_or("--limit must be a positive safe integer")?,
                    )
                }
                "workers" => {
                    o.coverage.workers = Some(
                        v.parse()
                            .ok()
                            .filter(|n| (1..=32).contains(n))
                            .ok_or("--workers must be from 1 to 32")?,
                    )
                }
                "port" => {
                    o.port = Some(
                        v.parse()
                            .map_err(|_| "--port must be an integer from 0 to 65535")?,
                    )
                }
                "format" => match v.as_str() {
                    "text" => (),
                    "json" => o.json = true,
                    "markdown" => o.markdown = true,
                    _ => return Err("--format must be text, json or markdown".into()),
                },
                "fix" => o.command = Command::Fix,
                "offline" => o.offline = true,
                "check" => o.check = true,
                "dry-run" => o.dry_run = true,
                "accept-required-values" => o.accept_required_values = true,
                "to" if v != crate::SPEC_VERSION && v != crate::NOVEMBER_VERSION => {
                    return Err(format!(
                        "Unsupported migration target '{v}'. Use --to 2026-11 or --to {} or omit --to for the 2026-01 to 2026-09 migration.",
                        crate::SPEC_VERSION
                    ));
                }
                "to" if o.to_november || o.to_december => {
                    return Err("Specify --to only once".into());
                }
                "to" if v == crate::SPEC_VERSION => o.to_december = true,
                "to" => o.to_november = true,
                "force" => o.force = true,
                "expect-preview" => {
                    if o.expect_preview.is_some() {
                        return Err("Specify --expect-preview only once".into());
                    }
                    if !v.strip_prefix("v1-").is_some_and(|s| {
                        s.len() == 64
                            && s.bytes()
                                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                    }) {
                        return Err(
                            "--expect-preview needs the previewId from import --dry-run --json"
                                .into(),
                        );
                    }
                    o.expect_preview = Some(v)
                }
                "output" => o.output = Some(v),
                "file" => o.file = Some(v),
                "title" => o.init.title = Some(v),
                "event-field" => o.init.event_field = Some(v),
                "target" if command == Command::Init => o.init.targets.push(v),
                "target" => o.target = Some(v),
                "pretty" | "no-pretty" => o.pretty = Some(flag == "pretty"),
                "fail-on" => {
                    let rules = if command == Command::Diff {
                        &["breaking", "new-overlap"][..]
                    } else {
                        TOOL_RULES
                    };
                    for id in v.split(',').map(str::trim) {
                        if !rules.contains(&id) {
                            return Err(format!(
                                "Unknown --fail-on id '{id}'. Expected one of: {}",
                                rules.join(", ")
                            ));
                        }
                        if !o.fail_on.iter().any(|i| i == id) {
                            o.fail_on.push(id.to_owned())
                        }
                    }
                }
                "taxonomy" => {
                    let (field,value)=v.split_once('=').filter(|(k,_)|!k.is_empty()).ok_or_else(||format!("Option '--taxonomy' needs <field>=<value> (e.g. --taxonomy area=auth), got '{v}'"))?;
                    o.taxonomy.push((field.to_owned(), value.to_owned()));
                }
                _ => unreachable!(),
            }
        }
        match command {
            Command::Init => super::init::check_options(&o.init)?,
            Command::Generate => {
                o.generator = words.next();
                if o.generator.is_none()
                    && let Some(raw) = named
                {
                    return Err(format!(
                        "Option '{raw}' needs a generator name: opentp generate <name> (generate.run entries in opentp.cli.yaml set their own)"
                    ));
                }
                if o.check && o.generator.is_some() && o.output.is_none() {
                    return Err(
                        "generate <name> --check requires --output <path> or -o <path>".into(),
                    );
                }
                if let Some(value) = &o.package {
                    if o.generator.as_deref() != Some("kotlin") {
                        return Err("--package requires generate kotlin".into());
                    }
                    crate::config::settings::kotlin_package(value)?;
                }
                if o.generator.as_deref() == Some("site")
                    && (o.pretty.is_some() || o.file.is_some())
                {
                    return Err(
                        "generate site does not accept --pretty, --no-pretty or --file".into(),
                    );
                }
                if o.full && !matches!(o.generator.as_deref(), Some("json" | "yaml")) {
                    return Err("--full requires generate json or generate yaml".into());
                }
            }
            Command::Coverage => {
                o.coverage.input = words.next().map(PathBuf::from);
            }
            Command::Serve
                if o.coverage.input.is_none()
                    && (o.coverage.window.is_some()
                        || o.coverage.metrics.is_some()
                        || o.coverage.follow
                        || o.coverage.workers.is_some()
                        || o.target.is_some()) =>
            {
                return Err("Use --coverage FILE or --coverage - with coverage options".into());
            }
            Command::Match => {
                o.hit = Some(
                    words
                        .next()
                        .ok_or("match needs a file or '-' for stdin")?
                        .into(),
                )
            }
            Command::Import => {
                o.import_file = Some(
                    words
                        .next()
                        .ok_or("import needs a file: opentp import <file>")?
                        .into(),
                )
            }
            _ => {}
        }
        o.coverage.follow |= o.coverage.window.is_some()
            || o.coverage.metrics.is_some()
            || (command == Command::Serve
                && o.coverage.input.as_deref() == Some(std::path::Path::new("-")));
        if let Some(arg) = words.next() {
            return Err(format!("Unexpected argument '{arg}'"));
        }
        Ok(o)
    }

    pub fn from_env(args: Vec<String>) -> Result<Self, String> {
        let root = std::env::var_os("OPENTP_ROOT")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let o = Self::parse(args, root)?;
        if !matches!(o.command, Command::Help | Command::Version) {
            for name in ["OPENTP_ALLOW_PLUGINS", "OPENTP_PLUGIN_RUNTIME"] {
                if std::env::var_os(name).is_some_and(|v| !v.is_empty()) {
                    return Err(format!("Unset {name}. {REMOVED_PLUGINS}"));
                }
            }
        }
        Ok(o)
    }
}
