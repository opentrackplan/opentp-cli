//! Optional diagnostic provenance. Record only file identity and a digest during
//! the original read, then reparse only the files needed for actual diagnostics.
use crate::{
    config::{files, plan::Plan},
    diagnostics::{Issue, Origin},
    model::text,
    parser::{self, Kind, Node, write::FileId},
    resolver::origin::Source,
    snapshot::Snapshot,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(PartialEq, Eq)]
struct Stamp(FileId, [u8; 32]);

fn contents(path: &Path) -> io::Result<(String, Option<Stamp>)> {
    let mut file = File::open(path)?;
    #[cfg(unix)]
    let id = {
        use std::os::unix::fs::MetadataExt;
        file.metadata().ok().map(|m| (m.dev(), m.ino()))
    };
    #[cfg(windows)]
    let id = winapi_util::file::information(&file)
        .ok()
        .map(|m| (m.volume_serial_number(), m.file_index()));
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    let stamp = id.map(|id| Stamp(id, Sha256::digest(text.as_bytes()).into()));
    Ok((text, stamp))
}

#[derive(Default, Clone)]
pub(crate) struct Capture(Arc<Mutex<HashMap<PathBuf, Option<Stamp>>>>);
thread_local! {
    static READS: RefCell<Option<Capture>> = const { RefCell::new(None) };
}
pub(crate) struct Guard(Option<Capture>);
impl Drop for Guard {
    fn drop(&mut self) {
        READS.replace(self.0.take());
    }
}
pub(crate) fn active() -> Option<Capture> {
    READS.with_borrow(Clone::clone)
}
pub(crate) fn enter(capture: Option<Capture>) -> Guard {
    Guard(READS.replace(capture))
}
pub(crate) fn capture<T>(enabled: bool, load: impl FnOnce() -> T) -> (T, Sources) {
    if !enabled {
        return (load(), Sources::default());
    }
    let records = Capture::default();
    let result = {
        let _scope = enter(Some(records.clone()));
        load()
    };
    let stamps = std::mem::take(&mut *records.0.lock().unwrap());
    (
        result,
        Sources {
            stamps,
            ..Sources::default()
        },
    )
}
pub(crate) fn read(path: &Path) -> io::Result<String> {
    let Some(capture) = active() else {
        return fs::read_to_string(path);
    };
    let (text, stamp) = contents(path)?;
    let mut map = capture.0.lock().unwrap();
    // Two different reads of the same path cannot identify one declaration.
    map.entry(path.to_owned())
        .and_modify(|previous| {
            if *previous != stamp {
                *previous = None
            }
        })
        .or_insert(stamp);
    Ok(text)
}

struct Syntax {
    text: String,
    root: Node,
    lines: Vec<usize>,
}
impl Syntax {
    fn load(path: &Path, stamp: &Stamp) -> Option<Self> {
        let (text, actual) = contents(path).ok()?;
        if actual.as_ref() != Some(stamp) {
            return None;
        }
        let root = parser::source(&text).ok()?.root?;
        let mut lines = vec![0];
        for (i, c) in text.bytes().enumerate() {
            if c == b'\n' || (c == b'\r' && text.as_bytes().get(i + 1) != Some(&b'\n')) {
                lines.push(i + 1)
            }
        }
        Some(Self { text, root, lines })
    }
    fn position(&self, parts: &[String], data: &mut Value) {
        let mut node = &self.root;
        let mut offset = None;
        let mut segments = Vec::new();
        for part in parts {
            match &node.kind {
                Kind::Map(_) => {
                    let Some(pair) = node.pair(part) else { break };
                    offset = Some(pair.key.range.start);
                    node = &pair.value;
                    segments.push(json!(part));
                }
                Kind::List(items) => {
                    let Some((index, item)) = part
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| items.get(i).map(|v| (i, v)))
                    else {
                        break;
                    };
                    offset = Some(item.range.start);
                    node = item;
                    segments.push(json!(index));
                }
                Kind::Alias(_) => {
                    offset = Some(node.range.start);
                    break;
                }
                Kind::Scalar(_) => break,
            }
        }
        if matches!(node.kind, Kind::Alias(_)) {
            offset = Some(node.range.start)
        }
        let Some(byte) = offset.filter(|&b| b < self.text.len() && self.text.is_char_boundary(b))
        else {
            return;
        };
        let line = self.lines.partition_point(|&b| b <= byte);
        let prefix = &self.text[self.lines[line - 1]..byte];
        let column = prefix
            .strip_prefix('\u{feff}')
            .unwrap_or(prefix)
            .chars()
            .count()
            + 1;
        data["segments"] = Value::Array(segments);
        data["line"] = json!(line);
        data["column"] = json!(column);
    }
}

