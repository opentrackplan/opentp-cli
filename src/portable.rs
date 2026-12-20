//! Internal, versioned input for a portable reference. Built from a reviewed
//! local plan, never from a browser upload or from the public export formats.
use crate::{
    SEPTEMBER_VERSION, SPEC_VERSION, VERSION,
    config::plan::Plan,
    matching,
    model::{Dictionaries, Event, text},
    parser::Document,
    resolver, search,
    snapshot::Snapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

pub const MAX_PLAN: usize = 4 * 1024 * 1024;
pub const MAX_HIT: usize = 64 * 1024;
pub const MAX_QUERY: usize = 1024;
pub const MAX_REPLY: usize = 512 * 1024;
const FORMAT: u32 = 2;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    format: u32,
    cli: String,
    opentp: String,
    spec: Value,
    bindings: Value,
    // Keep source diagnostics exact without shipping host filenames.
    root_yml: bool,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    short_types: std::collections::BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Dictionaries::is_empty")]
    dictionaries: Dictionaries,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    types: std::collections::BTreeMap<String, Value>,
    events: Vec<Definition>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    path: String,
    taxonomy: Value,
    event: Value,
}

/// Only the matcher, resolver and search inputs cross this boundary. In
/// particular do not serialize Settings, paths on disk or remote bindings.
#[cfg(not(target_arch = "wasm32"))]
pub fn project(root: &Path) -> Result<Vec<u8>, String> {
    use crate::{cli::Options, config, snapshot::quiet};
    if config::find(root).is_none() {
        return Err("Expected a local plan directory".into());
    }
    let snapshot = Snapshot::inspect(
        &Options {
            root: root.to_owned(),
            ..Options::default()
        },
        quiet(),
    )?;
    let plan = snapshot.plan;
    if plan.pinned.is_some() || !plan.unmatched_event_paths.is_empty() {
        return Err("Only complete local plans can be projected".into());
    }
    let bindings = &plan.settings["checks"]["bindings"];
    if crate::model::entries(bindings).any(|(_, v)| v.get("webhook").is_some()) {
        return Err("External bindings cannot be packaged".into());
    }
    let input = Input {
        format: FORMAT,
        cli: VERSION.into(),
        opentp: plan.profile().version().into(),
        spec: plan.source_config()["spec"].clone(),
        bindings: bindings.clone(),
        root_yml: plan.root_yml,
        short_types: plan
            .view()
            .types()
            .filter(|(_, d)| d.file.ends_with(".yml"))
            .map(|(id, _)| id.to_owned())
            .collect(),
        dictionaries: if plan.profile() == crate::Spec::December {
            Default::default()
        } else {
            plan.dicts
        },
        types: plan
            .types
            .declarations
            .into_iter()
            .map(|(name, d)| (name, d.source))
            .collect(),
        events: plan
            .events
            .into_iter()
            .map(|mut e| Definition {
                event: e.doc["event"].take(),
                path: e.path,
                taxonomy: e.taxonomy,
            })
            .collect(),
    };
    let bytes = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_PLAN {
        return Err("Reference data exceeds 4 MiB".into());
    }
    Ok(bytes)
}

pub struct Engine {
    snapshot: Snapshot,
}

