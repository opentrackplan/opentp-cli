//! Work in byte ranges of the original text. Nested mapping changes are folded
//! into their parent's replacement before the final non-overlapping edit pass.
use super::{
    report::{Finding, Notes},
    scan::File,
};
use crate::{
    SEPTEMBER_VERSION,
    model::entries,
    parser::{
        Kind, Node, Pair,
        edit::{self, Edit, eol, line_end, line_start},
        yaml,
    },
};
use serde_json::Value;
use std::{collections::HashMap, ops::Range};
pub type Changes = HashMap<String, Option<String>>;
pub type Edits = Vec<Edit>;

pub fn contains_alias(n: &Node) -> bool {
    matches!(n.kind, Kind::Alias(_))
        || n.pairs().iter().any(|p| contains_alias(&p.value))
        || n.items().iter().any(contains_alias)
}
pub fn walk<'a>(node: &'a Node, at: &str, visit: &mut impl FnMut(&'a Node, &str)) {
    visit(node, at);
    for pair in node.pairs() {
        walk(&pair.value, &crate::model::path(at, &pair.name), visit)
    }
    for (i, item) in node.items().iter().enumerate() {
        walk(item, &format!("{at}[{i}]"), visit)
    }
}
pub fn anchor<'a>(s: &'a str, node: &Node) -> Option<&'a str> {
    if node.anchor == 0 {
        return None;
    }
    s.get(node.prefix..node.range.start)?
        .split_whitespace()
        .find_map(|s| s.strip_prefix('&'))
}
pub fn resolve<'a>(root: &'a Node, node: &'a Node) -> &'a Node {
    let Kind::Alias(id) = node.kind else {
        return node;
    };
    let mut result = node;
    walk(root, "", &mut |n, _| {
        if n.anchor == id {
            result = n
        }
    });
    result
}
pub fn broken(file: &str, old: Option<&File>, text: &str, reason: &str) -> Vec<Finding> {
    let mut problems = vec![];
    if let Some(old) = old
        && let Some(name) =
            reason.strip_prefix("Unresolved alias (the anchor must be set before the alias): ")
    {
        let mut anchors = vec![];
        walk(old.root(), "", &mut |n, path| {
            if anchor(&old.source, n) == Some(name) {
                anchors.push(path.to_owned())
            }
        });
        let needle = format!("*{name}");
        let mut patched = text.to_owned();
        let mut offsets = vec![];
        for (start, _) in text.match_indices(&needle) {
            if !text[start + needle.len()..]
                .chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || ",[]{}".contains(c))
            {
                continue;
            }
            // Keep the offset of every key, including non-ASCII aliases.
            patched.replace_range(
                start..start + needle.len(),
                &format!("~{}", " ".repeat(name.len())),
            );
            offsets.push(start)
        }
        if let Ok(doc) = crate::parser::source(&patched)
            && let Some(root) = doc.root
        {
            let mut found = false;
            walk(&root, "", &mut |node, path| {
                if anchor(&patched, node) == Some(name) {
                    found = true
                }
                if !found
                    && offsets.contains(&node.range.start)
                    && matches!(node.kind, Kind::Scalar(_))
                {
                    let msg = if anchors.is_empty() {
                        format!("The alias *{name} has no anchor after the migration")
                    } else {
                        format!(
                            "The alias *{name} needs the anchor &{name} set at {}, which the migration moves after the alias or removes",
                            anchors.join(", ")
                        )
                    };
                    problems.push(Finding::new(file,path,format!("{msg}: expand the alias (write the anchored content in its place) and run opentp migrate again")))
                }
            })
        }
    }
    if problems.is_empty() {
        problems.push(Finding::new(file,"",format!("The migrated text cannot be parsed ({reason}); nothing was written. Please report this with the original file")))
    }
    problems
}

