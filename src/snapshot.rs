//! Each successful reload owns a new set of derived indexes and cached checks.
#[cfg(not(target_arch = "wasm32"))]
use crate::{
    cli::Options,
    config::{self, application, files, settings},
    diagnostics::Log,
    generators,
    parser::Document,
    revision::{Signature, confine},
};
use crate::{
    config::{plan::Plan, tracker},
    diagnostics::Issue,
    model::{Event, array},
    search::{self, TrigramIndex},
    validation::{Validator, overlap::OverlapIndex},
};
use std::{collections::HashMap, path::PathBuf, sync::OnceLock};
#[cfg(not(target_arch = "wasm32"))]
use std::{path::Path, sync::Arc};

pub struct Snapshot {
    pub plan: Plan,
    pub fail_on: Vec<String>,
    pub generation: u64,
    pub revision: String,
    pub tracker: tracker::Resolution,
    pub problems: Vec<Issue>,
    pub warnings: Vec<Issue>,
    inspection: bool,
    keys: HashMap<String, usize>,
    aliases: HashMap<String, Option<usize>>,
    search: OnceLock<TrigramIndex>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) type_index: OnceLock<crate::type_info::Index>,
    validation: OnceLock<(Vec<Issue>, Vec<String>)>,
    overlap: OnceLock<OverlapIndex>,
}
impl Snapshot {
    #[cfg(not(target_arch = "wasm32"))]
    fn new(
        mut plan: Plan,
        fail_on: Vec<String>,
        generation: u64,
        inspection: bool,
    ) -> Result<Self, String> {
        if inspection {
            confine(&plan)?;
        }
        plan.load(quiet())?;
        let mut snapshot = Self::from_loaded(plan, fail_on, generation, inspection);
        let (problems, warnings) = if inspection {
            let mut validator = Validator::new(&snapshot.plan, &[], false);
            validator.overlap = settings::Severity::Off;
            validator.all().into_iter().partition(Issue::is_error)
        } else {
            (
                generators::load_errors(&snapshot.plan, &snapshot.tracker),
                Vec::new(),
            )
        };
        snapshot.problems = problems;
        snapshot.warnings = warnings;
        Ok(snapshot)
    }

    /// The caller loads and verifies the plan. Both targets build identical indexes here.
    pub(crate) fn from_loaded(
        mut plan: Plan,
        fail_on: Vec<String>,
        generation: u64,
        inspection: bool,
    ) -> Self {
        plan.events
            .sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
        let mut keys = HashMap::new();
        let mut aliases = HashMap::new();
        if plan.profile() == crate::Spec::December {
            plan.types.templates = crate::validation::structured::Templates::from_plan(&plan);
        }
        for (i, e) in plan.events.iter().enumerate() {
            if e.raw()["key"].is_string() {
                keys.entry(e.key.clone()).or_insert(i);
            }
            for a in array(&e.raw()["aliases"]) {
                if let Some(key) = a["key"].as_str() {
                    aliases
                        .entry(key.to_owned())
                        .and_modify(|owner| {
                            if *owner != Some(i) {
                                *owner = None;
                            }
                        })
                        .or_insert(Some(i));
                }
            }
        }
        let tracker = tracker::resolve(
            &plan.settings["tracker"],
            &plan.config,
            &plan.tracker_origin,
        );
        Self {
            plan,
            fail_on,
            generation,
            revision: String::new(),
            tracker,
            problems: Vec::new(),
            warnings: Vec::new(),
            inspection,
            keys,
            aliases,
            search: OnceLock::new(),
            validation: OnceLock::new(),
            overlap: OnceLock::new(),
            #[cfg(not(target_arch = "wasm32"))]
            type_index: OnceLock::new(),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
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
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn ambiguous_alias(&self, key: &str) -> bool {
        !self.keys.contains_key(key) && self.aliases.get(key) == Some(&None)
    }
    pub fn find(&self, key: &str) -> Option<(&Event, bool)> {
        if let Some(&i) = self.keys.get(key) {
            return Some((&self.plan.events[i], false));
        }
        self.aliases
            .get(key)
            .copied()
            .flatten()
            .map(|i| (&self.plan.events[i], true))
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
    fn checked(&self) -> &(Vec<Issue>, Vec<String>) {
        self.validation.get_or_init(|| {
            let validator = Validator::new(&self.plan, &self.fail_on, false);
            (validator.all(), validator.checks.skipped_ids())
        })
    }
    pub fn validation(&self) -> &[Issue] {
        &self.checked().0
    }
    pub fn skipped_checks(&self) -> &[String] {
        &self.checked().1
    }
    pub fn overlap(&self) -> &OverlapIndex {
        let p = &self.plan;
        self.overlap.get_or_init(|| {
            if self.inspection {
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

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn quiet() -> Log {
    Log::new("fatal", false).expect("known level")
}
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
pub struct Store {
    inspection: bool,
    root: PathBuf,
    explicit: Option<PathBuf>,
    fail_on: Vec<String>,
    snapshot: Option<(Signature, Arc<Snapshot>)>,
    generation: u64,
}
#[cfg(not(target_arch = "wasm32"))]
impl Store {
    pub fn new(options: &Options) -> Self {
        Self {
            root: files::absolute(&options.root),
            explicit: options.cli_config.as_deref().map(files::absolute),
            fail_on: options.fail_on.clone(),
            inspection: false,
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
            inspection: true,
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
        Signature::capture(plan, &self.root, self.explicit.as_deref(), !self.inspection)
    }
    fn load_plan(&self) -> Result<Plan, String> {
        Plan::from_project(application::project_using(
            &self.root,
            self.explicit.as_deref(),
            None,
            quiet(),
            load,
            true,
        )?)
    }
    pub(crate) fn install(&mut self, plan: Plan) -> Result<(), String> {
        let before = self.signature(&plan)?;
        // Read the headers too inside the checked interval. They determine
        // which plan, directories and bindings the captured bytes describe.
        let plan = if self.inspection {
            plan
        } else {
            self.load_plan()?
        };
        let mut snap = Snapshot::new(
            plan,
            self.fail_on.clone(),
            self.generation + 1,
            self.inspection,
        )?;
        // A partial registry would make valid references disappear from
        // discovery and let consumers inspect an unrelated effective shape.
        if snap.plan.profile() == crate::Spec::December
            && snap.plan.dict_errors.iter().any(Issue::is_error)
        {
            return Err(crate::diagnostics::format::errors(
                &snap
                    .plan
                    .dict_errors
                    .iter()
                    .filter(|i| i.is_error())
                    .collect::<Vec<_>>(),
            ));
        }
        let signature = self.signature(&snap.plan)?;
        if before != signature {
            return Err("Plan changed while reading. Retry the request.".into());
        }
        snap.revision = signature.revision.clone();
        self.generation = snap.generation;
        self.snapshot = Some((signature, Arc::new(snap)));
        Ok(())
    }
    fn reload(&mut self) -> Result<(), String> {
        self.install(self.load_plan()?)
    }
    pub fn current(&mut self) -> Result<&Snapshot, String> {
        let reload = match &self.snapshot {
            Some((prior, snapshot)) => self.signature(&snapshot.plan).as_ref() != Ok(prior),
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
