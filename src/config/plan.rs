use super::{files, read};
use crate::{
    checks::plugins::Plugins,
    diagnostics::{Issue, Log},
    model::{Dictionaries, Event, entries, suggestion, text},
    parser::Document,
    transforms::{
        keygen_problems,
        template::{self, Taxonomy},
    },
    validation::{
        document::Walk,
        schema::{self, File},
    },
};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) type Reader<'a> = dyn FnMut(&Path) -> Result<Document, String> + 'a;

pub struct Plan {
    pub root: PathBuf,
    pub config: Value,
    pub settings: Value,
    pub settings_path: Option<PathBuf>,
    pub pinned: Option<String>,
    pub tracker_origin: Value,
    pub plan_webhooks: Vec<String>,
    pub plan_plugins: Vec<String>,
    pub walk: Walk,
    pub dicts: Dictionaries,
    pub events: Vec<Event>,
    pub dict_errors: Vec<Issue>,
    pub event_errors: Vec<Issue>,
    pub keygen_errors: Vec<Issue>,
    pub plugins: Plugins,
    pub taxonomy: Taxonomy,
    pub bases: crate::resolver::Bases,
}
impl Plan {
    pub(crate) fn from_project(
        project: super::application::Project,
        plugins: Plugins,
        skip_checks: bool,
    ) -> Result<Self, String> {
        use crate::validation::Validator;
        let settings = project.settings;
        let mut plan = Plan::from_documents(
            &project.root,
            project.doc,
            settings.value,
            settings.path,
            project.pinned,
            plugins,
        );
        plan.plan_plugins = project.plan_plugins;
        plan.plan_webhooks = project.plan_webhooks;
        plan.tracker_origin = project.tracker_origin;
        {
            let problems = Validator::new(&plan, &[], false).checks.binding_problems(
                skip_checks || plan.plugins.skipped_checks || !plan.plan_plugins.is_empty(),
            );
            if !problems.is_empty() {
                return Err(problems
                    .into_iter()
                    .map(|p| format!("opentp.cli.yaml: {p}"))
                    .collect::<Vec<_>>()
                    .join("\n✗ "));
            }
        }
        Ok(plan)
    }
    pub fn from_documents(
        root: &Path,
        doc: Document,
        settings: Value,
        settings_path: Option<PathBuf>,
        pinned: Option<String>,
        plugins: Plugins,
    ) -> Self {
        let walk = Walk::new(&doc, false);
        let config = doc.value;
        let keygen = if pinned.is_some() {
            &Value::Null
        } else {
            &settings["keygen"]
        };
        let keygen_errors = keygen_problems(keygen, &config, &plugins);
        let taxonomy = Taxonomy::new(
            &config,
            if keygen_errors.is_empty() {
                keygen
            } else {
                &Value::Null
            },
        );
        Self {
            root: root.into(),
            config,
            settings,
            settings_path,
            pinned,
            tracker_origin: Value::Null,
            plan_webhooks: vec![],
            plan_plugins: vec![],
            walk,
            dicts: Dictionaries::new(),
            events: vec![],
            dict_errors: vec![],
            event_errors: vec![],
            keygen_errors,
            plugins,
            taxonomy,
            bases: Default::default(),
        }
    }
    pub fn spec(&self) -> &Value {
        &self.config["spec"]
    }
    pub fn defs(&self) -> &Value {
        &self.spec()["events"]["taxonomy"]
    }
    pub fn keygen(&self) -> &Value {
        if self.pinned.is_none() {
            &self.settings["keygen"]
        } else {
            &Value::Null
        }
    }
    pub fn events_root(&self) -> &str {
        text(&self.spec()["paths"]["events"]["root"]).trim_start_matches('/')
    }
    pub fn events_dir(&self) -> PathBuf {
        files::join(&self.root, self.events_root())
    }
    pub fn template(&self) -> &str {
        text(&self.spec()["paths"]["events"]["template"])
    }
    pub fn load(&mut self, log: Log) -> Result<(), String> {
        self.load_dictionaries(log, &mut read)?;
        self.load_events(log)
    }
    /// Migration verifies the proposed documents through the same loading path.
    pub(crate) fn load_with(&mut self, log: Log, read: &mut Reader) -> Result<(), String> {
        self.load_dictionaries(log, read)?;
        self.load_events_with(log, Some(read))
    }
    fn load_dictionaries(&mut self, log: Log, read: &mut Reader) -> Result<(), String> {
        if let Some(dir) = self.spec()["paths"]["dictionaries"]["root"].as_str() {
            let dir = files::join(&self.root, dir);
            log.debug(format!("Loading dictionaries path={}", files::quoted(&dir)));
            (self.dicts, self.dict_errors) =
                files::dictionaries_with(&dir, &self.root, self.pinned.is_some(), read)?;
            log.debug(format!(
                "Dictionaries loaded count={} issues={}",
                self.dicts.len(),
                self.dict_errors.len()
            ));
        }
        self.bases = crate::resolver::bases(&self.config, &self.dicts);
        Ok(())
    }
    pub fn load_events(&mut self, log: Log) -> Result<(), String> {
        self.load_events_with(log, None)
    }
    fn loader(&self) -> EventLoader<'_> {
        EventLoader {
            taxonomy: &self.taxonomy,
            defs: self.defs(),
            keygen: self.keygen(),
        }
    }
    fn load_events_with(&mut self, log: Log, overlay: Option<&mut Reader>) -> Result<(), String> {
        self.events.clear();
        self.event_errors.clear();
        if self.taxonomy.template.is_none() {
            return Ok(());
        }
        let dir = self.events_dir();
        log.debug(format!(
            "Loading events path={} template={}",
            files::quoted(&dir),
            self.spec()["paths"]["events"]["template"]
        ));
        if !dir.exists() {
            self.event_errors.push(
                Issue::new(
                    "spec.paths.events.root",
                    format!("Events directory not found: {}", dir.display()),
                )
                .at("opentp.yaml"),
            );
            return Ok(());
        }
        let paths = files::scan(&dir, &self.root)?;
        let loader = self.loader();
        let batch = match overlay {
            Some(reader) => loader.batch(&paths, reader, &self.plugins),
            None if paths.len() < 128 || !self.plugins.names("factory").is_empty() => {
                loader.batch(&paths, &mut read, &self.plugins)
            }
            None => loader.parallel(&paths, &self.config, &self.dicts),
        };
        (self.events, self.event_errors) = batch;
        log.debug(format!(
            "Events loaded count={} issues={}",
            self.events.len(),
            self.event_errors.len()
        ));
        Ok(())
    }
    pub fn event(
        &self,
        rel: &str,
        file: &Path,
        doc: Document,
        vars: &Value,
    ) -> Result<Event, Issue> {
        self.loader().event(rel, file, doc, vars, &self.plugins)
    }
}

