//! Each successful reload owns a new set of derived indexes and cached checks.
use crate::{
    cli::Options,
    config::{self, TOOL_FILES, application, files, plan::Plan, settings, tracker},
    diagnostics::{Issue, Log},
    generators,
    model::{Event, array},
    parser::Document,
    search::{self, TrigramIndex},
    validation::{Validator, overlap::OverlapIndex},
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::SystemTime,
};

pub struct Snapshot {
    pub plan: Plan,
    pub fail_on: Vec<String>,
    pub generation: u64,
    pub tracker: tracker::Resolution,
    pub problems: Vec<Issue>,
    pub warnings: Vec<Issue>,
    offline: bool,
    keys: HashMap<String, usize>,
    aliases: HashMap<String, usize>,
    search: OnceLock<TrigramIndex>,
    validation: OnceLock<Vec<Issue>>,
    overlap: OnceLock<OverlapIndex>,
}
impl Snapshot {
    fn new(
        mut plan: Plan,
        fail_on: Vec<String>,
        generation: u64,
        offline: bool,
    ) -> Result<Self, String> {
        if offline {
            confine(&plan)?;
        }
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
        let (problems, warnings) = if offline {
            let mut validator = Validator::new(&plan, &[], false);
            validator.overlap = settings::Severity::Off;
            validator.all().into_iter().partition(Issue::is_error)
        } else {
            (generators::load_errors(&plan, &tracker), Vec::new())
        };
        Ok(Self {
            plan,
            fail_on,
            generation,
            tracker,
            problems,
            warnings,
            offline,
            keys,
            aliases,
            search: OnceLock::new(),
            validation: OnceLock::new(),
            overlap: OnceLock::new(),
        })
    }
    pub fn inspect(options: &Options, log: Log) -> Result<Self, String> {
        let root = files::absolute(&options.root);
        if options.command == crate::cli::Command::Diff && config::find(&root).is_none() {
            return Err("diff needs a plan directory containing opentp.yaml".into());
        }
        let project = application::project_using(
            &root,
            options.cli_config.as_deref(),
            None,
            log,
            load,
            true,
        )?;
        let snap = Self::new(Plan::from_project(project)?, vec![], 1, true)?;
        snap.ensure_valid()?;
        for issue in &snap.warnings {
            log.warn(format!("{} {} {}", issue.event, issue.path, issue.message));
        }
        Ok(snap)
    }
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.problems.is_empty() {
            return Ok(());
        }
        Err(crate::diagnostics::format::errors(
            &self.problems.iter().collect::<Vec<_>>(),
        ))
    }
    pub fn canonical(&self, key: &str) -> Result<&str, String> {
        if let Some(e) = self.by_key(key) {
            return Ok(&e.key);
        }
        let mut owners = self
            .plan
            .events
            .iter()
            .filter(|e| array(&e.raw()["aliases"]).iter().any(|a| a["key"] == key));
        let one = owners
            .next()
            .ok_or_else(|| format!("Unknown event key or alias '{key}'"))?;
        if let Some(other) = owners.next() {
            return Err(format!(
                "Ambiguous alias '{key}' in {} and {}",
                one.path, other.path
            ));
        }
        Ok(&one.key)
    }
    pub fn check_target(&self, target: &str) -> Result<(), String> {
        if !self.plan.bases.contains_key(target) {
            return Err(format!("Unknown target '{target}'"));
        }
        Ok(())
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
                    .map(|e| search::plan_document(&self.plan, e)),
            )
        })
    }
    pub fn ranked(&self, query: &str, limit: usize) -> Vec<(&Event, f64, bool)> {
        let hits = self.search().search(query, limit);
        let exact = self.find(query.trim()).map(|(event, _)| event);
        let first = exact.map(|event| (event, hits.first().map_or(0., |h| h.score), true));
        let rest = hits.iter().filter_map(|hit| {
            let e = &self.plan.events[hit.index];
            (!exact.is_some_and(|other| std::ptr::eq(other, e))).then_some((e, hit.score, false))
        });
        first.into_iter().chain(rest).take(limit).collect()
    }
    pub fn validation(&self) -> &[Issue] {
        self.validation
            .get_or_init(|| Validator::new(&self.plan, &self.fail_on, !self.offline).all())
    }
    pub fn overlap(&self) -> &OverlapIndex {
        let p = &self.plan;
        self.overlap.get_or_init(|| {
            if self.offline {
                OverlapIndex::inspect(p)
            } else {
                OverlapIndex::new(&p.events, &p.config, &p.bases, &p.dicts)
            }
        })
    }
    pub fn dicts_dir(&self) -> Option<PathBuf> {
        self.plan.dictionaries_dir()
    }
}

