use super::{Kind, ScalarStyle, parse, source};
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}
impl Edit {
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }
    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Self::new(at..at, text)
    }
}
pub fn apply(src: &str, edits: &[Edit]) -> Result<String, String> {
    let mut sorted: Vec<_> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.range.start, e.range.end));
    let mut out = String::with_capacity(src.len());
    let mut pos = 0;
    for edit in sorted {
        out.push_str(
            src.get(pos..edit.range.start)
                .ok_or_else(|| format!("Overlapping edits at offset {}", edit.range.start))?,
        );
        out.push_str(&edit.text);
        pos = edit.range.end;
    }
    out.push_str(src.get(pos..).ok_or("Invalid edit range")?);
    Ok(out)
}

pub fn eol(s: &str) -> &'static str {
    if s.contains("\r\n") { "\r\n" } else { "\n" }
}
pub fn line_start(src: &str, i: usize) -> usize {
    src[..i].rfind('\n').map_or(0, |p| p + 1)
}
pub fn line_end(src: &str, i: usize) -> usize {
    src[i..].find('\n').map_or(src.len(), |p| i + p + 1)
}
pub fn quote(s: &str) -> String {
    serde_json::to_string(s).expect("JSON string")
}

/// Check the parsed result of a scalar edit as well as its source range. A shared
/// anchor may otherwise update an entirely different field via an alias.
pub fn set_event_key(src: &str, new_key: &str) -> Result<String, String> {
    let doc = source(src).map_err(|_| "the file cannot be read as one YAML document")?;
    let event = doc
        .root
        .as_ref()
        .and_then(|r| r.get("event"))
        .filter(|v| matches!(v.kind, Kind::Map(_)))
        .ok_or("'event' is not a mapping written in the file")?;
    let key = event
        .get("key")
        .ok_or("event.key is not a scalar written in the file")?;
    let Kind::Scalar(style) = key.kind else {
        return Err("event.key is not a scalar written in the file".into());
    };
    let mut expected = doc.value;
    expected["event"]["key"] = new_key.into();
    let mut options = vec![];
    match style {
        ScalarStyle::SingleQuoted => options.push(format!("'{}'", new_key.replace('\'', "''"))),
        ScalarStyle::Plain => options.push(new_key.to_owned()),
        _ => (),
    }
    options.push(quote(new_key));
    let newline = if key.source(src).ends_with('\n') {
        eol(src)
    } else {
        ""
    };
    for text in options {
        if text.contains(['\n', '\r']) {
            continue;
        }
        let edited = apply(src, &[Edit::new(key.range.clone(), text + newline)])?;
        if parse(&edited).is_ok_and(|d| d.value == expected) {
            return Ok(edited);
        }
    }
    if key.anchor != 0 {
        let prefix = &src[key.prefix..key.range.start];
        let anchor = prefix
            .split_whitespace()
            .find(|x| x.starts_with('&'))
            .unwrap_or("&");
        Err(format!(
            "event.key carries the anchor {anchor}; an alias of it would change too"
        ))
    } else {
        Err("the new key cannot be written in place of the old one".into())
    }
}