pub fn mapping(n: &Node) -> bool {
    matches!(n.kind, Kind::Map(_))
}
pub fn block<'a>(file: &File, at: &str, n: Option<&'a Node>) -> Result<&'a Node, Finding> {
    if let Some(m) = n.filter(|m| !m.flow && !m.pairs().is_empty()) {
        return Ok(m);
    }
    let reason = if n.is_some_and(|m| m.flow && mapping(m)) {
        "Written in flow style"
    } else {
        "Not a block mapping with at least one key"
    };
    Err(file.error(at,format!("{reason}, which migrate cannot insert into: rewrite {at} in block style and run opentp migrate again")))
}
pub fn error(file: &File, path: &str, msg: impl std::fmt::Display) -> Finding {
    file.error(path,format!("Cannot be edited automatically ({msg}): write it as a plain block mapping and run opentp migrate again"))
}
pub fn column(s: &str, at: usize) -> usize {
    s[line_start(s, at)..at].encode_utf16().count()
}
pub fn blank(s: &str, at: usize) -> bool {
    at < s.len() && s[at..line_end(s, at)].trim().is_empty()
}
pub fn comments(s: &str, mut start: usize) -> usize {
    while start > 0 {
        let previous = line_start(s, start - 1);
        if !s[previous..start].trim_start().starts_with('#') {
            break;
        }
        start = previous;
    }
    start
}
pub fn eol_at<'a>(s: &str, position: usize, eol: &'a str) -> &'a str {
    if position == s.len() && !s.ends_with('\n') {
        eol
    } else {
        ""
    }
}
pub fn terminated(s: &str, eol: &str) -> String {
    if s.is_empty() || s.ends_with('\n') {
        s.to_owned()
    } else {
        format!("{s}{eol}")
    }
}
pub fn reindent(s: &str, from: usize, to: usize) -> String {
    let mut lines = String::new();
    let pad = " ".repeat(to);
    for line in s.split_inclusive('\n') {
        let gap = line
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        if line.trim().is_empty() {
            lines.push_str(&line[gap..])
        } else {
            lines.push_str(&pad);
            lines.push_str(&line[from.min(gap)..])
        }
    }
    lines
}
pub fn pair_range(pair: &Pair) -> Range<usize> {
    pair.key.range.start..pair.value.range.end.max(pair.key.range.end)
}
pub fn end_line(s: &str, end: usize) -> usize {
    if end == 0 || s.as_bytes().get(end - 1) == Some(&b'\n') {
        end
    } else {
        line_end(s, end)
    }
}
pub fn span(s: &str, pair: &Pair) -> Result<Range<usize>, String> {
    let start = pair.key.range.start;
    let left = line_start(s, start);
    if s[left..start].contains(|c| c != ' ') {
        return Err("the key does not start its line".into());
    }
    Ok(left..end_line(s, pair_range(pair).end))
}
pub fn colon(s: &str, pair: &Pair) -> Result<usize, String> {
    let trim = |at| s.len() - s[at..].trim_start_matches([' ', '\t']).len();
    let at = trim(pair.key.range.end);
    if s.as_bytes().get(at) != Some(&b':') {
        return Err("cannot find the ':' after the key".into());
    }
    let mut pos = at + 1;
    loop {
        let at = trim(pos);
        if !s[at..].starts_with(['&', '!']) {
            return Ok(pos);
        }
        pos = s.len()
            - s[at..]
                .trim_start_matches(|c: char| !c.is_whitespace())
                .len()
    }
}
pub fn take(edits: &mut Edits, r: &Range<usize>) -> Edits {
    let mut result = vec![];
    edits.retain(|e| {
        if r.contains(&e.range.start) && e.range.end <= r.end {
            result.push(e.clone());
            false
        } else {
            true
        }
    });
    result
}
pub fn slice(s: &str, r: Range<usize>, edits: &[Edit]) -> Result<String, String> {
    let local: Vec<_> = edits
        .iter()
        .filter(|e| e.range.start >= r.start && e.range.end <= r.end)
        .map(|e| Edit::new(e.range.start - r.start..e.range.end - r.start, &e.text))
        .collect();
    edit::apply(s.get(r).ok_or("invalid text range")?, &local)
}
pub fn padding<'a>(s: &'a str, node: &Node) -> &'a str {
    if s.as_bytes().get(node.range.start + 1) == Some(&b' ') {
        " "
    } else {
        ""
    }
}
pub fn change(
    s: &str,
    map: &Node,
    changes: &Changes,
    insert: &[String],
    edits: &mut Edits,
    parent: Option<&Pair>,
) -> Result<(), String> {
    if changes.is_empty() && insert.is_empty() {
        return Ok(());
    }
    if map.flow {
        let nested = take(edits, &map.range);
        let mut pairs = insert.to_vec();
        for p in map.pairs() {
            match changes.get(&p.name) {
                Some(None) => (),
                Some(Some(t)) => pairs.push(t.clone()),
                None => pairs.push(slice(s, pair_range(p), &nested)?),
            }
        }
        let pad = padding(s, map);
        let replacement = if pairs.is_empty() {
            "{}".into()
        } else {
            format!("{{{pad}{}{pad}}}", pairs.join(", "))
        };
        edits.push(Edit::new(map.range.clone(), replacement));
        return Ok(());
    }
    let mut kept = insert.len();
    for p in map.pairs() {
        let Some(ch) = changes.get(&p.name) else {
            kept += 1;
            continue;
        };
        let mut r = span(s, p)?;
        if let Some(replacement) = ch {
            kept += 1;
            edits.push(Edit::new(r, replacement))
        } else {
            if r.start > 0 && blank(s, line_start(s, r.start - 1)) && blank(s, r.end) {
                r.end = line_end(s, r.end)
            }
            edits.push(Edit::new(r, ""))
        }
    }
    if !insert.is_empty() {
        let first = map
            .pairs()
            .first()
            .ok_or("cannot insert into an empty mapping")?;
        let pos = span(s, first)?.start;
        let indent = " ".repeat(first.key.range.start - pos);
        let pairs = insert
            .iter()
            .map(|p| format!("{indent}{p}{}", eol(s)))
            .collect::<String>();
        edits.push(Edit::insert(pos, pairs));
    }
    if kept == 0 {
        let parent = parent.ok_or("cannot leave an empty mapping without a parent key")?;
        edits.push(Edit::insert(colon(s, parent)?, " {}"));
    }
    Ok(())
}
pub fn quoted_like(node: &Node, value: &str) -> String {
    use saphyr_parser::ScalarStyle::*;
    match node.kind {
        Kind::Scalar(SingleQuoted) => format!("'{value}'"),
        Kind::Scalar(DoubleQuoted) => format!("\"{value}\""),
        _ => value.to_owned(),
    }
}
pub fn header(file: &File, edits: &mut Edits, notes: &mut Notes) {
    if file.version() != SEPTEMBER_VERSION
        && let Some(value) = file.root().get("opentp")
        && matches!(value.kind, Kind::Scalar(_))
    {
        edits.push(Edit::new(
            value.range.clone(),
            quoted_like(value, SEPTEMBER_VERSION),
        ));
        notes.note(format!("opentp: {} -> {SEPTEMBER_VERSION}", file.version()))
    }
}
pub fn render_block(data: &Value, indent: usize, eol: &str) -> String {
    reindent(&yaml::stringify(data), 0, indent).replace('\n', eol)
}
pub fn flow(v: &Value) -> String {
    match v {
        Value::Object(m) if !m.is_empty() => format!(
            "{{ {} }}",
            entries(v)
                .map(|(k, data)| format!("{}: {}", yaml::quote(k, true), flow(data)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Array(a) if !a.is_empty() => {
            format!("[ {} ]", a.iter().map(flow).collect::<Vec<_>>().join(", "))
        }
        Value::String(s) if s.contains([',', '[', ']', '{', '}']) => edit::quote(s),
        Value::String(s) => yaml::quote(s, false),
        _ => yaml::format_scalar(v, 0, 0),
    }
}
