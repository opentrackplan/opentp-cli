//! YAML 1.2 input. Keep byte ranges only on edit paths, so ordinary validation can
//! discard the syntax tree after resolving aliases and recording merge keys.
use crate::model::{Object, display, numbers};
use saphyr_parser::{Event, Parser, ScalarStyle, Span, StrInput};
use serde_json::Value;
use std::collections::HashMap;
use std::ops::Range;

pub mod edit;
pub mod yaml;

#[derive(Debug, Clone)]
pub enum Kind {
    Map(Vec<Pair>),
    List(Vec<Node>),
    Scalar(ScalarStyle),
    Alias(usize),
}
#[derive(Debug, Clone)]
pub struct Pair {
    pub name: String,
    pub key: Node,
    pub value: Node,
}
#[derive(Debug, Clone)]
pub struct Node {
    pub kind: Kind,
    pub range: Range<usize>,
    pub prefix: usize,
    pub anchor: usize,
    pub flow: bool,
}
impl Node {
    pub fn pairs(&self) -> &[Pair] {
        match &self.kind {
            Kind::Map(p) => p,
            _ => &[],
        }
    }
    pub fn items(&self) -> &[Self] {
        match &self.kind {
            Kind::List(i) => i,
            _ => &[],
        }
    }
    pub fn pair(&self, name: &str) -> Option<&Pair> {
        self.pairs().iter().find(|p| p.name == name)
    }
    pub fn get(&self, name: &str) -> Option<&Self> {
        self.pair(name).map(|p| &p.value)
    }
    pub fn source<'a>(&self, text: &'a str) -> &'a str {
        &text[self.range.clone()]
    }
}

#[derive(Debug, Clone)]
pub struct Document {
    pub value: Value,
    pub merges: Vec<String>,
    pub root: Option<Node>,
}

pub fn parse(input: &str) -> Result<Document, String> {
    Reader::new(input, false).read()
}
pub fn source(input: &str) -> Result<Document, String> {
    Reader::new(input, true).read()
}

// JSON plan values have no representation for NaN or infinity. Do not
// silently validate an unquoted YAML number against a string definition.
fn non_finite(s: &str) -> bool {
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    (s.len() > 258 && radix_number(s).is_some_and(|n| !n.is_finite()))
        || matches!(unsigned, ".inf" | ".Inf" | ".INF")
        || matches!(s, ".nan" | ".NaN" | ".NAN")
        || ((s.len() > 308 || s.contains(['e', 'E']))
            && unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.')
            && s.parse::<f64>().is_ok_and(|n| !n.is_finite()))
}

fn radix_number(s: &str) -> Option<f64> {
    if let Some(hex) = s.strip_prefix("0x") {
        numbers::unsigned(hex, 16)
    } else {
        numbers::unsigned(s.strip_prefix("0o")?, 8)
    }
}

/// Core scalar resolution, without the YAML 1.1 yes/no, timestamps or octal
/// interpretation of decimal numbers with leading zeroes.
pub fn scalar(s: &str) -> Value {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => return Value::Null,
        "true" | "True" | "TRUE" => return true.into(),
        "false" | "False" | "FALSE" => return false.into(),
        _ => (),
    }
    if s.starts_with(['+', '-', '.']) || s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let n = radix_number(s).or_else(|| s.parse::<f64>().ok());
        if let Some(n) = n.filter(|n| n.is_finite()) {
            return numbers::number(n);
        }
    }
    s.into()
}