impl Engine {
    pub fn load(bytes: &[u8]) -> Result<Self, &'static str> {
        const INVALID: &str = "Invalid reference data";
        if bytes.is_empty() || bytes.len() > MAX_PLAN {
            return Err(INVALID);
        }
        let input: Input = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        if input.format != FORMAT
            || input.cli != VERSION
            || !matches!(
                input.opentp.as_str(),
                SEPTEMBER_VERSION | crate::NOVEMBER_VERSION | SPEC_VERSION
            )
        {
            return Err("Reference version mismatch");
        }
        // Only a bounded, previously validated projection can be loaded. Never open
        // filenames from the input. Preserve typed taxonomy and declaration order.
        let targets = input.spec["events"]["payload"]["targets"]["all"]
            .as_array()
            .ok_or(INVALID)?;
        let mut ids = std::collections::HashSet::new();
        if targets.is_empty()
            || targets
                .iter()
                .any(|id| text(id).is_empty() || !ids.insert(text(id)))
            || !(input.bindings.is_null() || input.bindings.is_object())
            || crate::model::entries(&input.bindings).any(|(_, v)| v.get("webhook").is_some())
        {
            return Err(INVALID);
        }
        let config = json!({"opentp":input.opentp,"spec":input.spec,"info":{"title":"Reference","version":"1"}});
        let mut plan = Plan::from_documents(
            Path::new(""),
            Document {
                value: config,
                merges: vec![],
                root: None,
            },
            json!({"checks":{"bindings":input.bindings}}),
            None,
            None,
        );
        plan.root_yml = input.root_yml;
        if input
            .short_types
            .iter()
            .any(|name| !input.types.contains_key(name))
        {
            return Err(INVALID);
        }
        let safe = |path: &Path| {
            path.components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        };
        let types_dir = plan.types_dir();
        let events_dir = plan.events_dir();
        if !safe(&types_dir) || !safe(&events_dir) {
            return Err(INVALID);
        }
        if input.opentp == SPEC_VERSION {
            if !input.dictionaries.is_empty() {
                return Err(INVALID);
            }
            plan.install_types(
                input
                    .types
                    .into_iter()
                    .map(|(id, v)| {
                        let ext = if input.short_types.contains(&id) {
                            "yml"
                        } else {
                            "yaml"
                        };
                        let name =
                            crate::config::files::slash(&types_dir.join(format!("{id}.{ext}")));
                        (id, (name, v))
                    })
                    .collect(),
            );
            if !plan.dict_errors.is_empty() || !plan.walk.issues.is_empty() {
                return Err(INVALID);
            }
        } else {
            if !input.types.is_empty() {
                return Err(INVALID);
            }
            plan.dicts = input.dictionaries;
        }
        plan.bases = resolver::bases(&plan.config, &plan.dicts);
        let mut seen = std::collections::HashSet::new();
        let mut paths = std::collections::HashSet::new();
        for row in input.events {
            let key = text(&row.event["key"]);
            if key.is_empty()
                || !seen.insert(key.to_owned())
                || !row.taxonomy.is_object()
                || !row.event["payload"].is_object()
                || row.path.is_empty()
                || row.path.contains(['\0', '\\'])
                || !paths.insert(row.path.clone())
                || row.path.split('/').any(|s| matches!(s, ".." | "." | ""))
            {
                return Err(INVALID);
            }
            let resolved = std::sync::OnceLock::new();
            if input.opentp == SPEC_VERSION {
                let mut issues = vec![];
                let payload =
                    plan.types
                        .prepare_payload(&row.event["payload"], &plan.dicts, &mut issues);
                if !issues.is_empty() {
                    return Err(INVALID);
                }
                resolved.get_or_init(|| resolver::resolve(&payload, &plan.config, &plan.dicts));
            }
            plan.events.push(Event {
                key: key.into(),
                file: events_dir.join(&row.path),
                path: row.path,
                doc: json!({"event":row.event,"opentp":input.opentp}),
                taxonomy: row.taxonomy,
                expected: None,
                key_error: None,
                walk: Default::default(),
                structure: vec![],
                resolved,
            });
        }
        Ok(Self {
            snapshot: Snapshot::from_loaded(plan, vec![], 1, true),
        })
    }

    pub fn targets(&self) -> Vec<&str> {
        self.snapshot
            .plan
            .bases
            .keys()
            .map(String::as_str)
            .collect()
    }
    pub fn search(&self, input: &[u8]) -> Result<Value, &'static str> {
        let q = std::str::from_utf8(input).map_err(|_| "Invalid search query")?;
        if q.len() > MAX_QUERY || q.trim().is_empty() {
            return Err("Invalid search query");
        }
        Ok(search::reference(&self.snapshot, q))
    }
    pub fn evaluate(&self, target: &str, current: bool, input: &[u8]) -> Result<Value, String> {
        self.snapshot.check_target(target)?;
        if input.len() > MAX_HIT {
            return Err("Reference hit exceeds 64 KiB".into());
        }
        let hit = matching::input::parse(input)?;
        Ok(json!(matching::evaluate(
            &self.snapshot,
            target,
            &hit,
            current,
            None
        )))
    }
}

