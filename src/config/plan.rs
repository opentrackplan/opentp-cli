use super::{files, read};
use crate::{
    diagnostics::{Issue, Log},
    model::{Dictionaries, Event, entries, suggestion, text},
    parser::Document,
    resolver::types::{Documents, Registry},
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
    pub(crate) root_yml: bool,
    pub config: Value,
    pub settings: Value,
    pub settings_path: Option<PathBuf>,
    pub pinned: Option<String>,
    pub tracker_origin: Value,
    pub plan_webhooks: Vec<String>,
    pub walk: Walk,
    pub types: Registry,
    pub original: Option<Value>,
    pub dicts: Dictionaries,
    pub dict_types: std::collections::HashMap<String, String>,
    pub events: Vec<Event>,
    pub dict_errors: Vec<Issue>,
    pub event_errors: Vec<Issue>,
    pub unmatched_event_paths: Vec<String>,
    pub keygen_errors: Vec<Issue>,
    pub taxonomy: Taxonomy,
    pub bases: crate::resolver::Bases,
}
impl Plan {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn from_project(project: super::application::Project) -> Result<Self, String> {
        use crate::validation::Validator;
        let settings = project.settings;
        let mut plan = Plan::from_documents(
            &project.root,
            project.doc,
            settings.value,
            settings.path,
            project.pinned,
        );
        plan.plan_webhooks = project.plan_webhooks;
        plan.tracker_origin = project.tracker_origin;
        {
            let problems = Validator::new(&plan, &[], false).checks.binding_problems();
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
    ) -> Self {
        let walk = Walk::new(&doc, false);
        let config = doc.value;
        let keygen = if pinned.is_some() {
            &Value::Null
        } else {
            &settings["keygen"]
        };
        let keygen_errors = keygen_problems(keygen, &config);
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
            root_yml: !root.as_os_str().is_empty() && root.join("opentp.yml").is_file(),
            config,
            settings,
            settings_path,
            pinned,
            tracker_origin: Value::Null,
            plan_webhooks: vec![],
            walk,
            types: Registry::default(),
            original: None,
            dicts: Dictionaries::new(),
            dict_types: Default::default(),
            events: vec![],
            dict_errors: vec![],
            event_errors: vec![],
            unmatched_event_paths: vec![],
            keygen_errors,
            taxonomy,
            bases: Default::default(),
        }
    }
    pub fn profile(&self) -> crate::Spec {
        crate::Spec::of(&self.config)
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
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn load_with(&mut self, log: Log, read: &mut Reader) -> Result<(), String> {
        self.load_dictionaries(log, read)?;
        self.load_events_with(log, Some(read))
    }
    pub fn source_config(&self) -> &Value {
        self.original.as_ref().unwrap_or(&self.config)
    }
    pub fn types_dir(&self) -> PathBuf {
        files::join(
            &self.root,
            self.spec()["paths"]["types"]["root"]
                .as_str()
                .unwrap_or("/types"),
        )
    }
    // The second owned root is the legacy dictionary tree or the type tree.
    pub(crate) fn dictionaries_dir(&self) -> Option<PathBuf> {
        if self.profile() == crate::Spec::December {
            return Some(self.types_dir());
        }
        self.spec()["paths"]["dictionaries"]["root"]
            .as_str()
            .map(|dir| files::join(&self.root, dir))
    }
    fn exclusions(&self, dir: &Path, other: Option<&Path>) -> files::Exclusions {
        if self.profile() != crate::Spec::September {
            files::Exclusions::new(dir, other, self.settings_path.as_deref())
        } else {
            files::Exclusions::default()
        }
    }
    fn load_dictionaries(&mut self, log: Log, read: &mut Reader) -> Result<(), String> {
        if self.profile() == crate::Spec::December {
            let dir = self.types_dir();
            if files::absolute(&dir) == files::absolute(&self.events_dir()) {
                self.dict_errors.push(
                    Issue::new(
                        "spec.paths.types.root",
                        "Event and type roots must be distinct",
                    )
                    .at("opentp.yaml")
                    .with_rule("nameCollision"),
                );
            }
            if self.spec()["paths"].get("types").is_some() && !dir.is_dir() {
                self.dict_errors.push(
                    Issue::new(
                        "spec.paths.types.root",
                        format!("Type directory not found: {}", dir.display()),
                    )
                    .at("opentp.yaml")
                    .with_rule("typeMissing"),
                );
            }
            let mut docs = Documents::new();
            for (relative, file) in files::scan_except(
                &dir,
                &self.root,
                &self.exclusions(&dir, Some(&self.events_dir())),
            )? {
                let name = files::slash(file.strip_prefix(&self.root).unwrap_or(&file));
                let Some(id) = relative
                    .strip_suffix(".yaml")
                    .or_else(|| relative.strip_suffix(".yml"))
                else {
                    self.dict_errors.push(
                        Issue::new("", "Type files require a lowercase .yaml or .yml suffix")
                            .at(&name),
                    );
                    continue;
                };
                if docs.contains_key(id) {
                    self.dict_errors.push(
                        Issue::new("type", format!("Duplicate type ID '{id}'"))
                            .at(&name)
                            .with_rule("nameCollision"),
                    );
                    continue;
                }
                match read(&file) {
                    Err(e) => self.dict_errors.push(Issue::new("", e).at(&name)),
                    Ok(doc) => {
                        for at in doc.merges {
                            self.dict_errors
                                .push(Issue::new(at, crate::validation::document::MERGE).at(&name));
                        }
                        docs.insert(id.to_owned(), (name, doc.value));
                    }
                }
            }
            self.install_types(docs);
        } else if let Some(dir) = self.dictionaries_dir() {
            log.debug(format!("Loading dictionaries path={}", files::quoted(&dir)));
            let excluded = self.exclusions(&dir, Some(&self.events_dir()));
            (self.dicts, self.dict_errors) = files::dictionaries_with(
                &dir,
                &self.root,
                self.pinned.is_some(),
                read,
                self.profile(),
                &mut self.dict_types,
                &excluded,
            )?;
            log.debug(format!(
                "Dictionaries loaded count={} issues={}",
                self.dicts.len(),
                self.dict_errors.len()
            ));
        }
        self.bases = crate::resolver::bases(&self.config, &self.dicts);
        Ok(())
    }
    pub(crate) fn install_types(&mut self, docs: Documents) {
        if let Some(original) = self.original.take() {
            self.config = original
        }
        self.dicts.clear();
        self.dict_types.clear();
        self.types = Registry::from_documents(docs, &mut self.dicts, &mut self.dict_errors);
        for id in self.dicts.keys() {
            if let Some(def) = self.types.declarations.get(id) {
                self.dict_types
                    .insert(id.clone(), text(&def.field["type"]).into());
            }
        }
        let structural = schema::issues_in(self.profile(), File::Plan, &self.config);
        self.walk.checked_structure = true;
        if !structural.is_empty() {
            self.walk.issues.extend(structural);
            return;
        }
        self.original = Some(self.config.clone());
        self.types
            .prepare_config(&mut self.config, &self.dicts, &mut self.dict_errors);
        self.keygen_errors = keygen_problems(self.keygen(), &self.config);
        self.taxonomy = Taxonomy::new(
            &self.config,
            if self.keygen_errors.is_empty() {
                self.keygen()
            } else {
                &Value::Null
            },
        );
    }
    pub fn load_events(&mut self, log: Log) -> Result<(), String> {
        self.load_events_with(log, None)
    }
    fn loader(&self) -> EventLoader<'_> {
        EventLoader {
            plan: self,
            profile: self.profile(),
            taxonomy: &self.taxonomy,
            defs: self.defs(),
            keygen: self.keygen(),
        }
    }
    fn load_events_with(&mut self, log: Log, overlay: Option<&mut Reader>) -> Result<(), String> {
        self.events.clear();
        self.event_errors.clear();
        self.unmatched_event_paths.clear();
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
        let excluded = self.exclusions(&dir, self.dictionaries_dir().as_deref());
        let paths = files::scan_except(&dir, &self.root, &excluded)?;
        let loader = self.loader();
        let batch = match overlay {
            Some(reader) => loader.batch(&paths, reader),
            None if paths.len() < 128 => loader.batch(&paths, &mut read),
            None => loader.parallel(&paths, &self.config, &self.dicts),
        };
        self.events = batch.events;
        self.event_errors = batch.errors;
        self.unmatched_event_paths = batch.unmatched;
        // September excluded nested non-event files only from this diagnostic.
        if self.profile() == crate::Spec::September && !self.unmatched_event_paths.is_empty() {
            let root = files::absolute(&dir);
            let dictionaries = self.dictionaries_dir().as_deref().map(files::absolute);
            self.unmatched_event_paths.retain(|rel| {
                let file = root.join(rel);
                self.settings_path.as_ref() != Some(&file)
                    && !dictionaries.as_ref().is_some_and(|d| file.starts_with(d))
            });
        }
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
        self.loader().event(rel, file, doc, vars)
    }
}

