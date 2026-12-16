//! OpenTrackPlan uses ECMA-262 regular expressions. The regex compiler and
//! matcher are Rust code. No expression is evaluated as a program.
use regress::{Flags, Regex};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

pub const LIMIT: &str = "Regular expression evaluation exceeded its time limit";
const CACHE_CAPACITY: usize = 256;

struct Pattern {
    regex: Regex,
    unicode: bool,
    sticky: bool,
}

impl Pattern {
    fn compile(source: &str, flags: &str) -> Result<Self, String> {
        let mut seen = [false; 128];
        for b in flags.bytes() {
            if !b"dgimsuvy".contains(&b) || seen[b as usize] {
                return Err(format!(
                    "Invalid flags supplied to RegExp constructor '{flags}'"
                ));
            }
            seen[b as usize] = true;
        }
        let mut options = Flags::from(flags);
        if options.unicode && options.unicode_sets {
            return Err(format!(
                "Invalid flags supplied to RegExp constructor '{flags}'"
            ));
        }
        options.unicode |= options.unicode_sets;
        // Without /u, both pattern literals and input are sequences of UTF-16
        // code units. For example, a single dot consumes half of an emoji.
        let regex = if options.unicode || source.is_ascii() {
            Regex::with_flags(source, options)
        } else {
            Regex::from_unicode(source.encode_utf16().map(u32::from), options)
        }
        .map_err(|error| {
            let why = match error.text.as_str() {
                "Unbalanced bracket" | "Unbalanced class set bracket" => {
                    "Unterminated character class"
                }
                "Unbalanced parenthesis" if source.starts_with(')') => "Unmatched ')'",
                "Unbalanced parenthesis" => "Unterminated group",
                "Incomplete escape" if source.ends_with('\\') => "\\ at end of pattern",
                "Invalid character range" => "Range out of order in character class",
                "Invalid atom character" if source.starts_with(['+', '*', '?']) => {
                    "Nothing to repeat"
                }
                "Quantifier not allowed here" => "Nothing to repeat",
                other => other,
            };
            format!("Invalid regular expression: /{source}/{flags}: {why}")
        })?;
        Ok(Self {
            regex,
            unicode: options.unicode,
            sticky: flags.contains('y'),
        })
    }
}

// Each loader worker reuses the plan's patterns. An MCP process can reload a
// sequence of different plans, so keep the cache bounded.
thread_local! {
    static CACHE: RefCell<HashMap<(String,String),Rc<Pattern>>> = RefCell::new(HashMap::new());
}

fn compile(source: &str, flags: &str) -> Result<Rc<Pattern>, String> {
    CACHE.with_borrow_mut(|cache| {
        let key = (source.to_owned(), flags.to_owned());
        if let Some(pattern) = cache.get(&key) {
            return Ok(pattern.clone());
        }
        let pattern = Rc::new(Pattern::compile(source, flags)?);
        if cache.len() >= CACHE_CAPACITY {
            cache.clear()
        }
        cache.insert(key, pattern.clone());
        Ok(pattern)
    })
}

fn deadline() -> Rc<dyn Fn() -> bool> {
    let end = Instant::now() + Duration::from_secs(2);
    Rc::new(move || Instant::now() >= end)
}

pub fn check(source: &str, flags: &str) -> Result<(), String> {
    compile(source, flags).map(drop)
}

pub fn matches(source: &str, flags: &str, input: &str) -> Result<bool, String> {
    let pattern = compile(source, flags)?;
    let found = if pattern.unicode || input.is_ascii() {
        pattern.regex.find_from_interruptible(input, 0, deadline())
    } else {
        pattern.regex.find_from_ucs2_interruptible(
            &input.encode_utf16().collect::<Vec<_>>(),
            0,
            deadline(),
        )
    }
    .map_err(|_| LIMIT.to_owned())?;
    // Each check starts at index zero, including global and sticky patterns.
    Ok(found.is_some_and(|m| !pattern.sticky || m.start() == 0))
}

/// The `keep` and `trim` transforms use global character classes without /u.
/// Match against the original input so anchors retain their meaning.
pub fn remove(source: &str, input: &str) -> Result<String, String> {
    let pattern = compile(source, "g")?;
    let units: Vec<_> = input.encode_utf16().collect();
    let mut out = Vec::with_capacity(units.len());
    let mut previous = 0;
    let mut start = 0;
    let stop = deadline();
    while start <= units.len() {
        let Some(m) = pattern
            .regex
            .find_from_ucs2_interruptible(&units, start, stop.clone())
            .map_err(|_| LIMIT.to_owned())?
        else {
            break;
        };
        out.extend_from_slice(&units[previous..m.start()]);
        previous = m.end();
        start = previous + usize::from(m.start() == m.end());
    }
    out.extend_from_slice(&units[previous..]);
    Ok(String::from_utf16_lossy(&out))
}