#[cfg(target_arch = "wasm32")]
mod bridge;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn both_local_profiles_have_an_offline_round_trip() {
        for (root, version) in [
            ("tests/data/tracker", SEPTEMBER_VERSION),
            ("tests/data/silver/plan", crate::NOVEMBER_VERSION),
        ] {
            let bytes = project(Path::new(root)).unwrap();
            assert_eq!(bytes, project(Path::new(root)).unwrap());
            let raw: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(raw["opentp"], version);
            assert!(raw.get("tracker").is_none());
            assert!(raw.get("settings").is_none());
            assert!(!String::from_utf8_lossy(&bytes).contains(env!("CARGO_MANIFEST_DIR")));
            let engine = Engine::load(&bytes).unwrap();
            assert!(
                engine.search(b"login").unwrap()["keys"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("auth::login"))
            );
            let report = engine
                .evaluate(
                    "web",
                    false,
                    br#"{"event_name":"login","method":"email","session_id":"x","user_id":"a"}"#,
                )
                .unwrap();
            assert!(
                report["matches"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m["key"] == "auth::login")
            );
            assert!(engine.evaluate("unknown", false, b"{}").is_err());
            assert!(engine.evaluate("web", true, &[0xff]).is_err());
            assert!(engine.evaluate("web", true, &[b' '; MAX_HIT + 1]).is_err());
            assert!(engine.search(&[b'x'; MAX_QUERY + 1]).is_err());
        }
        assert!(project(Path::new("tests/data/application")).is_err());
    }

    #[test]
    fn december_portable_validation_matches_native() {
        for name in ["orchard", "labels"] {
            let base = Path::new("tests/data/december");
            let path = base.join(name);
            let input = project(&path).unwrap();
            let raw: Value = serde_json::from_slice(&input).unwrap();
            assert!(raw["types"].is_object() && raw.get("dictionaries").is_none());
            let engine = Engine::load(&input).unwrap();
            let snap = Snapshot::inspect(
                &crate::cli::Options {
                    root: path,
                    ..Default::default()
                },
                crate::snapshot::quiet(),
            )
            .unwrap();
            let hits: Value =
                serde_json::from_slice(&std::fs::read(base.join(format!("{name}.json"))).unwrap())
                    .unwrap();
            for hit in crate::model::array(&hits) {
                let want = matching::evaluate(&snap, "web", &hit["input"], false, None);
                let actual = engine
                    .evaluate("web", false, &serde_json::to_vec(&hit["input"]).unwrap())
                    .unwrap();
                assert_eq!(json!(want), actual, "{}", hit["id"]);
                assert_eq!(actual["outcome"], hit["outcome"]);
            }
        }
    }

    #[test]
    fn invalid_projection_cannot_initialize_an_engine() {
        let bytes = project(Path::new("tests/data/silver/plan")).unwrap();
        let data: Value = serde_json::from_slice(&bytes).unwrap();
        let reject = |v: &Value| assert!(Engine::load(&serde_json::to_vec(v).unwrap()).is_err());
        for (name, value) in [
            ("format", json!(0)),
            ("opentp", json!("2026-01")),
            ("cli", json!("old")),
            (
                "bindings",
                json!({"demo":{"webhook":{"url":"https://example.invalid"}}}),
            ),
            ("features", json!({})),
            ("dictionaries", json!([])),
            ("events", json!([data["events"][0], data["events"][0]])),
        ] {
            let mut v = data.clone();
            v[name] = value;
            reject(&v);
        }
        for targets in [json!([]), json!([""]), json!(["web", "web"]), json!([null])] {
            let mut v = data.clone();
            v["spec"]["events"]["payload"]["targets"]["all"] = targets;
            reject(&v);
        }
        for path in ["..", "/outside", "../outside", "a//b", "a\\b", "a\0b"] {
            let mut v = data.clone();
            v["events"][0]["path"] = json!(path);
            reject(&v);
        }
        let mut v = data;
        v["events"][0]["event"]["payload"] = Value::Null;
        reject(&v);
        assert!(Engine::load(&vec![0; MAX_PLAN + 1]).is_err());
    }
}