struct Reader<'a> {
    src: &'a str,
    stream: Parser<'a, StrInput<'a>>,
    keep: bool,
    offsets: Vec<usize>,
    path: String,
    merges: Vec<String>,
    anchors: HashMap<usize, (Value, usize)>,
    expanded: usize,
    precision_error: Option<String>,
    open_flow: Vec<char>,
}
impl<'a> Reader<'a> {
    fn new(src: &'a str, keep: bool) -> Self {
        let offsets = if keep && !src.is_ascii() {
            src.char_indices()
                .map(|(i, _)| i)
                .chain([src.len()])
                .collect()
        } else {
            vec![]
        };
        Self {
            src,
            stream: Parser::new_from_str(src),
            keep,
            offsets,
            path: String::new(),
            merges: vec![],
            anchors: HashMap::new(),
            expanded: 0,
            precision_error: None,
            open_flow: vec![],
        }
    }
    fn byte(&self, i: usize) -> usize {
        if self.offsets.is_empty() {
            i.min(self.src.len())
        } else {
            self.offsets.get(i).copied().unwrap_or(self.src.len())
        }
    }
    fn next(&mut self) -> Result<(Event<'a>, Span), String> {
        let r = self
            .stream
            .next()
            .ok_or("Invalid YAML: unexpected end of input")?;
        r.map_err(|err|{
            let (mut l,mut c)=(err.marker().line(),err.marker().col()+1);
            let mut reason=err.info().to_owned();
            let line=self.src.lines().nth(l.saturating_sub(1)).unwrap_or_default();
            if reason.contains("unknown anchor") {
                let at=line.char_indices().nth(c.saturating_sub(1)).map(|(i,_)|i).unwrap_or_default();
                if let Some(alias)=line[at..].strip_prefix('*'){
                    let name=alias.split(|c:char|c.is_whitespace()||",[]{}".contains(c)).next().unwrap_or_default();
                    return format!("Unresolved alias (the anchor must be set before the alias): {name}")
                }
            }
            if let Some(&bracket)=self.open_flow.last() {
                let name=if bracket==']' {"sequence"}else{"map"};
                if err.marker().index()>=self.src.chars().count().saturating_sub(1){
                    l=self.src.bytes().filter(|b|*b==b'\n').count()+1;
                    c=self.src.rsplit('\n').next().unwrap_or("").encode_utf16().count()+1;
                    reason=format!("Flow {name} in block collection must be sufficiently indented and end with a {bracket}");
                }
            }else if let Some((before,after))=line.split_once(": ") && after.contains(": ") && !after.trim_start().starts_with(['{','[','\'','"']){
                c=before.encode_utf16().count()+3;
                reason="Nested mappings are not allowed in compact mappings".into()
            }
            format!("Invalid YAML at line {l}, column {c}: {reason}")
        })
    }
    fn read(mut self) -> Result<Document, String> {
        let (mut value, mut root) = (Value::Null, None);
        let mut seen = false;
        loop {
            let (ev, span) = self.next()?;
            match ev {
                Event::StreamStart | Event::DocumentEnd => (),
                Event::StreamEnd => break,
                Event::DocumentStart(_) if !seen => {
                    seen = true;
                    let first = self.next()?;
                    (value, root) = self.node(first, 0)?;
                }
                Event::DocumentStart(_) => {
                    return Err(format!(
                        "Invalid YAML at line {}, column 1: Source contains multiple documents",
                        span.start.line()
                    ));
                }
                _ => return Err("Invalid YAML: expected a document".into()),
            }
        }
        if crate::Spec::of(&value) != crate::Spec::September
            && let Some(message) = self.precision_error
        {
            return Err(message);
        }
        Ok(Document {
            value,
            root,
            merges: self.merges,
        })
    }
    fn node(
        &mut self,
        (event, span): (Event<'a>, Span),
        depth: usize,
    ) -> Result<(Value, Option<Node>), String> {
        if depth > 128 {
            return Err("Invalid YAML: maximum nesting depth exceeded".into());
        }
        let before = self.expanded;
        let mut range = if self.keep {
            self.byte(span.start.index())..self.byte(span.end.index())
        } else {
            0..0
        };
        let prefix = range.start;
        let mut flow = false;
        let (value, kind, anchor) = match event {
            Event::Scalar(raw, style, id, tag) => {
                let tag = tag.as_ref().map(|t| t.suffix.as_str());
                let value = if tag == Some("str")
                    || (style != ScalarStyle::Plain
                        && !matches!(tag, Some("int" | "float" | "bool" | "null")))
                {
                    Value::String(raw.into_owned())
                } else if non_finite(&raw) {
                    return Err(format!(
                        "Invalid YAML at line {}, column {}: Expected a finite number. Quote the value to use it as a string",
                        span.start.line(),
                        span.start.col() + 1
                    ));
                } else {
                    let value = scalar(&raw);
                    if let Some(n) = value.as_f64()
                        && self.precision_error.is_none()
                        && !numbers::round_trips(&raw, n)
                    {
                        self.precision_error = Some(format!(
                            "Numeric precision loss at {} (line {}): this CLI cannot round-trip {raw}. Preserve the original value or use a quoted string for an opaque identifier.",
                            self.path,
                            span.start.line()
                        ));
                    }
                    value
                };
                if self.keep {
                    range.start = skip_prefix(self.src, &range);
                    let raw = &self.src[range.clone()];
                    range.end = range.start + scalar_length(raw, style);
                }
                (value, Kind::Scalar(style), id)
            }
            Event::Alias(id) => {
                let (v, count) = self
                    .anchors
                    .get(&id)
                    .ok_or("Invalid YAML: recursive or unresolved alias")?;
                self.expanded = self.expanded.saturating_add(count + 1);
                if self.expanded > 100 {
                    return Err(
                        "Excessive alias count indicates a resource exhaustion attack".into(),
                    );
                }
                (v.clone(), Kind::Alias(id), 0)
            }
            Event::MappingStart(id, _) | Event::SequenceStart(id, _) => {
                let map = matches!(event, Event::MappingStart(..));
                let opener = if map { '{' } else { '[' };
                if self.keep {
                    range.start = skip_prefix(self.src, &range);
                    flow = self.src[range.start..].starts_with(opener);
                } else {
                    flow = span.end.index() > span.start.index()
                        && self.src.chars().nth(span.end.index() - 1) == Some(opener);
                }
                if flow {
                    self.open_flow.push(if map { '}' } else { ']' })
                }
                let mut pairs = Vec::new();
                let mut items = Vec::new();
                let mut object = Object::new();
                let mut values = Vec::new();
                loop {
                    let (next, pos) = self.next()?;
                    if matches!(next, Event::MappingEnd | Event::SequenceEnd) {
                        if self.keep {
                            if !flow
                                && map
                                && let Some(p) = pairs.first()
                            {
                                let pair: &Pair = p;
                                range.start = pair.key.range.start;
                            }
                            range.end = if flow {
                                let end = self.byte(pos.end.index());
                                let close = if map { '}' } else { ']' };
                                self.src[range.start..end]
                                    .rfind(close)
                                    .map_or(end, |i| range.start + i + 1)
                            } else if let Some(p) = pairs.last() {
                                let pair: &Pair = p;
                                pair.value.range.end.max(pair.key.range.end)
                            } else {
                                items.last().map_or(range.end, |n: &Node| n.range.end)
                            };
                        }
                        if flow {
                            self.open_flow.pop();
                        }
                        break;
                    }
                    let n = self.path.len();
                    if map {
                        let merge =
                            matches!(&next,Event::Scalar(key,ScalarStyle::Plain,..) if key=="<<");
                        let (key, key_node) = self.node((next, pos), depth + 1)?;
                        let name = match key {
                            Value::String(s) => s,
                            Value::Null => String::new(),
                            _ => display(&key),
                        };
                        if object.contains_key(&name) {
                            return Err(format!(
                                "Invalid YAML at line {}, column {}: Map keys must be unique",
                                pos.start.line(),
                                pos.start.col() + 1
                            ));
                        }
                        if n > 0 {
                            self.path.push('.')
                        }
                        self.path.push_str(&name);
                        if merge {
                            self.merges.push(self.path.clone());
                        }
                        let next = self.next()?;
                        let (val, child) = self.node(next, depth + 1)?;
                        if let (Some(k), Some(v)) = (key_node, child) {
                            pairs.push(Pair {
                                name: name.clone(),
                                key: k,
                                value: v,
                            })
                        }
                        object.insert(name, val);
                    } else {
                        use std::fmt::Write;
                        let _ = write!(self.path, "[{}]", values.len());
                        let (val, child) = self.node((next, pos), depth + 1)?;
                        if let Some(v) = child {
                            items.push(v)
                        }
                        values.push(val);
                    }
                    self.path.truncate(n);
                }
                if map {
                    (Value::Object(object), Kind::Map(pairs), id)
                } else {
                    (Value::Array(values), Kind::List(items), id)
                }
            }
            _ => return Err("Invalid YAML: expected a value".into()),
        };
        if anchor != 0 {
            self.anchors
                .insert(anchor, (value.clone(), self.expanded - before));
        }
        Ok((
            value,
            self.keep.then_some(Node {
                kind,
                range,
                prefix,
                anchor,
                flow,
            }),
        ))
    }
}

fn skip_prefix(src: &str, range: &Range<usize>) -> usize {
    let mut rest = &src[range.clone()];
    while rest.starts_with(['&', '!']) {
        rest = rest
            .trim_start_matches(|c: char| !c.is_whitespace())
            .trim_start();
    }
    range.end - rest.len()
}

fn scalar_length(raw: &str, style: ScalarStyle) -> usize {
    match style {
        ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted => {
            let mut it = raw.char_indices().skip(1).peekable();
            while let Some((i, c)) = it.next() {
                match (style, c) {
                    (ScalarStyle::DoubleQuoted, '\\') => {
                        it.next();
                    }
                    (ScalarStyle::DoubleQuoted, '"') => return i + 1,
                    (ScalarStyle::SingleQuoted, '\'')
                        if it.peek().is_some_and(|(_, c)| *c == '\'') =>
                    {
                        it.next();
                    }
                    (ScalarStyle::SingleQuoted, '\'') => return i + 1,
                    _ => (),
                }
            }
            raw.len()
        }
        ScalarStyle::Literal | ScalarStyle::Folded => raw.trim_end_matches([' ', '\t']).len(),
        _ => raw.split_once(" #").map_or(raw, |p| p.0).trim_end().len(),
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub mod write;
