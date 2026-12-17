use crate::{PREVIOUS_SPEC_VERSION, SPEC_VERSION};
use indexmap::IndexMap;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    Write,
    DryRun,
    Check,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Finding {
    pub file: String,
    pub path: String,
    pub message: String,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct PresenceChange {
    pub file: String,
    pub path: String,
    pub field: String,
    pub targets: Vec<String>,
}
impl Finding {
    pub fn new(file: &str, path: &str, msg: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            path: path.into(),
            message: msg.into(),
        }
    }
    pub fn internal(file: &str, error: impl std::fmt::Display) -> Self {
        Self::new(
            file,
            "",
            format!(
                "Internal error ({error}); nothing was written. Please report this with the original file"
            ),
        )
    }
}
#[derive(Default)]
pub(super) struct Findings {
    pub warnings: Vec<Finding>,
    pub manual: Vec<Finding>,
    pub review: Vec<Finding>,
    pub blockers: Vec<Finding>,
}
impl Findings {
    pub fn warn(&mut self, file: &str, path: &str, msg: impl Into<String>) {
        self.warnings.push(Finding::new(file, path, msg))
    }
    pub fn manual(&mut self, file: &str, path: &str, msg: impl Into<String>) {
        let item = Finding::new(file, path, msg);
        if !self.manual.contains(&item) {
            self.manual.push(item)
        }
    }
}

#[derive(Default, Debug)]
pub(super) struct Notes {
    counts: IndexMap<String, usize>,
    details: Vec<String>,
}
impl Notes {
    pub fn count(&mut self, label: impl Into<String>) {
        self.add(label, 1)
    }
    pub fn add(&mut self, label: impl Into<String>, count: usize) {
        *self.counts.entry(label.into()).or_default() += count
    }
    pub fn note(&mut self, s: impl Into<String>) {
        let text = s.into();
        if !self.details.contains(&text) {
            self.details.push(text)
        }
    }
    pub fn lines(self) -> Vec<String> {
        let mut lines = self.details;
        lines.extend(
            self.counts
                .into_iter()
                .map(|(s, n)| if n > 1 { format!("{s} ({n})") } else { s }),
        );
        lines
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub file: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub outside_roots: bool,
    pub changes: Vec<String>,
}
impl Change {
    pub(super) fn new(file: &str, kind: &'static str, outside_roots: bool, notes: Notes) -> Self {
        Self {
            file: file.into(),
            kind,
            outside_roots,
            changes: notes.lines(),
        }
    }
}
#[derive(Default, Debug, Serialize)]
pub struct Catalog {
    pub fields: usize,
    pub slots: Vec<String>,
}
#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub from: &'static str,
    pub to: &'static str,
    pub mode: Mode,
    pub written: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready: Option<bool>,
    pub changed: usize,
    pub created: usize,
    pub warnings: usize,
    pub manual: usize,
    pub catalog: Catalog,
    pub moved_base_fields: usize,
    pub webhook_bindings: Vec<String>,
    pub keygen_moved: bool,
    pub next_steps: Vec<String>,
}
#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    #[serde(skip)]
    pub(crate) write_error: bool,
    pub exit_code: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_error: Option<String>,
    pub errors: Vec<Finding>,
    pub changed: Vec<Change>,
    pub created: Vec<Change>,
    pub warnings: Vec<Finding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub presence_changes: Vec<PresenceChange>,
    pub manual: Vec<Finding>,
    pub summary: Summary,
    pub nothing_to_migrate: bool,
    #[serde(flatten)]
    pub review: Option<super::review::Review>,
}
impl Outcome {
    pub(super) fn empty(mode: Mode) -> Self {
        Self {
            summary: Summary {
                from: PREVIOUS_SPEC_VERSION,
                to: SPEC_VERSION,
                mode,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    pub(super) fn usage(mode: Mode, e: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            usage_error: Some(e.into().replace("\n✗ ", "\n")),
            ..Self::empty(mode)
        }
    }
    pub(super) fn failed(mode: Mode, errors: Vec<Finding>) -> Self {
        Self {
            exit_code: 1,
            errors,
            ..Self::empty(mode)
        }
    }
    pub(super) fn finish(&mut self) {
        let s = &mut self.summary;
        s.warnings = self.warnings.len();
        s.manual = self.manual.len();
        s.changed = self.changed.len();
        s.created = self.created.len();
        self.nothing_to_migrate = s.changed + s.created == 0;
        if !self.nothing_to_migrate {
            if s.mode == Mode::Check {
                self.exit_code = 1
            }
            s.next_steps = vec![
                "Run \"opentp validate\" and fix what it reports (the manual items, if any)."
                    .into(),
                format!(
                    "Bump every pinned opentp (OPENTP_VERSION, CI images, the cli range in opentp.cli.yaml) to \"{}\" in the same commit.",
                    super::cli_range(crate::VERSION)
                ),
            ]
        }
    }
}

pub const MERGE_KEY: &str = "YAML merge keys (<<) are not supported (2026-09 is YAML 1.2, where << is an ordinary key): write the merged keys out in this mapping";
pub const REQUIRED_FALSE: &str = "required: false next to value removed: the field is now always present (2026-09 has no optional constant; use versions for a transition period)";
pub const VALUE_REQUIRED: &str = "valueRequired removed: 2026-09 has no valueRequired (a policy on the catalog or common field says what every event must do)";