// Older diagnostics have human-readable paths. Match *whole literal keys*
// against the document, including keys such as 'v1.0' and 'item[0]'. If two
// declarations share one display string we cannot safely pick either one.
fn display_path(root: &Node, display: &str) -> Option<Vec<String>> {
    fn visit(node: &Node, rest: &str, parts: &mut Vec<String>, found: &mut Vec<Vec<String>>) {
        if found.len() > 1 {
            return;
        }
        if rest.is_empty() || matches!(node.kind, Kind::Alias(_)) {
            found.push(parts.clone());
            return;
        }
        let previous = found.len();
        for pair in node.pairs() {
            if let Some(tail) = rest.strip_prefix(&pair.name)
                && (tail.is_empty() || tail.starts_with(['.', '[']))
            {
                parts.push(pair.name.clone());
                visit(
                    &pair.value,
                    tail.strip_prefix('.').unwrap_or(tail),
                    parts,
                    found,
                );
                parts.pop();
            }
        }
        if let Some((idx, tail)) = rest.strip_prefix('[').and_then(|s| s.split_once(']'))
            && let Ok(i) = idx.parse::<usize>()
            && let Some(item) = node.items().get(i)
        {
            parts.push(idx.to_owned());
            visit(item, tail.strip_prefix('.').unwrap_or(tail), parts, found);
            parts.pop();
        }
        // A missing child has no token. Only use an unambiguous owning map.
        if found.len() == previous && !parts.is_empty() && matches!(node.kind, Kind::Map(_)) {
            found.push(parts.clone());
        }
    }
    let mut found = vec![];
    visit(root, display, &mut vec![], &mut found);
    if found.len() == 1 { found.pop() } else { None }
}

#[derive(Default)]
pub(crate) struct Sources {
    stamps: HashMap<PathBuf, Option<Stamp>>,
    syntax: HashMap<PathBuf, Option<Syntax>>,
}

