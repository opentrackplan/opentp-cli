//! Block-style YAML for fresh exports. Edits to existing documents go through
//! the source-preserving editor, which can also reuse the scalar formatter.
use crate::model::entries;
use serde_json::Value;

pub fn stringify(value: &Value) -> String {
    let mut out = String::new();
    emit(value, 0, 0, &mut out);
    out.push('\n');
    out
}

fn collection(v: &Value) -> bool {
    v.as_object().is_some_and(|o| !o.is_empty()) || v.as_array().is_some_and(|a| !a.is_empty())
}
fn emit(v: &Value, indent: usize, column: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    if !collection(v) {
        out.push_str(&format_scalar(v, indent, column));
    } else if let Some(seq) = v.as_array() {
        for (i, item) in seq.iter().enumerate() {
            if i > 0 {
                out.push('\n');
                out.push_str(&pad);
            }
            out.push_str("- ");
            emit(item, indent + 2, indent + 2, out)
        }
    } else {
        for (i, (k, value)) in entries(v).enumerate() {
            if i > 0 {
                out.push('\n');
                out.push_str(&pad);
            }
            let key = quote(k, true);
            out.push_str(&key);
            out.push(':');
            let col = if collection(value) {
                out.push('\n');
                out.push_str(&pad);
                out.push_str("  ");
                indent + 2
            } else {
                out.push(' ');
                // YAML's first-line budget is relative to the pair. Only
                // continuation lines count the enclosing block indentation.
                key.encode_utf16().count() + 2
            };
            emit(value, indent + 2, col, out);
        }
    }
}

fn plain(s: &str, key: bool) -> bool {
    if s.is_empty()
        || s.trim_matches([' ', '\t']) != s
        || s.ends_with(':')
        || (key && s == "<<")
        || s.starts_with([
            '!', '&', '*', '|', '>', '\'', '"', '%', '@', '`', '#', '[', ']', '{', '}', ',',
        ])
        || (s.starts_with(['?', ':', '-']) && s[1..].chars().next().is_none_or(char::is_whitespace))
        || s.contains(": ")
        || s.contains(":\t")
        || s.contains(" #")
        || s.contains("\t#")
        || super::non_finite(s)
    {
        return false;
    }
    super::scalar(s).is_string()
}
fn needs_escape(s: &str) -> bool {
    s.contains(|c:char|matches!(c,'\0'..='\u{8}'|'\u{b}'..='\u{1f}'|'\u{7f}'..='\u{9f}'|'\u{2028}'|'\u{2029}'))
}
pub fn quote(s: &str, key: bool) -> String {
    if !needs_escape(s) && !s.contains('\n') {
        if plain(s, key) {
            return s.to_owned();
        }
        if s.contains('"') && !s.contains('\'') {
            return format!("'{s}'");
        }
    }
    let quoted = Value::String(s.to_owned()).to_string();
    if !needs_escape(s) {
        return quoted;
    }
    let mut buf = String::new();
    for c in quoted.chars() {
        match c {
            '\u{7f}'..='\u{9f}' | '\u{2028}' | '\u{2029}' => {
                buf.push_str(&format!("\\u{:04x}", c as u32))
            }
            _ => buf.push(c),
        }
    }
    buf
}

pub fn format_scalar(v: &Value, indent: usize, column: usize) -> String {
    let Some(s) = v.as_str() else {
        if v.as_f64().is_some_and(|n| n == 0. && n.is_sign_negative()) {
            return "-0".into();
        }
        return crate::model::numbers::literal(v);
    };
    if s.contains('\n')
        && !s.trim_matches(['\n', '\t', ' ']).is_empty()
        && !needs_escape(s)
        && !s
            .rsplit_once('\n')
            .is_some_and(|(_, last)| !last.is_empty() && last.trim_matches([' ', '\t']).is_empty())
    {
        return block(s, indent.max(2));
    }
    let quoted = quote(s, false);
    wrap(&quoted, indent, column, false).unwrap_or(quoted)
}