type Batch = (Vec<Event>, Vec<Issue>);
struct EventLoader<'a> {
    taxonomy: &'a Taxonomy,
    defs: &'a Value,
    keygen: &'a Value,
}

impl EventLoader<'_> {
    /// Only independent file reads, parsing and structural checks run on workers.
    /// Keygen plugins and migration overlays use the sequential path. Joining
    /// adjacent slices in input order preserves duplicate-key and error order.
    fn parallel(&self, paths: &[(String, PathBuf)], config: &Value, dicts: &Dictionaries) -> Batch {
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8);
        let chunk = paths.len().div_ceil(workers).max(64);
        let read_batch = |files: &[(String, PathBuf)]| {
            let batch = self.batch(files, &mut read, &Plugins::default());
            // Each worker owns these events, so the lazy resolution cache
            // can be filled here without locks or sharing a plugin VM.
            for event in &batch.0 {
                event.resolved(config, dicts);
            }
            batch
        };
        if workers == 1 {
            return read_batch(paths);
        }
        std::thread::scope(|scope| {
            let jobs: Vec<_> = paths
                .chunks(chunk)
                .map(|slice| {
                    let handle =
                        std::thread::Builder::new().spawn_scoped(scope, move || read_batch(slice));
                    (slice, handle)
                })
                .collect();
            let mut events = Vec::with_capacity(paths.len());
            let mut issues = Vec::new();
            for (slice, job) in jobs {
                let (batch, errors) = match job {
                    Ok(handle) => handle
                        .join()
                        .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                    Err(_) => read_batch(slice),
                };
                events.extend(batch);
                issues.extend(errors);
            }
            (events, issues)
        })
    }
    fn batch(&self, paths: &[(String, PathBuf)], reader: &mut Reader, plugins: &Plugins) -> Batch {
        let Some(matcher) = &self.taxonomy.template else {
            return Batch::default();
        };
        let mut events = Vec::with_capacity(paths.len());
        let mut issues = Vec::new();
        for (rel, file) in paths {
            let Some(vars) = matcher.extract(rel) else {
                continue;
            };
            match reader(file)
                .map_err(|e| Issue::new("", e))
                .and_then(|d| self.event(rel, file, d, &vars, plugins))
            {
                Ok(event) => events.push(event),
                Err(issue) => issues.push(issue.at(rel)),
            }
        }
        (events, issues)
    }
    fn event(
        &self,
        rel: &str,
        file: &Path,
        doc: Document,
        vars: &Value,
        plugins: &Plugins,
    ) -> Result<Event, Issue> {
        let value = &doc.value;
        if !value.is_object() {
            return Err(Issue::new(
                "",
                "Expected a mapping with 'opentp' and 'event'",
            ));
        }
        let ev = &value["event"];
        for (node, at) in [(ev, "event"), (&ev["taxonomy"], "event.taxonomy")] {
            if node.is_null() {
                return Err(Issue::new(at, format!("Missing required field: {at}")));
            }
            if !node.is_object() {
                return Err(Issue::new(
                    at,
                    format!("Invalid field: {at} must be a mapping"),
                ));
            }
        }
        let mut walk = Walk::new(&doc, true);
        let mut unknown = vec![];
        for (node, prefix, allowed, names) in [
            (
                value,
                "",
                "an event file has opentp and event",
                &["opentp", "event"][..],
            ),
            (
                ev,
                "event.",
                "an event has key, lifecycle, taxonomy, aliases, ignore and payload",
                &[
                    "key",
                    "lifecycle",
                    "taxonomy",
                    "aliases",
                    "ignore",
                    "payload",
                ][..],
            ),
        ] {
            for (k, _) in entries(node) {
                if !k.starts_with("x-") && k != "<<" && !names.contains(&k.as_str()) {
                    let mut reason = suggestion(k, names.iter().copied());
                    if reason.is_empty() {
                        reason = format!(": {allowed}")
                    }
                    if k == "description" {
                        reason.push_str(" (describe an event with a taxonomy field)")
                    }
                    unknown.push(Issue::new(
                        format!("{prefix}{k}"),
                        format!("Unknown key '{k}'{reason}"),
                    ))
                }
            }
        }
        unknown.append(&mut walk.issues);
        walk.issues = unknown;
        let structure = schema::issues(File::Event, value);
        let taxonomy = self.taxonomy.extract(self.defs, vars, &ev["taxonomy"]);
        let (expected, key_error) =
            match self.taxonomy.key.as_ref().map(|parts| {
                template::render(parts, &taxonomy, &self.keygen["transforms"], plugins)
            }) {
                Some(Ok(s)) => (Some(s), None),
                Some(Err(e)) => (None, Some(e)),
                None => (None, None),
            };
        let key = text(&ev["key"]).to_owned();
        Ok(Event {
            file: file.to_owned(),
            path: rel.into(),
            doc: doc.value,
            key,
            expected,
            key_error,
            taxonomy,
            walk,
            structure,
            resolved: Default::default(),
        })
    }
}
