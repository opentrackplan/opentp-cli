//! Split the previous base schema into common fields and a catalog. Move the
//! original text of each base field together with its leading comments.
use super::{
    analysis::{self, Analysis, COMMON},
    definitions::{Definition, Target},
    edit::{
        self, Changes, block, colon, column, comments, contains_alias, end_line, eol_at, error,
        flow, mapping, pair_range, reindent, render_block, slice, span, take, terminated,
    },
    report::{Finding, Findings, Notes},
    scan::File,
    webhooks::Webhooks,
};
use crate::{
    parser::{
        Kind, Node, Pair,
        edit::{Edit, eol, line_end, line_start},
        yaml,
    },
    resolver::layers::CATALOG,
};
use serde_json::Value;

pub struct Keygen {
    pub text: String,
    pub block: bool,
    pub data: Value,
}
pub struct Config {
    pub text: String,
    pub notes: Notes,
    pub keygen: Option<Keygen>,
    pub moved: usize,
}
struct Piece<'a> {
    name: &'a str,
    text: String,
    column: Option<usize>,
}
fn fields(node: Option<&Node>) -> impl Iterator<Item = &Pair> {
    node.into_iter()
        .flat_map(Node::pairs)
        .filter(|p| mapping(&p.value))
}

fn plain(target: &mut Target, pair: &Pair, data: &Value, at: &str) {
    target.definition(Definition {
        pair,
        data,
        at,
        effective: None,
        fixed: false,
        insert: &[],
    })
}
fn other_fields(target: &mut Target, events: &Node, data: &Value) {
    for pair in fields(events.get("taxonomy")) {
        let at = format!("spec.events.taxonomy.{}", pair.name);
        let d = &data["taxonomy"][&pair.name];
        for sub in fields(pair.value.get("fragments")) {
            plain(
                target,
                sub,
                &d["fragments"][&sub.name],
                &format!("{at}.fragments.{}", sub.name),
            )
        }
        plain(target, pair, d, &at)
    }
    if let Some(pii) = events.get("pii") {
        for name in ["kind", "masker"] {
            if let Some(pair) = pii.pair(name) {
                plain(
                    target,
                    pair,
                    &data["pii"][name],
                    &format!("spec.events.pii.{name}"),
                )
            }
        }
        for pair in fields(pii.get("schema")) {
            plain(
                target,
                pair,
                &data["pii"]["schema"][&pair.name],
                &format!("spec.events.pii.schema.{}", pair.name),
            )
        }
    }
}

fn base(
    target: &mut Target,
    analysis: &Analysis,
    map: Option<&Node>,
    data: &Value,
    prefix: &str,
    selector: Option<&str>,
) {
    for pair in fields(map) {
        let name = &pair.name;
        let site = format!("{prefix}.{name}");
        let d = &data[name];
        let effective = analysis
            .view
            .effective_type(d, name, selector, target.file.data());
        let insert = analysis
            .types
            .get(&site)
            .map(Vec::as_slice)
            .unwrap_or_default();
        target.definition(Definition {
            pair,
            data: d,
            at: &analysis::moved(&site),
            effective: Some(effective),
            fixed: analysis.fixed.get(&site) == Some(&true),
            insert,
        });
        if !insert.is_empty() {
            target.notes.count("added a type to a base field")
        }
    }
}

fn check_alias(file: &File, node: &Node) -> Result<(), Finding> {
    if matches!(node.kind, Kind::Alias(_)) {
        return Err(file.error(CATALOG,format!("An alias ({}): 2026-09 turns {CATALOG} into the catalog and moves its fields to spec.targets.all.schema, which an alias cannot express. Expand the alias (write the fields in its place) and run opentp migrate again",node.source(&file.source))));
    }
    if let Some(name) = edit::anchor(&file.source, node) {
        let mut places = vec![];
        edit::walk(file.root(), "", &mut |n, path| {
            if matches!(n.kind,Kind::Alias(id) if id==node.anchor) {
                places.push(path.to_owned())
            }
        });
        let used = if places.is_empty() {
            String::new()
        } else {
            format!(
                " (used by the {} at {})",
                if places.len() == 1 {
                    "alias"
                } else {
                    "aliases"
                },
                places.join(", ")
            )
        };
        return Err(file.error(CATALOG,format!("Has the anchor &{name}{used}: 2026-09 turns {CATALOG} into the catalog and moves its fields to spec.targets.all.schema, so the anchor cannot stay. Remove the anchor, write the fields in place of every alias to it, and run opentp migrate again")));
    }
    Ok(())
}

