//! Parse the same bytes from a file, stdin, or the local HTTP endpoint.
use crate::model::numbers;
use serde_json::Value;
use std::{collections::HashSet, io::Read};

pub const MAX_BYTES: usize = 1024 * 1024;
pub const MAX_DEPTH: usize = 64;

pub fn read(reader: impl Read) -> Result<Value, String> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read JSON hit: {e}"))?;
    parse(&bytes)
}

pub fn parse(input: &[u8]) -> Result<Value, String> {
    if input.len() > MAX_BYTES {
        return Err("JSON hit exceeds the 1 MiB limit".into());
    }
    let mut hit: Value = serde_json::from_slice(input).map_err(|e| {
        format!(
            "Invalid JSON hit at line {}, column {}. Expected one UTF-8 object.",
            e.line(),
            e.column()
        )
    })?;
    if !hit.is_object() {
        return Err("A hit must be one JSON object".into());
    }

    let mut keys = 0usize;
    let mut literals = Vec::new();
    let mut depth = 0;
    let mut i = 0;
    // serde_json has checked syntax. Colons outside strings count every
    // object member, including those overwritten by an escaped duplicate.
    while i < input.len() {
        let start = i;
        let byte = input[i];
        i += 1;
        match byte {
            b'{' | b'[' => {
                if depth >= MAX_DEPTH {
                    return invalid(&input[..start], "JSON hit exceeds 64 levels");
                }
                depth += 1;
            }
            b'}' | b']' => depth -= 1,
            b':' => keys += 1,
            b'"' => i = skip_string(input, i),
            b'-' | b'0'..=b'9' => {
                while i < input.len()
                    && matches!(input[i], b'0'..=b'9' | b'-' | b'+' | b'e' | b'E' | b'.')
                {
                    i += 1;
                }
                let raw = std::str::from_utf8(&input[start..i]).expect("ASCII number");
                let n = raw.parse::<f64>().map_err(|_| "Invalid JSON number")?;
                if !n.is_finite() || !numbers::round_trips(raw, n) {
                    return invalid(
                        &input[..start],
                        "JSON number loses precision. Send exact identifiers as strings.",
                    );
                }
                literals.push(n);
            }
            _ => (),
        }
    }

    // With preserve_order and no duplicates, numeric leaves follow document
    // order. Removing a duplicate can only reduce the total key count and
    // remove leaves. Discard that entire object before returning the hit.
    fn normalize(v: &mut Value, numbers: &mut impl Iterator<Item = f64>) -> usize {
        match v {
            Value::Number(_) => {
                *v = numbers::number(numbers.next().expect("number token"));
                0
            }
            Value::Object(o) => {
                o.len() + o.values_mut().map(|x| normalize(x, numbers)).sum::<usize>()
            }
            Value::Array(a) => a.iter_mut().map(|x| normalize(x, numbers)).sum(),
            _ => 0,
        }
    }
    if normalize(&mut hit, &mut literals.into_iter()) != keys {
        return Err(DUPLICATE.into());
    }
    Ok(hit)
}

const DUPLICATE: &str = "Duplicate field in JSON hit";

fn skip_string(input: &[u8], mut i: usize) -> usize {
    while input[i] != b'"' {
        i += if input[i] == b'\\' { 2 } else { 1 };
    }
    i + 1
}

/// Preserve the original first-error diagnostic for multiply invalid
/// objects. Only this cold path needs to decode individual keys again.
#[cold]
fn invalid(prefix: &[u8], message: &str) -> Result<Value, String> {
    let mut levels: Vec<HashSet<String>> = Vec::new();
    let mut i = 0;
    while i < prefix.len() {
        let start = i;
        let byte = prefix[i];
        i += 1;
        match byte {
            b'{' | b'[' => levels.push(HashSet::new()),
            b'}' | b']' => {
                levels.pop();
            }
            b'"' => {
                i = skip_string(prefix, i);
                if prefix[i..].iter().find(|c| !c.is_ascii_whitespace()) == Some(&b':') {
                    let key: String =
                        serde_json::from_slice(&prefix[start..i]).expect("validated JSON key");
                    if !levels.last_mut().expect("object").insert(key) {
                        return Err(DUPLICATE.into());
                    }
                }
            }
            _ => (),
        }
    }
    Err(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_members_and_first_error_survive_escaped_keys_and_overwrites() {
        for s in [
            r#"{"x":[1,{"n":1}],"x":2}"#,
            r#"{"x":0,"x":{"n":1,"a":2,"b":3}}"#,
            r#"{"x":1,"y":{"x":2,"\u0078":3}}"#,
            r#"{"x":1,"x":9007199254740993}"#,
            r#"{"x":1,"x":{"a":1.00000000000000001}}"#,
        ] {
            assert_eq!(parse(s.as_bytes()).unwrap_err(), DUPLICATE);
        }
        let value = parse(br#"{"a":[{"x":1},{"x":2}],"a:b":"a\"b:3:","n":1.5}"#).unwrap();
        assert_eq!(value["n"], 1.5);
        assert!(
            parse(br#"{"x":9007199254740993,"x":null}"#)
                .unwrap_err()
                .contains("precision")
        );
    }
    #[test]
    fn exact_boundaries_and_original_tokens() {
        for s in [
            r#"{"a":1,"\u0061":2}"#,
            r#"{"a":[{"x":true,"x":false}]}"#,
            r#"{"n":9007199254740993}"#,
            r#"{"n":1.00000000000000001}"#,
            r#"{"n":1e-9999}"#,
            "{} {}",
            "null",
            "[{}]",
            "42",
        ] {
            assert!(parse(s.as_bytes()).is_err(), "{s}");
        }
        let v = parse(
            br#"{"a":"\"1,9007199254740993","b":[10e-1,2.50,{"a":9007199254740992}],"c":-0}"#,
        )
        .unwrap();
        assert_eq!(v["b"][0], 1);
        assert_eq!(v["b"][1], 2.5);
        assert_eq!(v["b"][2]["a"].as_f64(), Some(9007199254740992.));
        assert!(parse(b"{\"a\":\"\xff\"}").is_err());
        let mut bytes = b"{}".to_vec();
        bytes.resize(MAX_BYTES, b' ');
        assert!(read(&bytes[..]).is_ok());
        bytes.push(b' ');
        assert!(read(&bytes[..]).is_err());
        for n in [63, 64] {
            let input = format!(r#"{{"a":{}0{}}}"#, "[".repeat(n), "]".repeat(n));
            assert_eq!(parse(input.as_bytes()).is_ok(), n == 63);
        }
    }
}
