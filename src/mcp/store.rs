//! Settings for the server and plugin registrations are fixed at startup.
//! Each successful reload owns a new set of derived indexes and cached checks.
use super::Groups;
use crate::{
    checks::plugins::Plugins,
    cli::Options,
    config::{self, TOOL_FILES, application, files, plan::Plan, settings, tracker},
    diagnostics::{Issue, Log},
    generators,
    model::{Event, array},
    parser::Document,
    search::{self, TrigramIndex},
    validation::{Validator, overlap::OverlapIndex},
};
use serde_json::Value;
use std::{
    cell::OnceCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub struct Snapshot {
    pub plan: Plan,
    pub fail_on: Vec<String>,
    pub generation: u64,
    pub tracker: tracker::Resolution,
    pub problems: Vec<Issue>,
    keys: HashMap<String, usize>,
    aliases: HashMap<String, usize>,
    search: OnceCell<TrigramIndex>,
    validation: OnceCell<Vec<Issue>>,
    overlap: OnceCell<OverlapIndex>,
}
impl Snapshot {
    fn new(mut plan: Plan, fail_on: Vec<String>, generation: u64) -> Result<Self, String> {
        plan.load(quiet())?;
        plan.events
            .sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
        let mut keys = HashMap::new();
        let mut aliases = HashMap::new();
        for (i, e) in plan.events.iter().enumerate() {
            if e.raw()["key"].is_string() {
                keys.entry(e.key.clone()).or_insert(i);
            }
            for a in array(&e.raw()["aliases"]) {
                if let Some(key) = a["key"].as_str() {
                    aliases.entry(key.to_owned()).or_insert(i);
                }
            }
        }
        let tracker = tracker::resolve(
            &plan.settings["tracker"],
            &plan.config,
            &plan.tracker_origin,
        );
        let problems = generators::load_errors(&plan, &tracker);
        Ok(Self {
            plan,
            fail_on,
            generation,
            tracker,
            problems,
            keys,
            aliases,
            search: OnceCell::new(),
            validation: OnceCell::new(),
            overlap: OnceCell::new(),
        })
    }
    pub fn find(&self, key: &str) -> Option<(&Event, bool)> {
        if let Some(&i) = self.keys.get(key) {
            return Some((&self.plan.events[i], false));
        }
        self.aliases.get(key).map(|&i| (&self.plan.events[i], true))
    }
    pub fn by_key(&self, key: &str) -> Option<&Event> {
        self.keys.get(key).map(|&i| &self.plan.events[i])
    }
    pub fn search(&self) -> &TrigramIndex {
        self.search.get_or_init(|| {
            TrigramIndex::new(
                self.plan
                    .events
                    .iter()
                    .map(|e| search::document(&e.key, &e.taxonomy, e.payload())),
            )
        })
    }
    pub fn validation(&self) -> &[Issue] {
        self.validation
            .get_or_init(|| Validator::new(&self.plan, &self.fail_on, true).all())
    }
    pub fn overlap(&self) -> &OverlapIndex {
        let p = &self.plan;
        self.overlap
            .get_or_init(|| OverlapIndex::new(&p.events, &p.config, &p.bases, &p.dicts))
    }
    pub fn dicts_dir(&self) -> Option<PathBuf> {
        self.plan.spec()["paths"]["dictionaries"]["root"]
            .as_str()
            .map(|d| files::join(&self.plan.root, d))
    }
}

fn quiet() -> Log {
    Log::new("fatal", false).expect("known level")
}
fn load(root: &Path, pinned: Option<&str>, log: Log) -> Result<Document, String> {
    let file =
        config::find(root).ok_or_else(|| format!("opentp.yaml not found in {}", root.display()))?;
    config::load(root, pinned, log).map_err(|msg| {
        let reason = msg
            .strip_suffix(&format!(" file={}", files::quoted(&file)))
            .unwrap_or(&msg);
        format!(
            "{} cannot be loaded: {reason}",
            file.file_name().unwrap_or_default().to_string_lossy()
        )
    })
}
fn initial(root: &Path, pinned: Option<&str>, log: Log) -> Result<Document, String> {
    // A missing plan is a startup error. An existing, broken plan must be
    // repairable without restarting the server. Still validate tool settings.
    if config::find(root).is_none() {
        return config::load(root, pinned, log);
    }
    Ok(load(root, pinned, quiet()).unwrap_or(Document {
        value: Value::Null,
        merges: vec![],
        root: None,
    }))
}

type Signature = HashMap<PathBuf, Option<(SystemTime, u64)>>;
fn stat(s: &mut Signature, file: PathBuf) {
    let info = fs::metadata(&file)
        .ok()
        .and_then(|m| Some((m.modified().ok()?, m.len())));
    s.insert(file, info);
}
fn tree(s: &mut Signature, dir: PathBuf) -> Result<(), String> {
    // A missing root and an empty directory both have no files. The loader
    // reports them differently, so creating or removing the root matters.
    stat(s, dir.clone());
    let mut pending = vec![dir];
    while let Some(p) = pending.pop() {
        let reader = match fs::read_dir(&p) {
            Ok(reader) => reader,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Cannot read {}: {e}", p.display())),
        };
        for entry in reader {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                pending.push(entry.path())
            } else {
                stat(s, entry.path())
            }
        }
    }
    Ok(())
}
pub struct Store {
    root: PathBuf,
    explicit: Option<PathBuf>,
    plugins: Plugins,
    fail_on: Vec<String>,
    snapshot: Option<(Signature, Snapshot)>,
    generation: u64,
}
impl Store {
    pub fn new(options: &Options, plugins: Plugins) -> Self {
        Self {
            root: files::absolute(&options.root),
            explicit: options.cli_config.as_deref().map(files::absolute),
            plugins,
            fail_on: options.fail_on.clone(),
            snapshot: None,
            generation: 0,
        }
    }
    pub fn start(options: &Options, log: Log) -> Result<(Self, Groups), String> {
        let root = files::absolute(&options.root);
        let project =
            application::project_using(&root, options.cli_config.as_deref(), None, log, initial)?;
        let cfg = &project.settings;
        let groups = Groups::new(settings::groups(&cfg.value));
        let plugins = Plugins::from_options(options, &cfg.value, &cfg.dir, log)?;
        let mut store = Self::new(options, plugins);
        if project.doc.value.is_object() {
            let plan = Plan::from_project(project, store.plugins.clone(), false)?;
            if let Err(e) = store.install(plan) {
                log.warn(format!(
                    "The plan cannot be loaded; every tool reports it until it is fixed: {e}"
                ));
            }
        }
        if let Some((_, snap)) = &store.snapshot {
            log.debug(format!("Plan loaded events={}", snap.plan.events.len()));
        } else if let Err(e) = store.current() {
            log.warn(format!(
                "The plan cannot be loaded; every tool reports it until it is fixed: {e}"
            ))
        }
        Ok((store, groups))
    }
    fn signature(&self, snap: &Snapshot) -> Result<Signature, String> {
        let mut state = Signature::new();
        for name in &TOOL_FILES[..2] {
            stat(&mut state, self.root.join(name))
        }
        if let Some(p) = &self.explicit {
            stat(&mut state, p.clone())
        } else {
            for name in &TOOL_FILES[2..] {
                stat(&mut state, self.root.join(name))
            }
        }
        if snap.plan.root != self.root {
            for name in TOOL_FILES {
                stat(&mut state, snap.plan.root.join(name))
            }
        }
        tree(&mut state, snap.plan.events_dir())?;
        if let Some(dicts) = snap.dicts_dir() {
            tree(&mut state, dicts)?
        }
        Ok(state)
    }
    fn install(&mut self, plan: Plan) -> Result<(), String> {
        let snap = Snapshot::new(plan, self.fail_on.clone(), self.generation + 1)?;
        let signature = self.signature(&snap)?;
        self.generation = snap.generation;
        self.snapshot = Some((signature, snap));
        Ok(())
    }
    fn reload(&mut self) -> Result<(), String> {
        let project =
            application::project_using(&self.root, self.explicit.as_deref(), None, quiet(), load)?;
        let plan = Plan::from_project(project, self.plugins.clone(), false)?;
        self.install(plan)
    }
    pub fn current(&mut self) -> Result<&Snapshot, String> {
        let reload = match &self.snapshot {
            Some((prior, snapshot)) => self.signature(snapshot)? != *prior,
            None => true,
        };
        if reload {
            // Never serve stale valid data after a failed reload.
            self.snapshot = None;
            self.reload().map_err(|msg| msg.replace("\n✗ ", "\n"))?;
        }
        Ok(&self.snapshot.as_ref().expect("installed snapshot").1)
    }
}
