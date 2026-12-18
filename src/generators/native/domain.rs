use super::{
    Language,
    Language::*,
    symbols::{Kind, Param},
};
use crate::model::{numbers, text};
use serde_json::Value;
use std::fmt::Write;

pub(crate) fn string(lang: Language, s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '$' if lang == Kotlin => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            _ if c.is_control()
                || matches!(c,'\u{2028}'|'\u{2029}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') =>
            {
                if lang == Kotlin {
                    write!(out, "\\u{:04x}", c as u32).unwrap()
                } else {
                    write!(out, "\\u{{{:x}}}", c as u32).unwrap()
                }
            }
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(super) fn literal(lang: Language, v: &Value, kind: Kind) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(string(lang, s)),
        Value::Bool(v) => Ok(v.to_string()),
        Value::Number(_) if kind == Kind::Integer => {
            let n = v
                .as_f64()
                .filter(|n| n.fract() == 0. && n.abs() < 9_007_199_254_740_992.)
                .ok_or("integer outside the exact cross-platform range")?
                as i64;
            Ok(match lang {
                Kotlin => format!("{n}L"),
                Swift => format!("Int64({n})"),
            })
        }
        Value::Number(_) => {
            let mut s = numbers::literal(v);
            if !s.contains(['.', 'e', 'E']) {
                s.push_str(".0");
            }
            Ok(s)
        }
        Value::Array(values) => {
            let items = values
                .iter()
                .map(|v| literal(lang, v, kind))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            Ok(match lang {
                Kotlin if values.is_empty() => "emptyList<Any>()".to_string(),
                Kotlin => format!("listOf({items})"),
                Swift if values.is_empty() => "[Any]()".to_string(),
                Swift => format!("[{items}]"),
            })
        }
        _ => Err("expected a scalar or an array of scalars".into()),
    }
}

pub(super) fn fixed(lang: Language, def: &Value, v: &Value) -> Result<String, String> {
    let kind = if text(&def["type"]) == "integer" || def["items"]["type"] == "integer" {
        Kind::Integer
    } else {
        Kind::Scalar
    };
    literal(lang, v, kind)
}

pub(super) fn domain(lang: Language, param: &Param) -> Result<String, String> {
    let mut out = String::new();
    let ty = &param.domain;
    let kind = param.kind;
    let scalar = if kind == Kind::Scalar {
        "Any"
    } else {
        kind.ty(lang)
    };
    // Keep large dictionaries out of a single JVM class initializer.
    let large = param.cases.len() > 256;
    match (lang, large) {
        (Kotlin, false) => {
            writeln!(
                out,
                "public enum class {ty}(internal val rawValue: {scalar}) {{"
            )
            .unwrap();
            for (name, value) in param.cases.iter() {
                writeln!(out, "    {name}({}),", literal(lang, value, kind)?).unwrap();
            }
            out.push('}');
        }
        (Kotlin, true) => {
            writeln!(
                out,
                "public class {ty} private constructor(internal val rawValue: {scalar}) {{"
            )
            .unwrap();
            // The JVM constant pool also has a size limit. Put getters in bounded
            // parent classes while preserving the public Type.CASE spelling.
            let mut chunks = param.cases.chunks(4096).enumerate().peekable();
            while let Some((index, cases)) = chunks.next() {
                let parent = if index == 0 {
                    String::new()
                } else {
                    format!(" : __Values{index}()")
                };
                if chunks.peek().is_none() {
                    writeln!(out, "    public companion object{parent} {{").unwrap();
                } else {
                    writeln!(
                        out,
                        "    public open class __Values{} internal constructor(){parent} {{",
                        index + 1
                    )
                    .unwrap();
                }
                for (name, value) in cases {
                    writeln!(
                        out,
                        "        public val {name}: {ty} get() = {ty}({})",
                        literal(lang, value, kind)?
                    )
                    .unwrap();
                }
                out.push_str("    }\n");
            }
            out.push('}');
        }
        (Swift, false) => {
            writeln!(out, "public enum {ty} {{").unwrap();
            for (name, _) in param.cases.iter() {
                writeln!(out, "    case {name}").unwrap();
            }
            writeln!(
                out,
                "    fileprivate var rawValue: {scalar} {{\n        switch self {{"
            )
            .unwrap();
            for (name, value) in param.cases.iter() {
                writeln!(
                    out,
                    "        case .{name}: return {}",
                    literal(lang, value, kind)?
                )
                .unwrap();
            }
            out.push_str("        }\n    }\n}");
        }
        (Swift, true) => {
            writeln!(out,"public struct {ty} {{\n    fileprivate let rawValue: {scalar}\n    private init(_ value: {scalar}) {{ rawValue = value }}").unwrap();
            for (name, value) in param.cases.iter() {
                writeln!(
                    out,
                    "    public static var {name}: {ty} {{ {ty}({}) }}",
                    literal(lang, value, kind)?
                )
                .unwrap();
            }
            out.push('}');
        }
    }
    Ok(out)
}

pub(super) fn scalar(lang: Language) -> &'static str {
    match lang {
        Kotlin => {
            r#"public sealed class Scalar(internal val rawValue: Any) {
    public class Text(value: String) : Scalar(value)
    public class Integer(value: Long) : Scalar(value)
    public class Decimal(value: Double) : Scalar(value)
    public class Flag(value: Boolean) : Scalar(value)
}"#
        }
        Swift => {
            r#"public enum Scalar {
    case text(String), integer(Int64), decimal(Double), flag(Bool)
    fileprivate var rawValue: Any {
        switch self {
        case .text(let s): return s
        case .integer(let n): return n
        case .decimal(let n): return n
        case .flag(let b): return b
        }
    }
}"#
        }
    }
}