#[derive(Default)]
struct Batch {
    events: Vec<Event>,
    errors: Vec<Issue>,
    unmatched: Vec<String>,
}
struct EventLoader<'a> {
    plan: &'a Plan,
    profile: crate::Spec,
    taxonomy: &'a Taxonomy,
    defs: &'a Value,
    keygen: &'a Value,
}

impl EventLoader<'_> {
    /// Only independent file reads, parsing and structural checks run on workers.
    /// Migration overlays use the sequential path. Joining
    /// adjacent slices in input order preserves duplicate-key and error order.
    fn parallel(&self, paths: &[(String, PathBuf)], config: &Value, dicts: &Dictionaries) -> Batch {
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8);
        let chunk = paths.len().div_ceil(workers).max(64);
        #[cfg(not(target_arch = "wasm32"))]
        let capture = crate::locations::active();
        let read_batch = |files: &[(String, PathBuf)]| {
            #[cfg(not(target_arch = "wasm32"))]
            let _guard = crate::locations::enter(capture.clone());
            let batch = self.batch(files, &mut read);
            // Each worker owns these events, so the lazy resolution cache
            // can be filled here without locks.
            for event in &batch.events {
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
            let mut result = Batch {
                events: Vec::with_capacity(paths.len()),
                ..Default::default()
            };
            for (slice, job) in jobs {
                let batch = match job {
                    Ok(handle) => handle
                        .join()
                        .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                    Err(_) => read_batch(slice),
                };
                result.events.extend(batch.events);
                result.errors.extend(batch.errors);
                result.unmatched.extend(batch.unmatched);
            }
            result
        })
    }
    fn batch(&self, paths: &[(String, PathBuf)], reader: &mut Reader) -> Batch {
        let Some(matcher) = &self.taxonomy.template else {
            return Batch::default();
        };
        let mut batch = Batch {
            events: Vec::with_capacity(paths.len()),
            ..Default::default()
        };
        for (rel, file) in paths {
            let Some(vars) = matcher.extract(rel) else {
                batch.unmatched.push(rel.clone());
                continue;
            };
            match reader(file)
                .map_err(|e| Issue::new("", e))
                .and_then(|d| self.event(rel, file, d, &vars))
            {
                Ok(event) => batch.events.push(event),
                Err(issue) => batch.errors.push(issue.for_event(rel)),
            }
        }
        batch
    }
    fn event(&self, rel: &str, file: &Path, doc: Document, vars: &Value) -> Result<Event, Issue> {
        let value = &doc.value;
        if !value.is_object() {
            return Err(Issue::new(
                "",
                "Expected a mapping with 'opentp' and 'event'",
            ));
        }
        let ev = &value["event"];
        for (node, at) in [(ev, "event"), (&ev["taxonomy"], "event.taxonomy")] {
            if self.profile != crate::Spec::September
                && at == "event.taxonomy"
                && ev.get("taxonomy").is_none()
            {
                continue;
            }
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
        let structure = schema::issues_in(self.profile, File::Event, value);
        let taxonomy = self.taxonomy.extract(self.defs, vars, &ev["taxonomy"]);
        if self.profile != crate::Spec::September {
            for (name, value) in entries(&ev["taxonomy"]) {
                let at = format!("taxonomy.{name}");
                if self.defs.get(name).is_none() {
                    let hint = suggestion(name, entries(self.defs).map(|(k, _)| k.as_str()));
                    walk.issues.push(
                        Issue::new(at, format!("Unknown taxonomy field '{name}'{hint}"))
                            .with_rule("unknownTaxonomy"),
                    );
                } else if vars.get(name).is_some() && &taxonomy[name] != value {
                    walk.issues.push(Issue::new(at,format!("Body value differs from path capture '{name}' in spec.paths.events.template")).with_rule("captureConflict"));
                }
            }
            for (name, _) in entries(vars) {
                let ty = text(&self.defs[name]["type"]);
                if !schema::matches_type(ty, &taxonomy[name]) {
                    walk.issues.push(
                        Issue::new(
                            format!("taxonomy.{name}"),
                            format!("Path capture '{name}' is not a valid {ty}"),
                        )
                        .with_rule("captureType"),
                    );
                }
            }
        }
        let (expected, key_error) = match self
            .taxonomy
            .key
            .as_ref()
            .map(|parts| template::render(parts, &taxonomy, &self.keygen["transforms"]))
        {
            Some(Ok(s)) => (Some(s), None),
            Some(Err(e)) => (None, Some(e)),
            None => (None, None),
        };
        let key = text(&ev["key"]).to_owned();
        let resolved = std::sync::OnceLock::new();
        if self.profile == crate::Spec::December && structure.is_empty() {
            let payload =
                self.plan
                    .types
                    .prepare_payload(&ev["payload"], &self.plan.dicts, &mut walk.issues);
            resolved.get_or_init(|| {
                crate::resolver::resolve(&payload, &self.plan.config, &self.plan.dicts)
            });
        }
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
            resolved,
        })
    }
}
