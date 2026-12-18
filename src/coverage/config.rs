use crate::{
    cli::{Command, CoverageOptions, Options},
    config::{files, plan::Plan},
    snapshot::Snapshot,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const MAX_COUNT: u64 = 9_007_199_254_740_991;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    source: Option<String>,
    target: Option<Mapping>,
    #[serde(default)]
    sources: BTreeMap<String, Source>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    field: String,
    map: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Source {
    Jsonl {
        file: PathBuf,
    },
    Kafka {
        connection: String,
        topic: String,
        start: Option<String>,
        since: Option<String>,
    },
    ClickHouse {
        connection: String,
        database: String,
        table: String,
        timestamp: String,
        columns: Vec<String>,
        since: Option<String>,
    },
}
impl Source {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Jsonl { .. } => "jsonl",
            Self::Kafka { .. } => "kafka",
            Self::ClickHouse { .. } => "clickhouse",
        }
    }
}

#[derive(Clone, serde::Serialize)]
pub struct Routing {
    pub targets: Vec<String>,
    pub field: Option<String>,
    map: BTreeMap<String, usize>,
}
impl Routing {
    fn new(
        snapshot: &Snapshot,
        fixed: Option<&str>,
        mapping: Option<Mapping>,
    ) -> Result<Self, String> {
        if let Some(map) = mapping.as_ref() {
            for id in map.map.values() {
                snapshot.check_target(id)?;
            }
        }
        if let Some(id) = fixed {
            snapshot.check_target(id)?;
            return Ok(Self {
                targets: vec![id.into()],
                field: None,
                map: BTreeMap::new(),
            });
        }
        if let Some(mapping) = mapping {
            let targets: Vec<String> = mapping
                .map
                .values()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let map = mapping
                .map
                .into_iter()
                .map(|(k, v)| (k, targets.binary_search(&v).unwrap()))
                .collect();
            return Ok(Self {
                targets,
                map,
                field: Some(mapping.field),
            });
        }
        let targets: Vec<_> = snapshot.plan.bases.keys().cloned().collect();
        if targets.len() != 1 {
            return Err(
                "Select one --target or configure coverage.target.field and coverage.target.map"
                    .into(),
            );
        }
        Ok(Self {
            targets,
            field: None,
            map: BTreeMap::new(),
        })
    }
    pub fn route(&self, hit: &Value) -> Result<usize, &'static str> {
        let Some(field) = &self.field else {
            return Ok(0);
        };
        match hit.get(field) {
            None => Err("missingTarget"),
            Some(Value::Null) => Err("nullTarget"),
            Some(Value::String(value)) => self.map.get(value).copied().ok_or("unmappedTarget"),
            _ => Err("invalidTargetType"),
        }
    }
}

pub fn seconds(value: &str) -> Result<i64, String> {
    let err = "Expected a positive duration such as 30s, 15m, 2h or 7d";
    let n = value.strip_suffix(['s', 'm', 'h', 'd']).ok_or(err)?;
    if !n.bytes().all(|c| c.is_ascii_digit()) {
        return Err(err.into());
    }
    let unit = match value.as_bytes().last() {
        Some(b's') => 1,
        Some(b'm') => 60,
        Some(b'h') => 3600,
        _ => 86400,
    };
    n.parse::<i64>()
        .ok()
        .and_then(|v| v.checked_mul(unit))
        .filter(|&v| v > 0 && v <= i64::MAX / 1000)
        .ok_or_else(|| err.into())
}

