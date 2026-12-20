use crate::model::{array, numbers::literal, text};
use serde_json::Value;
use std::fmt::Write;

fn clean(value: &str) -> String {
    value
        .chars()
        .flat_map(|c| {
            if c.is_control() {
                c.escape_default().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}
fn shell_arg(v: &str) -> String {
    if !v.starts_with('-')
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || ":_./-".contains(c))
    {
        return v.into();
    }
    format!("'{}'", v.replace('\'', "'\\''"))
}
fn location(source: &Value) -> String {
    format!("{} {}", text(&source["file"]), literal(&source["segments"]))
}
fn plural(n: &Value, noun: &str) -> String {
    crate::diagnostics::count(n.as_u64().unwrap_or_default() as usize, noun)
}

fn words(id: &str) -> String {
    id.chars().fold(String::new(), |mut result, ch| {
        if ch.is_ascii_uppercase() {
            result.push(' ');
        }
        result.push(ch.to_ascii_lowercase());
        result
    })
}

fn describe(change: &Value) -> String {
    let details = &change["details"];
    let mut result = words(text(&change["kind"]));
    for label in [
        "typeId", "field", "segments", "keyword", "check", "target", "version",
    ] {
        if let Some(value) = details.get(label) {
            let _ = write!(result, "  {label} {}", literal(value));
        }
    }
    if details["redacted"] == true {
        result.push_str("  [redacted]");
    } else {
        for (k, label) in [("before", "from"), ("after", "to")] {
            if let Some(v) = details.get(k) {
                let value = literal(v);
                if value.chars().count() > 160 {
                    let _ = write!(
                        result,
                        "  {label} {}... (see --json)",
                        value.chars().take(157).collect::<String>()
                    );
                } else {
                    let _ = write!(result, "  {label} {value}");
                }
            }
        }
    }
    result
}

fn affected(out: &mut String, impact: &[Value]) {
    let rows = impact.chunk_by(|a, b| a["key"] == b["key"] && a["target"] == b["target"]);
    let mut shown = 0;
    for group in rows.take(8) {
        let header = &group[0];
        let _ = write!(
            out,
            "  {}  {}",
            text(&header["key"]),
            text(&header["target"])
        );
        for (i, item) in group.iter().enumerate() {
            if let Some(version) = item.get("version") {
                out.push_str(if i == 0 { "  " } else { ", " });
                if version.is_null() {
                    out.push_str("unversioned");
                } else {
                    out.push_str(&literal(version));
                }
                if item["current"] == true {
                    out.push_str(" current");
                }
                if item["deprecated"] == true {
                    out.push_str(" deprecated");
                }
            }
        }
        shown += group.len();
        out.push('\n');
    }
    if shown < impact.len() {
        let _ = writeln!(out, "  {} more affected (see --json)", impact.len() - shown);
    }
}

fn overlaps(out: &mut String, list: &[Value]) {
    let groups = list.chunk_by(|a, b| {
        a["keys"] == b["keys"] && a["relation"]["target"] == b["relation"]["target"]
    });
    for rows in groups {
        let row = &rows[0];
        let (left, right) = (text(&row["keys"][0]), text(&row["keys"][1]));
        let target = text(&row["relation"]["target"]);
        let count = plural(&Value::from(rows.len()), "version pair");
        let _ = writeln!(out, "\nOverlap  {left} + {right}  {target}  {count}");
        for entry in rows.iter().take(6) {
            let _ = writeln!(
                out,
                "  {}  {}",
                literal(&entry["relation"]["versions"]),
                words(text(&entry["reason"]))
            );
        }
        if rows.len() > 6 {
            let _ = writeln!(out, "  {} more version pairs (see --json)", rows.len() - 6);
        }
        if let Some(e) = rows.iter().find(|e| e["relation"]["replayable"] == true) {
            let _ = writeln!(
                out,
                "  Recognition example  {}",
                literal(&e["relation"]["example"])
            );
        }
        let _ = writeln!(
            out,
            "  Inspect  opentp overlap --target={} --event={}",
            shell_arg(target),
            shell_arg(left)
        );
    }
}

pub(super) fn render(data: &Value, markdown: bool) -> String {
    let summary = &data["summary"];
    let mut out = String::new();
    if let Some(hash) = data["base"]["commit"].as_str() {
        let _ = writeln!(out, "Base {hash}");
    }
    let _ = writeln!(
        out,
        "{}, {} breaking, {} for review, {}, {}",
        plural(&summary["changes"], "change"),
        summary["breaking"],
        summary["review"],
        plural(&summary["affectedEvents"], "affected event"),
        plural(&summary["affectedShapes"], "affected payload")
    );
    let _ = writeln!(
        out,
        "{}, {}, {}",
        plural(&summary["newKeyPairs"], "new event pair"),
        plural(&summary["newVersionPairs"], "new version pair"),
        plural(&summary["changedIntersections"], "changed intersection")
    );
    for c in array(&data["changes"]) {
        let _ = writeln!(
            out,
            "\n{}  {}  ({} affected)",
            text(&c["category"]).to_uppercase(),
            describe(c),
            c["impactCount"]
        );
        let before = &c["beforeSource"];
        let after = &c["afterSource"];
        if before == after && !before.is_null() {
            let _ = writeln!(out, "  Source  {}", location(before));
        } else {
            for (k, src) in [("Before", before), ("After", after)] {
                if !src.is_null() {
                    let _ = writeln!(out, "  {k}  {}", location(src));
                }
            }
        }
        affected(&mut out, array(&c["affected"]));
    }
    overlaps(&mut out, array(&data["newOverlaps"]));
    overlaps(&mut out, array(&data["changedIntersections"]));
    if !array(&data["failedPolicies"]).is_empty() {
        let _ = writeln!(out, "\nFailed policies  {}", data["failedPolicies"]);
    }
    // Keep untrusted plan content inside an indented code block. Unlike
    // fences, there is no closing delimiter a name or value can inject.
    let mut result = String::new();
    if markdown {
        result.push_str("## OpenTrackPlan diff\n\n");
    }
    for line in out.split_terminator('\n') {
        if markdown {
            result.push_str("    ");
        }
        result.push_str(&clean(line.trim_end()));
        result.push('\n');
    }
    result
}
