//! Edit syntax nodes only in schema positions. Literal business keys, examples,
//! names, descriptions and extension payloads never become type references.
use super::{DEC, File, Finding};
use crate::{
    migrate::edit,
    model::entries,
    parser::{
        self, Kind, Node,
        edit::{Edit, apply, eol, line_end, line_start},
    },
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

fn sites(v: &Value, p: &mut Vec<String>, result: &mut Vec<Vec<String>>, role: &str) {
    if role == "field" && v["dict"].is_string() {
        result.push(p.clone())
    }
    for (name, child) in entries(v) {
        let next = match (role, name.as_str()) {
            ("root", "spec") => "spec",
            ("root", "event") => "event",
            ("spec", "events") => "events",
            ("spec", "targets") => "targets",
            ("targets", _) => "base",
            ("events", "pii") => "pii",
            ("pii", "kind" | "masker") => "field",
            ("pii" | "base" | "version", "schema") => "fields",
            ("events", "taxonomy") | ("field", "fragments") => "fields",
            ("field", "items") | ("fields", _) => "field",
            ("events", "payload") => "base",
            ("event", "payload") => payload_role(child),
            ("map", _) => payload_role(child),
            ("versions", _) if child.is_object() => "version",
            _ => continue,
        };
        p.push(name.clone());
        sites(child, p, result, next);
        p.pop();
    }
}
fn payload_role(v: &Value) -> &'static str {
    if v["schema"].is_object() {
        "version"
    } else if v["current"].is_string() {
        "versions"
    } else {
        "map"
    }
}

fn convert_site(src: &str, node: &Node, edits: &mut Vec<Edit>) -> Result<(), String> {
    let d = node
        .pair("dict")
        .ok_or("Cannot locate dictionary reference")?;
    if let Some(ty) = node.pair("type") {
        edits.push(Edit::new(ty.value.range.clone(), d.value.source(src)));
        if node.flow {
            // Remove only the pair and one adjacent comma. Retain the rest of
            // the flow mapping, including spacing and any trailing comments.
            let pairs = node.pairs();
            let at = pairs.iter().position(|p| p.name == "dict").unwrap();
            let mut r = edit::pair_range(d);
            if at > 0 {
                let end = edit::pair_range(&pairs[at - 1]).end;
                let gap = &src[end..r.start];
                if gap.trim() != "," {
                    return Err("Move the comment between type and dict outside this flow pair before migrating".into());
                }
                r.start = end;
            } else {
                let end = pairs[1].key.range.start;
                if src[r.end..end].trim() != "," {
                    return Err("Review the flow mapping before migrating".into());
                }
                r.end = end;
            }
            edits.push(Edit::new(r, ""));
        } else {
            let range = edit::span(src, d)?;
            let tail = &src[d.value.range.end..range.end];
            let replacement = if tail.trim_start().starts_with('#') {
                format!(
                    "{}{}",
                    &src[range.start..d.key.range.start],
                    tail.trim_start()
                )
            } else {
                String::new()
            };
            edits.push(Edit::new(range, replacement));
        }
    } else {
        edits.push(Edit::new(
            d.key.range.clone(),
            edit::quoted_like(&d.key, "type"),
        ))
    }
    Ok(())
}

fn flatten(
    file: &File,
    expected: &mut Value,
    edits: &mut Vec<Edit>,
    parent: Option<&String>,
) -> Result<(), String> {
    let wrapper = file
        .root()
        .pair("dict")
        .ok_or("Expected a dictionary file")?;
    let body = &wrapper.value;
    if body.anchor != 0 || !matches!(body.kind, Kind::Map(_)) {
        return Err("Use an independent mapping for the dictionary definition".into());
    }
    let mut keys = expected
        .as_object_mut()
        .unwrap()
        .shift_remove("dict")
        .ok_or("Missing dict")?;
    let data = keys.as_object_mut().ok_or("Expected dict mapping")?;
    let values = data.shift_remove("values").ok_or("Missing values")?;
    data.insert("enum".into(), values);
    if let Some(id) = parent {
        data.insert("type".into(), json!(id));
    }
    for (name, v) in data {
        if expected.get(name).is_some() {
            return Err(format!(
                "Conflicting extension '{name}' in dictionary and file"
            ));
        }
        expected[name] = v.clone();
    }
    let src = &file.source;
    let key = body.pair("values").ok_or("No dictionary values")?;
    let mut inside = vec![Edit::new(
        key.key.range.clone(),
        edit::quoted_like(&key.key, "enum"),
    )];
    if let Some(id) = parent {
        let ty = body.get("type").ok_or("Missing base type")?;
        inside.push(Edit::new(
            ty.range.clone(),
            serde_json::to_string(id).unwrap(),
        ));
    }
    if body.flow {
        let pairs = body
            .pairs()
            .iter()
            .map(|p| edit::slice(src, edit::pair_range(p), &inside))
            .collect::<Result<Vec<_>, _>>()?;
        let sep = if file.root().flow { ", " } else { eol(src) };
        let before = &src[edit::pair_range(wrapper)];
        let replacement = pairs.join(sep);
        if before.matches('#').count() != replacement.matches('#').count() {
            return Err("Move comments out of the flow dictionary wrapper before migration".into());
        }
        edits.push(Edit::new(edit::pair_range(wrapper), replacement));
    } else {
        let range = edit::span(src, wrapper)?;
        let newline = line_end(src, wrapper.key.range.end);
        let header = &src[wrapper.key.range.end..newline];
        let comment = header.find('#').map(|i| &header[i..]).unwrap_or("");
        let start = body
            .pairs()
            .first()
            .ok_or("Empty dictionary")?
            .key
            .range
            .start;
        let indent = start - line_start(src, start);
        let content = edit::slice(src, newline..range.end, &inside)?;
        let body = edit::reindent(&content, indent, wrapper.key.range.start - range.start);
        edits.push(Edit::new(range, format!("{comment}{body}")));
    }
    Ok(())
}

