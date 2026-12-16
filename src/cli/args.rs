use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Command {
    #[default]
    Validate,
    Fix,
    Generate,
    Import,
    Migrate,
    Mcp,
    Help,
    Version,
}

#[derive(Default, Debug)]
pub struct Options {
    pub command: Command,
    pub root: PathBuf,
    pub cli_config: Option<PathBuf>,
    pub verbose: bool,
    pub json: bool,
    pub allow_plugins: bool,
    pub external_rules: Vec<PathBuf>,
    pub external_transforms: Vec<PathBuf>,
    pub external_generators: Vec<PathBuf>,
    pub fail_on: Vec<String>,
    pub check: bool,
    pub dry_run: bool,
    pub force: bool,
    pub import_file: Option<PathBuf>,
    pub generator: Option<String>,
    pub output: Option<String>,
    pub file: Option<String>,
    pub target: Option<String>,
    pub pretty: Option<bool>,
    pub taxonomy: Vec<(String, String)>,
}

struct Flag {
    name: String,
    raw: String,
    value: Option<String>,
}

const NAMED: &[&str] = &[
    "output",
    "file",
    "target",
    "taxonomy",
    "pretty",
    "no-pretty",
];
const STRINGS: &[&str] = &[
    "root",
    "cli-config",
    "external-rules",
    "external-transforms",
    "external-generators",
    "fail-on",
    "output",
    "file",
    "target",
    "taxonomy",
];
const SWITCHES: &[&str] = &[
    "json",
    "fix",
    "allow-plugins",
    "check",
    "dry-run",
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
    let mut it = args.into_iter();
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
            let value = if STRINGS.contains(&name) {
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
            "fix" => Command::Fix,
            "generate" => Command::Generate,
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

        let mut named = None;
        for Flag { name, raw, value } in flags {
            let flag = name.as_str();
            let ok = match flag {
                "root" | "cli-config" | "verbose" => true,
                "fix" => matches!(command, Command::Validate | Command::Fix),
                "json" => !matches!(command, Command::Generate | Command::Mcp),
                "check" => command == Command::Migrate,
                "dry-run" => matches!(command, Command::Migrate | Command::Import),
                "force" => command == Command::Import,
                "allow-plugins" | "external-transforms" => command != Command::Migrate,
                "fail-on" => matches!(command, Command::Validate | Command::Fix | Command::Mcp),
                "external-rules" => !matches!(command, Command::Generate | Command::Migrate),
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
                "root" => o.root = v.into(),
                "cli-config" => o.cli_config = Some(v.into()),
                "verbose" => o.verbose = true,
                "json" => o.json = true,
                "fix" => o.command = Command::Fix,
                "check" => o.check = true,
                "dry-run" => o.dry_run = true,
                "force" => o.force = true,
                "allow-plugins" => o.allow_plugins = true,
                "external-rules" => o.external_rules.push(v.into()),
                "external-transforms" => o.external_transforms.push(v.into()),
                "external-generators" => o.external_generators.push(v.into()),
                "output" => o.output = Some(v),
                "file" => o.file = Some(v),
                "target" => o.target = Some(v),
                "pretty" | "no-pretty" => o.pretty = Some(flag == "pretty"),
                "fail-on" => {
                    for id in v.split(',').map(str::trim) {
                        if !matches!(id, "overlap" | "unknownCheck") {
                            return Err(format!(
                                "Unknown --fail-on id '{id}'. Expected one of: overlap, unknownCheck"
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
            Command::Generate => {
                o.generator = words.next();
                if o.generator.is_none()
                    && let Some(raw) = named
                {
                    return Err(format!(
                        "Option '{raw}' needs a generator name: opentp generate <name> (generate.run entries in opentp.cli.yaml set their own)"
                    ));
                }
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
        if let Some(arg) = words.next() {
            return Err(format!("Unexpected argument '{arg}'"));
        }
        Ok(o)
    }

    pub fn plugins_allowed(flag: bool, env: Option<&str>) -> bool {
        flag || env == Some("1")
    }
    pub fn from_env(args: Vec<String>) -> Result<Self, String> {
        let root = std::env::var_os("OPENTP_ROOT")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let mut o = Self::parse(args, root)?;
        if matches!(o.command, Command::Help | Command::Version) {
            return Ok(o);
        }
        o.allow_plugins = Self::plugins_allowed(
            o.allow_plugins,
            std::env::var("OPENTP_ALLOW_PLUGINS").ok().as_deref(),
        );
        for (kind, dirs) in [
            ("rules", &o.external_rules),
            ("transforms", &o.external_transforms),
            ("generators", &o.external_generators),
        ] {
            for dir in dirs {
                if !dir.is_dir() {
                    let abs = std::path::absolute(dir).map_err(|e| e.to_string())?;
                    return Err(format!(
                        "--external-{kind}: directory not found: {}",
                        abs.display()
                    ));
                }
            }
        }
        Ok(o)
    }
}