fn block(s: &str, indent: usize) -> String {
    let pad = " ".repeat(indent);
    let tail = &s[s.trim_end_matches(['\n', '\t', ' ']).len()..];
    let mark = match tail.find('\n') {
        None => "-",
        Some(pos) if pos + 1 == tail.len() && tail.len() < s.len() => "",
        _ => "+",
    };
    let leading = &s[..s.len() - s.trim_start_matches(['\n', ' ']).len()];
    let prefix = if leading.contains(' ') { "2" } else { "" };
    let body = s.strip_suffix('\n').unwrap_or(s);
    let folded = body
        .split('\n')
        .any(|line| line.encode_utf16().count() + indent > 80);
    // Folding a non-empty line into the next would turn its newline into a
    // space. Preserve it with one empty line, except beside indented content.
    let render = |fold: bool| -> Option<String> {
        let marker = if fold { '>' } else { '|' };
        let mut out = format!("{marker}{prefix}{mark}");
        let mut prior = None;
        for (i, line) in body.split('\n').enumerate() {
            out.push('\n');
            if i == 0 || !line.is_empty() {
                let indented = line.starts_with([' ', '\t']);
                if fold && !indented && !line.is_empty() && prior == Some(false) {
                    out.push('\n');
                }
                out.push_str(&pad);
                if fold && !indented {
                    out.push_str(&wrap(line, indent, indent, true)?);
                } else {
                    out.push_str(line);
                }
                if !line.is_empty() {
                    prior = Some(indented)
                }
            }
        }
        Some(out)
    };
    render(folded).unwrap_or_else(|| render(false).expect("literal block"))
}

// Columns in the reference serializer count UTF-16 code units. Retain byte
// offsets for Rust slices, including when a fold is adjacent to a non-BMP char.
fn wrap(s: &str, indent: usize, column: usize, block: bool) -> Option<String> {
    let width = 80usize.saturating_sub(indent).max(20);
    if !block && s.encode_utf16().count() <= width + 1 {
        return Some(s.to_owned());
    }
    let quoted = !block && s.starts_with('"');
    let mut left = s;
    let mut limit = 80usize.saturating_sub(column);
    let mut out = String::new();
    if column > 60 && column != indent {
        out.push('\n');
        out.push_str(&" ".repeat(indent));
        limit = width;
    }
    while left.len() > limit {
        let mut split = None;
        let mut units = 0;
        let mut safe = 0;
        let mut escape = 0;
        for (pos, c) in left.char_indices() {
            if quoted && c == '\\' && pos >= escape {
                escape = pos
                    + match left.as_bytes().get(pos + 1) {
                        Some(b'x') => 4,
                        Some(b'u') => 6,
                        Some(b'U') => 10,
                        _ => 2,
                    }
            }
            if units < limit && pos >= escape {
                safe = pos;
            }
            if c == ' '
                && pos > 0
                && !left.as_bytes()[pos - 1].is_ascii_whitespace()
                && left
                    .as_bytes()
                    .get(pos + 1)
                    .is_some_and(|b| !b.is_ascii_whitespace())
            {
                split = Some(pos)
            }
            units += c.len_utf16();
            if units > limit && (split.is_some() || block || quoted) {
                break;
            }
        }
        if units <= limit {
            break;
        }
        if let Some(pos) = split {
            out.push_str(&left[..pos]);
            left = &left[pos + 1..];
        } else if block {
            return None;
        } else if quoted && safe > 0 {
            out.push_str(&left[..safe]);
            out.push('\\');
            left = &left[safe..];
        } else {
            break;
        }
        out.push('\n');
        out.push_str(&" ".repeat(indent));
        limit = width;
    }
    out.push_str(left);
    Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn block_scalars_and_string_types() {
        let value = json!({"1":["", "00","true","a: b","x # comment", "line\nother\n", "a\nb\n\n", " test\nend",{"<<":true, "1":false}], "a long title":"item ".repeat(30).trim(), "x":["\r\n", "one\ttwo", "\u{0085}"]});
        let text = stringify(&value);
        let doc = super::super::parse(&text).unwrap();
        assert_eq!(doc.value, value, "{text}");
        assert!(doc.merges.is_empty())
    }
}