impl Sources {
    fn locate(
        &mut self,
        plan: &Plan,
        path: &Path,
        explicit: Option<&[String]>,
        display: &str,
    ) -> Option<Value> {
        if plan.pinned.is_some() {
            return None;
        }
        let relative = path.strip_prefix(&plan.root).ok()?;
        if relative.as_os_str().is_empty()
            || relative.to_str()?.contains('\u{fffd}')
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return None;
        }
        let file = files::slash(relative);
        if file.contains('\\') || file.chars().any(char::is_control) {
            return None;
        }
        let mut data = json!({"file":file,"segments":[]});
        if explicit.is_none() && display.is_empty() {
            return Some(data);
        }
        let syntax = self.syntax.entry(path.to_owned()).or_insert_with(|| {
            let stamp = self.stamps.get(path)?.as_ref()?;
            let mut cursor = plan.root.clone();
            for component in relative {
                cursor.push(component);
                if cursor.is_symlink() {
                    return None;
                }
            }
            if !cursor.is_file() {
                return None;
            }
            Syntax::load(path, stamp)
        });
        if let Some(syntax) = syntax {
            if let Some(parts) = explicit {
                syntax.position(parts, &mut data)
            } else if let Some(parts) = display_path(&syntax.root, display) {
                syntax.position(&parts, &mut data)
            }
        }
        Some(data)
    }

    fn source_location(&mut self, plan: &Plan, source: &Source) -> Option<Value> {
        self.locate(
            plan,
            &plan.root.join(&source.file),
            Some(&source.segments),
            "",
        )
    }

    fn issue(&mut self, plan: &Plan, issue: &Issue) -> Option<Value> {
        let mut path = issue.path.clone();
        let file = match issue.origin.as_deref().unwrap_or(&Origin::Document) {
            Origin::Declaration(source) => return self.source_location(plan, source),
            Origin::Event => {
                if matches!(path.split('.').next(), Some("payload" | "taxonomy")) {
                    path.insert_str(0, "event.");
                }
                plan.events_dir().join(&issue.event)
            }
            Origin::Dictionary => {
                let name = issue.event.strip_prefix("dictionaries/")?;
                plan.dictionaries_dir()?.join(name)
            }
            Origin::Document => match issue.event.as_str() {
                "opentp.yaml" | "opentp.yml" => crate::config::find(&plan.root)?,
                "opentp.cli.yaml" | "opentp.cli.yml" => plan.settings_path.clone()?,
                file if plan.profile() == crate::Spec::December
                    && plan.root.join(file).starts_with(plan.types_dir()) =>
                {
                    plan.root.join(file)
                }
                _ => return None,
            },
        };
        self.locate(plan, &file, None, &path)
    }

    pub(crate) fn diagnostics(
        &mut self,
        plan: &Plan,
        report: &mut Value,
        errors: &[&Issue],
        warnings: &[&Issue],
    ) {
        for (key, issues) in [("errors", errors), ("warnings", warnings)] {
            for (row, issue) in report[key].as_array_mut().unwrap().iter_mut().zip(issues) {
                let code = issue.rule.as_deref().unwrap_or(
                    match issue.origin.as_deref().unwrap_or(&Origin::Document) {
                        Origin::Dictionary => "dictionary",
                        Origin::Document if issue.event.starts_with("opentp.cli.") => "settings",
                        Origin::Document => "configuration",
                        Origin::Event if issue.path.is_empty() => "eventFile",
                        Origin::Event | Origin::Declaration(_) => "event",
                    },
                );
                row["code"] = json!(code);
                if let Some(location) = self.issue(plan, issue) {
                    row["location"] = location
                }
            }
        }
    }

    pub(crate) fn changes(&mut self, snap: &Snapshot, data: &mut Value, side: &str) {
        let key = format!("{side}Source");
        let output = format!("{side}Location");
        for row in data["changes"].as_array_mut().unwrap() {
            let Some(file) = row[&key]["file"].as_str() else {
                continue;
            };
            let Some(segments) = row[&key]["segments"].as_array() else {
                continue;
            };
            let parts = segments
                .iter()
                .map(|v| text(v).to_owned())
                .collect::<Vec<_>>();
            if let Some(loc) = self.locate(&snap.plan, &snap.plan.root.join(file), Some(&parts), "")
            {
                row[&output] = loc;
            }
        }
    }
    pub(crate) fn pairs(&mut self, snap: &Snapshot, data: &mut Value) {
        for pair in data["newOverlaps"].as_array_mut().unwrap() {
            let locations = pair["keys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    let event = snap.by_key(text(v))?;
                    let src = Source::event(&snap.plan, event, &["event", "key"]);
                    self.source_location(&snap.plan, &src)
                })
                .collect::<Vec<_>>();
            pair["locations"] = json!(locations);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_labels_are_not_guessed_and_alias_uses_point_to_their_own_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.yml");
        let body = "'v.1': &v {key: abc}\nv: {'1': {key: xyz}}\nchild: *v\nanother: *v\n";
        fs::write(&file, body).unwrap();
        let (_, readings) = capture(true, || read(&file).unwrap());
        let stamp = readings.stamps[&file].as_ref().unwrap();
        let syntax = Syntax::load(&file, stamp).unwrap();
        assert_eq!(display_path(&syntax.root, "v.1.key"), None);
        assert_eq!(display_path(&syntax.root, "v.missing").unwrap(), ["v"]);
        for (alias, line, col) in [("child", 3, 8), ("another", 4, 10)] {
            let mut data = json!({});
            syntax.position(&[alias.into(), "key".into()], &mut data);
            assert_eq!(data, json!({"segments":[alias],"line":line,"column":col}));
        }
        fs::write(&file, body.replace("abc", "def")).unwrap();
        assert!(Syntax::load(&file, stamp).is_none());
        fs::rename(&file, dir.path().join("original")).unwrap();
        fs::write(&file, body).unwrap();
        assert!(Syntax::load(&file, stamp).is_none());
        assert!(active().is_none());
    }
}
