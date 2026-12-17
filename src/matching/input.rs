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

    // Syntax is valid. Inspect the original tokens before using the map
    // (which would keep the last duplicate) or any rounded JSON number.
    let mut levels: Vec<HashSet<String>> = vec![];
    let mut literals = Vec::new();
    let mut i = 0;
    while i < input.len() {
        let start = i;
        let byte = input[i];
        i += 1;
        match byte {
            b'{' | b'[' => {
                if levels.len() >= MAX_DEPTH {
                    return Err("JSON hit exceeds 64 levels".into());
                }
                levels.push(HashSet::new());
            }
            b'}' | b']' => {
                levels.pop();
            }
            b'"' => {
                while input[i] != b'"' {
                    if input[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
                if input[i..].iter().find(|c| !c.is_ascii_whitespace()) == Some(&b':') {
                    let key: String =
                        serde_json::from_slice(&input[start..i]).expect("validated JSON key");
                    if !levels.last_mut().expect("object").insert(key) {
                        return Err("Duplicate field in JSON hit".into());
                    }
                }
            }
            b'-' | b'0'..=b'9' => {
                while i < input.len()
                    && matches!(input[i], b'0'..=b'9' | b'-' | b'+' | b'e' | b'E' | b'.')
                {
                    i += 1;
                }
                let raw = std::str::from_utf8(&input[start..i]).expect("ASCII number");
                let n = raw.parse::<f64>().map_err(|_| "Invalid JSON number")?;
                if !n.is_finite() || !numbers::round_trips(raw, n) {
                    return Err(
                        "JSON number loses precision. Send exact identifiers as strings.".into(),
                    );
                }
                literals.push(n);
            }
            _ => (),
        }
    }
    // serde_json is built with preserve_order. Once duplicates have been
    // rejected, numeric leaves follow exactly the original document order.
    fn normalize(v: &mut Value, numbers: &mut impl Iterator<Item = f64>) {
        match v {
            Value::Number(_) => *v = numbers::number(numbers.next().expect("number token")),
            Value::Object(o) => o.values_mut().for_each(|x| normalize(x, numbers)),
            Value::Array(a) => a.iter_mut().for_each(|x| normalize(x, numbers)),
            _ => (),
        }
    }
    normalize(&mut hit, &mut literals.into_iter());
    Ok(hit)
}

#[cfg(test)]
mod tests {
    use super::*;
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
