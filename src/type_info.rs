//! Small, read-only views shared by MCP and the local reference.
//! Keep large domains in the registry until the caller requests a page.
use crate::{
    config::plan::Plan,
    inspection::protected,
    model::{array, entries, numbers::encode, text},
    resolver::{
        Shape,
        types::{Definition, builtin, label},
    },
    snapshot::Snapshot,
    validation::draft,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Ord, PartialOrd, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Usage {
    file: String,
    segments: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    type_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    inherited: bool,
}
pub(crate) struct Index {
    uses: BTreeMap<String, Vec<Usage>>,
}

pub(crate) fn children<'a>(
    f: &'a Value,
    path: &mut Vec<String>,
    visit: &mut impl FnMut(&'a Value, &[String]),
) {
    visit(f, path);
    if let Some(item) = f.get("items") {
        path.push("items".into());
        children(item, path, visit);
        path.pop();
    }
    for k in ["properties", "fragments"] {
        if let Some(fields) = f.get(k) {
            path.push(k.into());
            for (name, def) in entries(fields) {
                path.push(name.clone());
                children(def, path, visit);
                path.pop();
            }
            path.pop();
        }
    }
}

impl Index {
    fn build(p: &Plan) -> Self {
        let mut uses = BTreeMap::<String, Vec<Usage>>::new();
        let files = p
            .view()
            .types()
            .map(|(id, d)| (d.file.as_str(), id))
            .collect::<BTreeMap<_, _>>();
        for (id, locations) in &p.types.consumers {
            for at in locations {
                uses.entry(id.clone()).or_default().push(Usage {
                    file: if at.file == "opentp.yaml" && p.root_yml {
                        "opentp.yml".into()
                    } else {
                        at.file.clone()
                    },
                    segments: at.segments.clone(),
                    type_id: files.get(at.file.as_str()).map(|s| s.to_string()),
                    key: None,
                    inherited: false,
                });
            }
        }
        // A use inherited through an alias, a parent type, multiple versions
        // or targets must be discoverable without repeating identical rows.
        for e in &p.events {
            let mut rows = BTreeSet::new();
            let file = draft::project_file(p, &e.path);
            let mut collect = |f: &Value, path: &[String]| {
                let Some(id) = f["typeId"].as_str() else {
                    return;
                };
                for name in std::iter::once(id)
                    .chain(array(&f["typeParents"]).iter().filter_map(Value::as_str))
                {
                    rows.insert((
                        name.to_owned(),
                        Usage {
                            file: file.clone(),
                            segments: path.to_vec(),
                            key: Some(e.key.clone()),
                            type_id: None,
                            inherited: name != id || path.len() > 2,
                        },
                    ));
                }
            };
            for (name, def) in entries(p.defs()) {
                if e.taxonomy.get(name).is_some() {
                    collect(def, &["taxonomy".into(), name.clone()]);
                }
            }
            for t in e.resolved(&p.config, &p.dicts).targets.values() {
                for v in t.versions.values() {
                    for (n, item) in Shape::new(p, t, v).fields {
                        children(
                            &item.field,
                            &mut vec!["payload".into(), n.to_owned()],
                            &mut collect,
                        );
                    }
                }
            }
            for (id, row) in rows {
                uses.entry(id).or_default().push(row);
            }
        }
        Self { uses }
    }
}
impl Snapshot {
    fn type_index(&self) -> &Index {
        self.type_index.get_or_init(|| Index::build(&self.plan))
    }
}

/// Preserve nominal references and visible constraints, without duplicating
/// type domains or exposing private resolver keywords or extension data.
pub(crate) fn compact(p: &Plan, def: &Value) -> Value {
    clean(p, def, false, false)
}
fn clean(p: &Plan, f: &Value, shallow: bool, hide: bool) -> Value {
    let mut result = json!({});
    let sensitive = hide || f["pii"].is_object();
    for (k, v) in entries(f) {
        if k.starts_with("x-") || matches!(k.as_str(), "typeLimits" | "typeParents" | "titleFrom") {
            continue;
        }
        match k.as_str() {
            "dict" => {
                if let Some(domain) = p.dicts.get(text(v)) {
                    result["enumCount"] = json!(domain.len());
                }
            }
            "pii" => result[k] = json!(true),
            "value" | "example" if sensitive || protected(f) => (),
            "enum" if shallow || sensitive || array(v).len() > 128 => {
                result["enumCount"] = json!(array(v).len())
            }
            "properties" | "fragments" if shallow => {
                result[format!("{k}Count")] = json!(entries(v).count());
            }
            "properties" | "fragments" => {
                result[k] = Value::Object(
                    entries(v)
                        .map(|(name, child)| (name.clone(), clean(p, child, false, sensitive)))
                        .collect(),
                );
            }
            "items" => result[k] = clean(p, v, false, sensitive),
            "checks" if sensitive => {
                result[k] = json!(entries(v).map(|(id, _)| id).collect::<Vec<_>>())
            }
            _ => result[k] = v.clone(),
        }
    }
    result
}
fn domain<'a>(p: &'a Plan, d: &'a Definition) -> Option<&'a [Value]> {
    d.field["dict"]
        .as_str()
        .and_then(|id| p.dicts.get(id))
        .map(Vec::as_slice)
}
fn member_key(d: &Definition) -> &'static str {
    if d.field["fragments"].is_object() {
        "fragments"
    } else {
        "properties"
    }
}
fn count(p: &Plan, d: &Definition) -> usize {
    domain(p, d).map_or_else(|| entries(&d.field[member_key(d)]).count(), <[Value]>::len)
}
pub(crate) fn summary(s: &Snapshot, id: &str, d: &Definition) -> Value {
    let mut row = json!({"id":id,"title":label(id,&d.field),"kind":d.field["type"],
        "memberCount":count(&s.plan,d),"useCount":s.type_index().uses.get(id).map_or(0,Vec::len)});
    if let Some(parent) = d.source["type"].as_str().filter(|t| !builtin(t)) {
        row["parent"] = json!(parent);
    }
    row
}
pub(crate) fn list(s: &Snapshot, args: &Value) -> Result<Value, String> {
    let query = text(&args["query"]).to_lowercase();
    let mut rows = s
        .plan
        .view()
        .types()
        .filter(|(id, d)| {
            query.is_empty()
                || [
                    *id,
                    label(id, &d.field),
                    text(&d.field["type"]),
                    text(&d.source["type"]),
                ]
                .iter()
                .any(|v| v.to_lowercase().contains(&query))
        })
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|row| row.0);
    page(
        s,
        args,
        "list_types",
        json!({}),
        "types",
        rows.len(),
        rows.into_iter().map(|(id, d)| summary(s, id, d)),
    )
}

