//! Merge migrated key generation and webhook bindings into the tool settings.
use super::{
    cli_range,
    config::Keygen,
    edit::{
        self, block, column, comments, contains_alias, end_line, eol_at, error, mapping,
        quoted_like, reindent, render_block, slice, span, terminated,
    },
    report::{Finding, Notes},
    scan::File,
    webhooks::{Binding, KEYS},
};
use crate::{
    SEPTEMBER_VERSION, VERSION,
    parser::{
        self, Kind,
        edit::{Edit, apply, eol, line_start},
    },
};
use node_semver::{Range, Version};
use saphyr_parser::ScalarStyle;

const MODELINE: &str =
    "# yaml-language-server: $schema=https://opentp.dev/schemas/cli/opentp.cli.schema.json";

// Earlier 0.12 releases only understand the September profile.
pub(super) const NOVEMBER_RANGE: &str = ">=0.12.2 <0.13";

pub(super) fn pin_warning(file: &File) -> Option<Finding> {
    let pin = file.data()["cli"].as_str()?;
    let range = Range::parse(pin.trim()).ok()?;
    let first = Range::parse(NOVEMBER_RANGE)
        .expect("valid November range")
        .min_version()?;
    // Incompatible pins already block the upgrade in verify::verify.
    if !range.satisfies(&Version::parse(VERSION).ok()?) || range.min_version()? >= first {
        return None;
    }
    Some(file.error(
        "cli",
        format!(
            "The existing range '{pin}' allows CLI versions older than {first} that cannot read {}. \
             The range was preserved. Review the plan and application pins, for example '{NOVEMBER_RANGE}'.",
            crate::SPEC_VERSION
        ),
    ))
}

fn copied(binding: &Binding, column_to: usize, newline: &str) -> Option<String> {
    let node = &binding.pair.value;
    if contains_alias(node) {
        return None;
    }
    let s = &binding.file.source;
    if node.flow || !mapping(node) {
        return (!binding.normalized).then(|| format!("webhook: {}{newline}", node.source(s)));
    }
    let mut edits = vec![];
    if binding.normalized {
        for p in node.pairs() {
            if !KEYS.contains(&p.name.as_str()) {
                edits.push(Edit::new(span(s, p).ok()?, ""));
            } else if p.name == "method" {
                if !matches!(
                    p.value.kind,
                    Kind::Scalar(
                        ScalarStyle::Plain | ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted
                    )
                ) {
                    return None;
                }
                edits.push(Edit::new(
                    p.value.range.clone(),
                    quoted_like(&p.value, binding.config["method"].as_str()?),
                ));
            }
        }
    }
    let start = node.range.start;
    let r = comments(s, line_start(s, start))..end_line(s, node.range.end);
    let text = slice(s, r, &edits).ok()?.replace("\r\n", "\n");
    if binding.normalized && parser::parse(&text).ok()?.value != binding.config {
        return None;
    }
    let block = terminated(
        &reindent(&text, column(s, start), column_to).replace('\n', newline),
        newline,
    );
    Some(format!("webhook:{newline}{block}"))
}
fn lines(bindings: &[Binding], col: usize, step: usize, newline: &str) -> String {
    let pad = " ".repeat(col);
    let indent = " ".repeat(col + step);
    bindings
        .iter()
        .map(|b| {
            let to = col + 2 * step;
            let source = copied(b, to, newline).unwrap_or_else(|| {
                format!("webhook:{newline}{}", render_block(&b.config, to, newline))
            });
            format!("{pad}{}:{newline}{indent}{source}", b.id)
        })
        .collect()
}
fn section(keygen: &Keygen, newline: &str) -> String {
    if keygen.block {
        format!(
            "keygen:{newline}{}",
            terminated(
                &keygen.text.replace("\r\n", "\n").replace('\n', newline),
                newline
            )
        )
    } else {
        format!("keygen: {}{newline}", keygen.text)
    }
}
pub fn build(
    existing: Option<&File>,
    keygen: Option<&Keygen>,
    bindings: &[Binding],
    november: bool,
) -> Result<Option<(String, Notes)>, Finding> {
    let mut notes = Notes::default();
    let names = || {
        format!(
            "webhook bindings: {}",
            bindings
                .iter()
                .map(|b| b.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let checks = |nl: &str| format!("checks:{nl}  bindings:{nl}{}", lines(bindings, 4, 2, nl));
    let Some(file) = existing else {
        if keygen.is_none() && bindings.is_empty() {
            return Ok(None);
        }
        let mut text = format!(
            "{MODELINE}\nopentp: {SEPTEMBER_VERSION}\ncli: \"{}\"\n",
            if november {
                NOVEMBER_RANGE.to_owned()
            } else {
                cli_range(VERSION)
            }
        );
        if let Some(keygen) = keygen {
            text.push('\n');
            text.push_str(&section(keygen, "\n"));
            notes.note("keygen from opentp.yaml");
        }
        if !bindings.is_empty() {
            text.push('\n');
            text.push_str(&checks("\n"));
            notes.note(names());
        }
        return Ok(Some((text, notes)));
    };
    let s = &file.source;
    let newline = eol(s);
    let mut edits = vec![];
    if !file.data().is_object() {
        return Err(file.error("", "Expected a mapping with 'opentp'"));
    }
    edit::header(file, &mut edits, &mut notes);
    let mut append = String::new();
    if let Some(keygen) = keygen {
        if let Some(old) = file.data().get("keygen") {
            if old != &keygen.data {
                return Err(file.error("keygen","This file already has a keygen that differs from spec.events.x-opentp.keygen in opentp.yaml: keep one (remove the other) and run opentp migrate again"));
            }
        } else {
            append.push_str(&section(keygen, newline));
            notes.note("keygen from opentp.yaml");
        }
    }
    if !bindings.is_empty() {
        notes.note(names());
        if let Some(node) = file.root().get("checks") {
            let fields = block(file, "checks", Some(node))?.pairs();
            let col = column(s, fields[0].key.range.start);
            let (at, pairs, text) = if let Some(map) = node.get("bindings") {
                let pairs = block(file, "checks.bindings", Some(map))?.pairs();
                let inner = column(s, pairs[0].key.range.start);
                (
                    "checks.bindings",
                    pairs,
                    lines(bindings, inner, inner.saturating_sub(col).max(2), newline),
                )
            } else {
                let step = col.max(2);
                (
                    "checks",
                    fields,
                    format!(
                        "{}bindings:{newline}{}",
                        " ".repeat(col),
                        lines(bindings, col + step, step, newline)
                    ),
                )
            };
            let pos = span(s, pairs.last().unwrap())
                .map_err(|e| error(file, at, e))?
                .end;
            edits.push(Edit::insert(
                pos,
                format!("{}{text}", eol_at(s, pos, newline)),
            ));
        } else {
            append.push_str(&checks(newline))
        }
    }
    if edits.is_empty() && append.is_empty() {
        return Ok(None);
    }
    let mut text = apply(s, &edits).map_err(|e| Finding::internal(&file.rel, e))?;
    if !append.is_empty() {
        let blank = text.ends_with('\n')
            && text[..text.len() - 1]
                .rsplit_once('\n')
                .is_some_and(|(_, s)| s.trim().is_empty());
        if !text.is_empty() && !text.ends_with('\n') {
            text.push_str(newline)
        }
        if !text.trim().is_empty() && !blank {
            text.push_str(newline)
        }
        text.push_str(&append);
    }
    Ok(Some((text, notes)))
}
