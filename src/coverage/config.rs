use crate::{
    cli::{CoverageOptions, Options},
    snapshot::Snapshot,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::IsTerminal,
    path::PathBuf,
};

pub const MAX_COUNT: u64 = 9_007_199_254_740_991;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    target: Option<Mapping>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    field: String,
    map: BTreeMap<String, String>,
}

#[derive(Clone)]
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

pub fn window_seconds(value: &str) -> Result<i64, String> {
    let err = "--window must span 1 to 60 whole minutes, for example 15m";
    let n = value.strip_suffix(['s', 'm', 'h']).ok_or(err)?;
    if !n.bytes().all(|c| c.is_ascii_digit()) {
        return Err(err.into());
    }
    let factor = if value.ends_with('m') {
        60
    } else if value.ends_with('h') {
        3600
    } else {
        1
    };
    n.parse::<i64>()
        .ok()
        .and_then(|n| n.checked_mul(factor))
        .filter(|n| (60..=3600).contains(n) && n % 60 == 0)
        .ok_or_else(|| err.into())
}

pub struct Request {
    pub file: PathBuf,
    pub routing: Routing,
    pub options: CoverageOptions,
    pub workers: usize,
}
impl Request {
    pub fn new(snapshot: &Snapshot, cli: &Options) -> Result<Self, String> {
        let cfg: Settings = snapshot
            .plan
            .settings
            .get("coverage")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|_| "Invalid coverage settings")?
            .unwrap_or_default();
        let options = cli.coverage.clone();
        let file = match &options.input {
            Some(path) => path.clone(),
            None if std::io::stdin().is_terminal() => {
                return Err(
                    "Supply a JSONL file or pipe processed hits to 'opentp coverage -'".into(),
                );
            }
            None => PathBuf::from("-"),
        };
        let routing = Routing::new(snapshot, cli.target.as_deref(), cfg.target)?;
        let workers = options.workers.unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(4)
        });
        Ok(Self {
            file,
            routing,
            options,
            workers,
        })
    }
}