fn modelines(file: &File, kind: &str, edits: &mut Vec<Edit>, warnings: &mut Vec<Finding>) {
    let mut start = 0;
    for line in file.source.split_inclusive('\n') {
        let c = line.trim_start_matches('\u{feff}').trim();
        if !c.is_empty() && !c.starts_with('#') {
            break;
        }
        if let Some((_, url)) = c.split_once("$schema=") {
            let mut known = false;
            for version in [super::super::JAN, super::super::SEP, super::super::NOV] {
                let name = match kind {
                    "config" => "opentp",
                    "type" => "dict",
                    "event" => "event",
                    _ => continue,
                };
                if url == format!("https://opentp.dev/schemas/{version}/{name}.schema.json") {
                    let from = start + line.find(url).unwrap();
                    let to = if kind == "type" { "type" } else { name };
                    edits.push(Edit::new(
                        from..from + url.len(),
                        format!("https://opentp.dev/schemas/{DEC}/{to}.schema.json"),
                    ));
                    known = true;
                }
            }
            if !known && url != "https://opentp.dev/schemas/cli/opentp.cli.schema.json" {
                warnings.push(file.error(
                    "",
                    "Custom or floating schema URL preserved. Review the editor modeline.",
                ));
            }
        }
        start += line.len();
    }
}

pub(super) fn convert(
    file: &File,
    kind: &str,
    conventional: bool,
    parent: Option<&String>,
    uses: &mut BTreeMap<String, Vec<Value>>,
    warnings: &mut Vec<Finding>,
) -> Result<String, Finding> {
    let fail = |e: String| file.error("", e);
    let src = &file.source;
    let root = file.root();
    let mut expected = file.data().clone();
    let version = root
        .get("opentp")
        .ok_or_else(|| file.error("opentp", "Missing version"))?;
    if version.anchor != 0 || !matches!(version.kind, Kind::Scalar(_)) {
        return Err(file.error("opentp", "Use a scalar header without aliases"));
    }
    let mut edits = vec![Edit::new(
        version.range.clone(),
        edit::quoted_like(version, DEC),
    )];
    expected["opentp"] = DEC.into();
    modelines(file, kind, &mut edits, warnings);
    if kind == "type" {
        flatten(file, &mut expected, &mut edits, parent).map_err(fail)?;
    } else if kind != "cli-config" {
        if kind == "config"
            && let Some(paths) = root.get("spec").and_then(|v| v.get("paths"))
            && let Some(role) = paths.pair("dictionaries")
        {
            edits.push(Edit::new(
                role.key.range.clone(),
                edit::quoted_like(&role.key, "types"),
            ));
            let p = &mut expected["spec"]["paths"];
            p["types"] = p
                .as_object_mut()
                .unwrap()
                .shift_remove("dictionaries")
                .unwrap();
            if conventional {
                let dir = role
                    .value
                    .get("root")
                    .ok_or_else(|| fail("Use a literal dictionary root".into()))?;
                edits.push(Edit::new(
                    dir.range.clone(),
                    edit::quoted_like(dir, "/types"),
                ));
                p["types"]["root"] = json!("/types")
            }
        }
        let mut fields = vec![];
        sites(&expected, &mut vec![], &mut fields, "root");
        let mut seen = HashSet::new();
        // Innermost pairs first. Aliases refer to one written definition.
        fields.sort_by_key(|p| std::cmp::Reverse(p.len()));
        for steps in fields {
            let mut node = root;
            let mut val = &mut expected;
            for part in &steps {
                node = edit::resolve(root, node).get(part).ok_or_else(|| {
                    file.error(
                        &steps.join("."),
                        "Cannot safely locate a dictionary reference through an alias",
                    )
                })?;
                val = &mut val[part];
            }
            let node = edit::resolve(root, node);
            let name = val.as_object_mut().unwrap().shift_remove("dict").unwrap();
            uses.entry(name.as_str().unwrap().to_owned())
                .or_default()
                .push(json!({"file":file.rel,"segments":steps}));
            val["type"] = name;
            if seen.insert(node.range.start) {
                convert_site(src, node, &mut edits).map_err(fail)?
            }
        }
    }
    let output = apply(src, &edits).map_err(fail)?;
    let document = parser::parse(&output).map_err(fail)?;
    if document.value != expected {
        return Err(fail("An edit would change another value. Check anchors, extensions and shared aliases before retrying.".into()));
    }
    Ok(output)
}