pub(crate) fn detail(s: &Snapshot, args: &Value) -> Result<Value, String> {
    let id = text(&args["id"]);
    let p = &s.plan;
    let d = p
        .types
        .declarations
        .get(id)
        .ok_or_else(|| format!("Unknown type '{id}'. Use list_types to find a declared ID."))?;
    let mut row = summary(s, id, d);
    row["file"] = json!(d.file);
    // A refinement can supply only an example and inherit its PII marker
    // from a base type. Apply the effective protection to both projections.
    row["declaration"] = clean(p, &d.source, true, protected(&d.field));
    row["effective"] = clean(p, &d.field, true, false);
    match args
        .get("section")
        .and_then(Value::as_str)
        .unwrap_or("members")
    {
        "uses" => {
            let uses = s
                .type_index()
                .uses
                .get(id)
                .map(Vec::as_slice)
                .unwrap_or_default();
            page(
                s,
                args,
                "get_type",
                row,
                "uses",
                uses.len(),
                uses.iter().map(|u| json!(u)),
            )
        }
        "members" => {
            if let Some(values) = domain(p, d) {
                row["memberKind"] = json!("enum");
                page(
                    s,
                    args,
                    "get_type",
                    row,
                    "members",
                    values.len(),
                    values.iter().cloned(),
                )
            } else {
                let k = member_key(d);
                row["memberKind"] = json!(k);
                let members = entries(&d.field[k]).map(|(name, f)| {
                    let mut member = json!({"name":name,"effective":compact(p,f)});
                    if let Some(raw) = d.source[k].get(name) {
                        member["declaration"] = clean(p, raw, false, protected(f));
                    } else {
                        member["inherited"] = true.into();
                    }
                    member
                });
                page(s, args, "get_type", row, "members", count(p, d), members)
            }
        }
        _ => Err("Invalid section. Choose members or uses.".into()),
    }
}

// Both the MCP text and structured content share the same response budget.
// Budget escaped text too, including a cursor and room for the envelope.
fn page(
    s: &Snapshot,
    args: &Value,
    tool: &str,
    mut out: Value,
    key: &str,
    total: usize,
    rows: impl Iterator<Item = Value>,
) -> Result<Value, String> {
    const MAX: usize = crate::mcp::MAX_BYTES - 2048;
    let limit = args
        .get("limit")
        .map_or(Some(100), Value::as_u64)
        .filter(|n| (1..=5000).contains(n))
        .ok_or("limit must be from 1 to 5000")? as usize;
    let cursor = |offset: usize| {
        let mut hash = crate::revision::Identity::default();
        for part in [
            "opentp-type-page-v1",
            &s.revision,
            tool,
            key,
            text(&args["id"]),
            text(&args["query"]),
        ] {
            hash.add(part)
        }
        for part in [s.generation, limit as u64, offset as u64] {
            hash.add(part.to_le_bytes())
        }
        format!("{offset:x}.{}", hash.finish())
    };
    let start=match args.get("cursor") {
        None=>0,
        Some(c)=>text(c).split_once('.').and_then(|(i,_)|usize::from_str_radix(i,16).ok())
            .filter(|&n|n>0 && n<total && cursor(n)==text(c))
            .ok_or("Invalid or stale type cursor. Restart from the first page with the same arguments.")?,
    };
    out["count"] = json!(total);
    let cost = |v: &Value| encode(v, false).len() + json!(encode(v, true)).to_string().len();
    let mut budget = MAX
        .checked_sub(cost(&out))
        .ok_or("Type metadata exceeds the response limit. Inspect the source file locally.")?;
    let mut items = Vec::new();
    for row in rows.skip(start).take(limit) {
        let size = cost(&row) + 8 + 2 * encode(&row, true).lines().count();
        if size > budget {
            break;
        }
        budget -= size;
        items.push(row);
    }
    let end = start + items.len();
    if end == start && start < total {
        return Err(
            "A single type entry exceeds the response limit. Inspect the source file locally."
                .into(),
        );
    }
    out[key] = Value::Array(items);
    if end < total {
        out["nextCursor"] = json!(cursor(end));
        out["truncated"] = true.into();
    }
    if cost(&out) > crate::mcp::MAX_BYTES - 512 {
        return Err("Type page exceeds the response limit. Retry with a smaller limit.".into());
    }
    Ok(out)
}
