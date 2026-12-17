//! The CLI's numeric contract is ECMAScript Number. Resolve a finite value once
//! at the boundary, before comparison or hashing. Keep safe integers in the
//! integer variant for schema checks. Both signs of zero use the same float
//! representation so they compare equal while YAML can still print -0.
use serde::Serialize;
use serde_json::{
    Value,
    ser::{CompactFormatter, Formatter, PrettyFormatter, Serializer},
};
use std::io::{self, Write};

pub fn number(n: f64) -> Value {
    debug_assert!(n.is_finite());
    if n != 0. && n.fract() == 0. && n.abs() < 9_007_199_254_740_992. {
        (n as i64).into()
    } else {
        n.into()
    }
}

/// Number(string) for typed path variables and command-line filters. YAML
/// scalars have a different grammar (e.g. 0b10 is a plain string there).
pub fn parse(input: &str) -> Option<f64> {
    let s = input.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if s.is_empty() {
        return Some(0.);
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return unsigned(rest, radix).filter(|n| n.is_finite());
        }
    }
    s.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Parse base 2, 8 or 16 without imposing a machine-word limit. For long
/// literals keep at least 64 significant bits and a sticky low bit so that
/// the conversion to binary64 rounds ties correctly.
pub fn unsigned(digits: &str, radix: u32) -> Option<f64> {
    debug_assert!(matches!(radix, 2 | 8 | 16));
    if digits.starts_with('+') {
        return None;
    }
    if let Ok(n) = u128::from_str_radix(digits, radix) {
        return Some(n as f64);
    }
    let digits = digits.trim_start_matches('0');
    let width = radix.ilog2() as usize;
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    if digits.len() > 1024_usize.div_ceil(width) {
        return Some(f64::INFINITY);
    }
    let (leading, remaining) = digits.split_at(1 + 64 / width);
    let mut bits = u128::from_str_radix(leading, radix).ok()?;
    if remaining.bytes().any(|b| b != b'0') {
        bits |= 1;
    }
    Some((bits as f64) * 2f64.powi((remaining.len() * width) as i32))
}

pub fn count(value: &Value) -> Option<u64> {
    value
        .as_f64()
        .filter(|n| *n >= 0. && n.fract() == 0.)
        .map(|n| n as u64)
}

pub fn decimal(n: f64) -> String {
    ryu_js::Buffer::new().format(n).to_owned()
}

// Only override floating-point printing. Delegate escaping, separators and
// indentation so quoted digits and arbitrary text can never be rewritten.
struct Ecma<F>(F);
macro_rules! delegate {
    ($($name:ident $(($flag:ident))?),*) => {$(
        fn $name<W: ?Sized + Write>(&mut self, w: &mut W $(, $flag: bool)?) -> io::Result<()> {
            self.0.$name(w $(, $flag)?)
        }
    )*};
}
impl<F: Formatter> Formatter for Ecma<F> {
    fn write_f64<W: ?Sized + Write>(&mut self, w: &mut W, value: f64) -> io::Result<()> {
        w.write_all(ryu_js::Buffer::new().format_finite(value).as_bytes())
    }
    delegate!(
        begin_array,
        end_array,
        begin_array_value(first),
        end_array_value,
        begin_object,
        end_object,
        begin_object_key(first),
        begin_object_value,
        end_object_value
    );
}

pub fn write(writer: impl Write, data: &impl Serialize, pretty: bool) -> serde_json::Result<()> {
    if pretty {
        data.serialize(&mut Serializer::with_formatter(
            writer,
            Ecma(PrettyFormatter::new()),
        ))
    } else {
        data.serialize(&mut Serializer::with_formatter(
            writer,
            Ecma(CompactFormatter),
        ))
    }
}

pub fn encode(value: &Value, pretty: bool) -> String {
    let mut buffer = Vec::new();
    write(&mut buffer, value, pretty).expect("JSON value");
    String::from_utf8(buffer).expect("JSON is UTF-8")
}

pub fn literal(value: &Value) -> String {
    match value {
        Value::Number(n) if n.is_f64() => decimal(n.as_f64().unwrap()),
        Value::Array(_) | Value::Object(_) => encode(value, false),
        _ => value.to_string(),
    }
}
/// Compare the original decimal with what the CLI would write, without
/// converting the original through binary64 a second time. Remove insignificant
/// zeroes so e.g. 01.00, 1 and 10e-1 have the same identity.
pub(crate) fn round_trips(raw: &str, n: f64) -> bool {
    fn decimal_parts(s: &str) -> Option<(String, i64)> {
        let s = s.trim_start_matches(['-', '+']);
        let (mantissa, exponent) = if let Some((m, e)) = s.split_once(['E', 'e']) {
            (m, e.parse::<i64>().ok()?)
        } else {
            (s, 0)
        };
        let places = mantissa.split_once('.').map_or(0, |(_, frac)| frac.len());
        let digits = mantissa.replace('.', "");
        let digits = digits.trim_start_matches('0');
        if digits.is_empty() {
            return Some((String::new(), 0));
        }
        let significant = digits.trim_end_matches('0');
        Some((
            significant.to_owned(),
            exponent
                .checked_sub(places as i64)?
                .checked_add((digits.len() - significant.len()) as i64)?,
        ))
    }
    if raw.starts_with("0x") || raw.starts_with("0o") {
        return n.abs() < 9_007_199_254_740_992.;
    }
    if raw.len() <= 15 && !raw.contains(['.', 'e', 'E']) {
        return true;
    }
    decimal_parts(raw).is_some_and(|a| Some(a) == decimal_parts(&decimal(n)))
}