pub(crate) fn quiet() -> Log {
    Log::new("fatal", false).expect("known level")
}
pub(crate) fn load(root: &Path, pinned: Option<&str>, log: Log) -> Result<Document, String> {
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
    offline: bool,
    root: PathBuf,
    explicit: Option<PathBuf>,
    fail_on: Vec<String>,
    snapshot: Option<(Signature, Arc<Snapshot>)>,
    generation: u64,
}
impl Store {
    pub fn new(options: &Options) -> Self {
        Self {
            root: files::absolute(&options.root),
            explicit: options.cli_config.as_deref().map(files::absolute),
            fail_on: options.fail_on.clone(),
            offline: false,
            snapshot: None,
            generation: 0,
        }
    }
    pub fn offline(options: &Options) -> Self {
        let generation = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        Self {
            offline: true,
            generation,
            ..Self::new(options)
        }
    }
    pub(crate) fn installed(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref().map(|(_, snap)| snap.as_ref())
    }
    pub(crate) fn pinned(&self) -> Option<Arc<Snapshot>> {
        self.snapshot.as_ref().map(|(_, snap)| snap.clone())
    }
    fn signature(&self, plan: &Plan) -> Result<Signature, String> {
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
        if plan.root != self.root {
            for name in TOOL_FILES {
                stat(&mut state, plan.root.join(name))
            }
        }
        // The offline pin check also depends on the detached checkout.
        // Losing it must invalidate the view even when no YAML has changed.
        if self.offline
            && plan
                .pinned
                .as_deref()
                .is_some_and(|s| s.starts_with("git+"))
        {
            stat(&mut state, plan.root.join(".git/HEAD"));
            stat(&mut state, plan.root.join(".git/objects"));
        }
        tree(&mut state, plan.events_dir())?;
        if let Some(dicts) = plan.dictionaries_dir() {
            tree(&mut state, dicts)?
        }
        Ok(state)
    }
    pub(crate) fn install(&mut self, plan: Plan) -> Result<(), String> {
        let before = if self.offline {
            confine(&plan)?;
            Some(self.signature(&plan)?)
        } else {
            None
        };
        let snap = Snapshot::new(
            plan,
            self.fail_on.clone(),
            self.generation + 1,
            self.offline,
        )?;
        let signature = self.signature(&snap.plan)?;
        if before.is_some_and(|prior| prior != signature) {
            return Err("Plan changed while reading. Retry the request.".into());
        }
        self.generation = snap.generation;
        self.snapshot = Some((signature, Arc::new(snap)));
        Ok(())
    }
    fn reload(&mut self) -> Result<(), String> {
        let project = application::project_using(
            &self.root,
            self.explicit.as_deref(),
            None,
            quiet(),
            load,
            self.offline,
        )?;
        let plan = Plan::from_project(project)?;
        self.install(plan)
    }
    pub fn current(&mut self) -> Result<&Snapshot, String> {
        let reload = match &self.snapshot {
            Some((prior, snapshot)) => self.signature(&snapshot.plan)? != *prior,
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

/// A revision can choose event and dictionary roots. Validate both before
/// the loader opens any of their files, including on September plans.
fn confine(plan: &Plan) -> Result<(), String> {
    for dir in [Some(plan.events_dir()), plan.dictionaries_dir()]
        .into_iter()
        .flatten()
    {
        if !dir.starts_with(&plan.root)
            || dir
                .ancestors()
                .take_while(|p| *p != plan.root)
                .any(|p| p.is_symlink())
        {
            return Err(
                "Plan directories must stay inside the plan root without symbolic links".into(),
            );
        }
        let mut pending = vec![dir];
        while let Some(dir) = pending.pop() {
            if !dir.try_exists().map_err(|e| e.to_string())? {
                continue;
            }
            for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let kind = entry.file_type().map_err(|e| e.to_string())?;
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if !kind.is_file() {
                    return Err(format!(
                        "Unsafe link or special file in plan: {}",
                        entry.file_name().to_string_lossy()
                    ));
                }
            }
        }
    }
    Ok(())
}