pub fn migrate(
    file: &File,
    analysis: &Analysis,
    hooks: &Webhooks,
    findings: &mut Findings,
) -> Result<Config, Finding> {
    let s = &file.source;
    let root = file.root();
    let mut target = Target::new(file, hooks, findings);
    let spec = block(file, "spec", root.get("spec"))?;
    let events_pair = spec
        .pair("events")
        .filter(|p| mapping(&p.value))
        .ok_or_else(|| {
            file.error(
                "spec.events",
                "Missing or not a mapping: fix spec.events and run opentp migrate again",
            )
        })?;
    let events = &events_pair.value;
    let step = column(s, spec.pairs()[0].key.range.start);
    let payload = events.get("payload").ok_or_else(|| {
        file.error(
            "spec.events.payload",
            "Missing: add spec.events.payload (with targets.all) and run opentp migrate again",
        )
    })?;
    if !mapping(payload) {
        return Err(file.error(
            "spec.events.payload",
            "Not a mapping with targets.all: fix spec.events.payload and run opentp migrate again",
        ));
    }
    let data = &file.data()["spec"]["events"];
    other_fields(&mut target, events, data);
    let old = payload.get("schema");
    if let Some(n) = old {
        check_alias(file, n)?
    }
    if payload.flow && (old.is_some_and(|n| !n.pairs().is_empty()) || !analysis.fields.is_empty()) {
        block(file, "spec.events.payload", Some(payload))?;
    }
    base(
        &mut target,
        analysis,
        old,
        &data["payload"]["schema"],
        CATALOG,
        None,
    );
    for pair in fields(spec.get("targets")) {
        let id = &pair.name;
        base(
            &mut target,
            analysis,
            pair.value.get("schema"),
            &file.data()["spec"]["targets"][id]["schema"],
            &format!("spec.targets.{id}.schema"),
            Some(id),
        );
    }
    let keygen =
        move_keygen(&mut target, events).map_err(|e| error(file, "spec.events.x-opentp", e))?;
    let pieces = replace_schema(&mut target, analysis, payload, step)?;
    if !analysis.fields.is_empty() {
        target.notes.note(format!(
            "catalog: {} fields in spec.events.payload.schema",
            analysis.fields.len()
        ));
    }
    let moved = if pieces.is_empty() {
        0
    } else {
        let n = insert_common(&mut target, spec, events_pair, pieces, step)?;
        target
            .notes
            .note(format!("moved {n} base fields to spec.targets.all.schema"));
        n
    };
    let (text, notes) = target.finish()?;
    Ok(Config {
        text,
        notes,
        keygen,
        moved,
    })
}
fn move_keygen(target: &mut Target, events: &Node) -> Result<Option<Keygen>, String> {
    let Some(pair) = events.pair("x-opentp") else {
        return Ok(None);
    };
    let file = target.file;
    let s = &file.source;
    let newline = eol(s);
    let alias = matches!(pair.value.kind, Kind::Alias(_));
    let ext = edit::resolve(file.root(), &pair.value);
    let mut others = false;
    for member in ext.pairs().iter().filter(|p| p.name != "keygen") {
        let path = format!("spec.events.x-opentp.{}", member.name);
        target.findings.manual(
            &file.rel,
            &path,
            format!("{path} has no 2026-09 equivalent: move or remove it, then remove x-opentp"),
        );
        others = true;
    }
    let keygen = ext.get("keygen").map(|node| {
        let data = file.data()["spec"]["events"]["x-opentp"]["keygen"].clone();
        let (block, text) = if alias || contains_alias(node) {
            if data.is_object() {
                (true, render_block(&data, 2, newline))
            } else {
                (false, flow(&data))
            }
        } else if mapping(node) && !node.flow {
            let start = node.range.start;
            let block = &s[comments(s, line_start(s, start))..end_line(s, node.range.end)];
            (
                true,
                terminated(&reindent(block, column(s, start), 2), newline),
            )
        } else {
            (false, node.source(s).to_owned())
        };
        target.notes.note("moved keygen to opentp.cli.yaml");
        Keygen { block, text, data }
    });
    if !others {
        edit::change(
            s,
            events,
            &Changes::from([("x-opentp".into(), None)]),
            &[],
            &mut target.edits,
            None,
        )?;
    } else if keygen.is_some() && !alias {
        edit::change(
            s,
            ext,
            &Changes::from([("keygen".into(), None)]),
            &[],
            &mut target.edits,
            Some(pair),
        )?;
    }
    Ok(keygen)
}
fn catalog(analysis: &Analysis, col: usize, newline: &str) -> String {
    let pad = " ".repeat(col);
    analysis
        .fields
        .iter()
        .map(|(name, field)| {
            format!(
                "{pad}{}: {}{newline}",
                yaml::quote(name, true),
                flow(&field.definition())
            )
        })
        .collect()
}
fn replace_schema<'a>(
    target: &mut Target,
    analysis: &Analysis,
    payload: &'a Node,
    step: usize,
) -> Result<Vec<Piece<'a>>, Finding> {
    let file = target.file;
    let s = &file.source;
    let newline = eol(s);
    let schema = payload.pair("schema");
    let mut pieces = vec![];
    if let Some(base) = schema.filter(|p| !p.value.pairs().is_empty() && !p.value.flow) {
        let pairs = base.value.pairs();
        let start = line_end(s, base.key.range.end);
        let col = column(s, pairs[0].key.range.start);
        let mut prev = start;
        for pair in pairs {
            let end = span(s, pair)
                .map_err(|e| error(file, &format!("{CATALOG}.{}", pair.name), e))?
                .end;
            let region = prev..end;
            let edits = take(&mut target.edits, &region);
            let text = slice(s, region, &edits).map_err(|e| error(file, CATALOG, e))?;
            pieces.push(Piece {
                name: &pair.name,
                text,
                column: Some(col),
            });
            prev = end;
        }
        let lines = catalog(analysis, col, newline);
        if lines.is_empty() {
            target.edits.push(Edit::insert(
                colon(s, base).map_err(|e| error(file, CATALOG, e))?,
                " {}",
            ))
        }
        target.edits.push(Edit::new(start..prev, lines));
    } else if let Some(base) = schema {
        for pair in base.value.pairs() {
            let range = pair_range(pair);
            let edits = take(&mut target.edits, &range);
            let text = slice(s, range, &edits).map_err(|e| error(file, CATALOG, e))?;
            pieces.push(Piece {
                name: &pair.name,
                text,
                column: None,
            });
        }
        let lines = catalog(analysis, column(s, base.key.range.start) + step, newline);
        if !lines.is_empty() || !pieces.is_empty() {
            let from = colon(s, base).map_err(|e| error(file, CATALOG, e))?;
            let text = if lines.is_empty() {
                " {}".into()
            } else {
                format!("{newline}{}", lines.trim_end_matches(newline))
            };
            target
                .edits
                .push(Edit::new(from..pair_range(base).end, text));
        }
    } else if !analysis.fields.is_empty() {
        let pairs = block(file, "spec.events.payload", Some(payload))?.pairs();
        let pos = span(s, pairs.last().unwrap())
            .map_err(|e| error(file, "spec.events.payload", e))?
            .end;
        let col = column(s, pairs[0].key.range.start);
        let lines = catalog(analysis, col + step, newline);
        target.edits.push(Edit::insert(
            pos,
            format!(
                "{}{}schema:{newline}{lines}",
                eol_at(s, pos, newline),
                " ".repeat(col)
            ),
        ));
    }
    Ok(pieces)
}
fn render(pieces: &[Piece], col: usize, newline: &str) -> String {
    let pad = " ".repeat(col);
    pieces
        .iter()
        .map(|p| match p.column {
            None => format!("{pad}{}{newline}", p.text),
            Some(from) => terminated(&reindent(&p.text, from, col), newline),
        })
        .collect()
}
fn insert_common(
    target: &mut Target,
    spec: &Node,
    events: &Pair,
    mut pieces: Vec<Piece>,
    step: usize,
) -> Result<usize, Finding> {
    let file = target.file;
    let s = &file.source;
    let newline = eol(s);
    // Descend as far as the existing block allows. The missing suffix is
    // inserted in one edit, so comments stay with their original siblings.
    let mut node = spec;
    let mut at = "spec".to_owned();
    let keys = ["targets", "all", "schema"];
    for (depth, key) in keys.iter().enumerate() {
        if let Some(child) = node.get(key) {
            at.push('.');
            at.push_str(key);
            node = block(file, &at, Some(child))?;
        } else {
            let before = if depth == 0 { events } else { &node.pairs()[0] };
            let start = before.key.range.start;
            if !s[line_start(s, start)..start].trim().is_empty() {
                block(file, &at, None)?;
            }
            let pos = comments(s, line_start(s, start));
            let mut col = column(s, start);
            let mut text = String::new();
            for label in &keys[depth..] {
                text.push_str(&format!("{}{label}:{newline}", " ".repeat(col)));
                col += step;
            }
            text.push_str(&render(&pieces, col, newline));
            if depth == 0 && pos > 0 && edit::blank(s, line_start(s, pos - 1)) {
                text.push_str(newline)
            }
            target.edits.push(Edit::insert(pos, text));
            return Ok(pieces.len());
        }
    }
    let spec = &file.data()["spec"];
    let old = &spec["events"]["payload"]["schema"];
    let existing = &spec["targets"]["all"]["schema"];
    pieces.retain(|p|{
        let name=p.name;
        let Some(value)=existing.get(name)else{return true};
        if value!=&old[name]{
            target.findings.manual(&file.rel,&format!("{COMMON}.{name}"),format!("'{name}' is defined in spec.events.payload.schema (2026-01 base) and in spec.targets.all.schema: the spec.targets.all definition was kept; merge the old one into it by hand"));
        }
        false
    });
    let pos = node.pairs()[0].key.range.start;
    if !pieces.is_empty() {
        target.edits.push(Edit::insert(
            line_start(s, pos),
            render(&pieces, column(s, pos), newline),
        ))
    }
    Ok(pieces.len())
}