fn settings(value: &Value) -> Result<Settings, String> {
    let settings: Settings =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid coverage settings")?;
    if let Some(name) = &settings.source
        && !settings.sources.contains_key(name)
    {
        return Err("coverage.source must name an entry in coverage.sources".into());
    }
    if let Some(mapping) = &settings.target
        && mapping.map.is_empty()
    {
        return Err("coverage.target.map must contain at least one route".into());
    }
    for (name, src) in &settings.sources {
        let since = match src {
            Source::Jsonl { file } => {
                if file == Path::new("-")
                    || file.is_absolute()
                    || file.components().any(|c| {
                        !matches!(
                            c,
                            std::path::Component::Normal(_) | std::path::Component::CurDir
                        )
                    })
                {
                    return Err(format!(
                        "coverage.sources.{name}.file must be a relative file inside the settings directory"
                    ));
                }
                continue;
            }
            Source::Kafka { topic, since, .. } => {
                if topic.len() > 249
                    || matches!(topic.as_str(), "." | "..")
                    || !topic
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                {
                    return Err(format!("coverage.sources.{name}.topic is invalid"));
                }
                since
            }
            Source::ClickHouse {
                database,
                table,
                timestamp,
                columns,
                since,
                ..
            } => {
                if columns.iter().collect::<BTreeSet<_>>().len() != columns.len() {
                    return Err(format!(
                        "coverage.sources.{name}.columns contains a duplicate"
                    ));
                }
                for id in [database, table, timestamp].into_iter().chain(columns) {
                    if !id
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
                        || id.is_empty()
                    {
                        return Err(format!(
                            "coverage.sources.{name} needs simple ClickHouse identifiers. Use a view for custom expressions"
                        ));
                    }
                }
                since
            }
        };
        if let Some(v) = since {
            seconds(v).map_err(|e| format!("coverage.sources.{name}.since: {e}"))?;
        }
    }
    Ok(settings)
}
pub(crate) fn check(value: &Value) -> Result<(), String> {
    settings(value).map(drop)
}

fn file_path(plan: &Plan, rel: &Path) -> Result<PathBuf, String> {
    let dir = plan
        .settings_path
        .as_ref()
        .and_then(|f| f.parent())
        .ok_or("Missing source settings directory")?;
    let mut path = dir.to_owned();
    for piece in rel.components() {
        path.push(piece);
        if path.is_symlink() {
            return Err("Configured JSONL paths cannot follow symbolic links".into());
        }
    }
    if !path.is_file() {
        return Err("Configured JSONL source is not a regular file".into());
    }
    Ok(path)
}

pub struct Request {
    pub source: Source,
    pub routing: Routing,
    pub options: CoverageOptions,
    pub window: Option<i64>,
}
impl Request {
    pub fn new(snapshot: &Snapshot, cli: &Options) -> Result<Self, String> {
        let mut cfg = snapshot
            .plan
            .settings
            .get("coverage")
            .map(settings)
            .transpose()?
            .unwrap_or_default();
        let mut options = cli.coverage.clone();
        let source = if let Some(file) = &options.input {
            Source::Jsonl {
                file: if file == Path::new("-") {
                    file.clone()
                } else {
                    files::absolute(file)
                },
            }
        } else {
            let name = options
                .source
                .as_ref()
                .or(cfg.source.as_ref())
                .ok_or("coverage needs FILE, '-' for stdin or --source NAME")?;
            match cfg
                .sources
                .remove(name)
                .ok_or("Unknown source. Define it in coverage.sources")?
            {
                Source::Jsonl { file } => Source::Jsonl {
                    file: file_path(&snapshot.plan, &file)?,
                },
                source => source,
            }
        };
        let kafka = matches!(source, Source::Kafka { .. });
        if cli.command == Command::Serve && kafka {
            options.follow = true;
        }
        if !kafka
            && (options.from.is_some()
                || options.until.is_some()
                || options.partitions.is_some()
                || options.follow
                || options.checkpoint.is_some()
                || options.workers.is_some())
        {
            return Err(
                "Offsets, partitions, workers, --follow and --checkpoint require a Kafka source"
                    .into(),
            );
        }
        if matches!(source, Source::Jsonl { .. })
            && (options.since.is_some() || options.connections.is_some())
        {
            return Err("JSONL does not support --since or --connections".into());
        }
        if options.from.is_some() && options.since.is_some() {
            return Err("Use either --from or --since".into());
        }
        if options.follow && options.until.is_some() {
            return Err("--until requires a finite scan".into());
        }
        let window = options.window.as_deref().map(seconds).transpose()?;
        if let Some(width) = window
            && (!options.follow || !(60..=3600).contains(&width) || width % 60 != 0)
        {
            return Err("--window requires a live Kafka source and 1 to 60 whole minutes".into());
        }
        if let Some(v) = &options.since {
            seconds(v)?;
        }
        let routing = Routing::new(snapshot, cli.target.as_deref(), cfg.target)?;
        Ok(Self {
            source,
            routing,
            options,
            window,
        })
    }
}
