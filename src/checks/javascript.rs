//! ECMAScript regular expressions and the JavaScript plugin ABI use separate
//! QuickJS contexts. Plan patterns never get a module loader or host functions.
use rquickjs::{CatchResultExt, CaughtError, Context, Function, Runtime};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

pub(crate) fn message(e: CaughtError<'_>) -> String {
    match e {
        CaughtError::Exception(ex) => ex.message().unwrap_or_else(|| ex.to_string()),
        CaughtError::Value(v) => v
            .as_string()
            .and_then(|s| s.to_string().ok())
            .unwrap_or_else(|| format!("{v:?}")),
        CaughtError::Error(err) => err.to_string(),
    }
}
struct Patterns {
    context: Context,
    deadline: Rc<RefCell<Instant>>,
}
impl Patterns {
    fn new() -> Result<Self, String> {
        let rt = Runtime::new().map_err(|e| e.to_string())?;
        rt.set_memory_limit(32 * 1024 * 1024);
        let deadline = Rc::new(RefCell::new(Instant::now() + Duration::from_secs(2)));
        let limit = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > *limit.borrow())));
        let context = Context::full(&rt).map_err(|e| e.to_string())?;
        context.with(|ctx| {
            ctx.eval::<(), _>(
                r#"
            const expressions = new Map();
            function runPattern(pattern, flags, input, mode) {
                const key = JSON.stringify([pattern,flags]);
                let re = expressions.get(key);
                if (!re) {
                    re = new RegExp(pattern,flags);
                    if (expressions.size >= 256) expressions.clear();
                    expressions.set(key,re);
                }
                re.lastIndex = 0;
                if (mode === "check") return "";
                if (mode === "remove") return input.replace(re,"");
                return String(re.test(input));
            }
        "#,
            )
            .catch(&ctx)
            .map_err(message)
        })?;
        Ok(Self { context, deadline })
    }
}
thread_local! {
    static EXPRESSIONS: Result<Patterns,String> = Patterns::new();
}
fn run(pattern: &str, flags: &str, input: &str, mode: &str) -> Result<String, String> {
    EXPRESSIONS.with(|state| {
        let p = state.as_ref().map_err(Clone::clone)?;
        *p.deadline.borrow_mut() = Instant::now() + Duration::from_secs(2);
        p.context.with(|ctx| {
            let f: Function = ctx
                .globals()
                .get("runPattern")
                .catch(&ctx)
                .map_err(message)?;
            f.call((pattern, flags, input, mode))
                .catch(&ctx)
                .map_err(message)
        })
    })
}
pub fn matches(pattern: &str, flags: &str, input: &str) -> Result<bool, String> {
    run(pattern, flags, input, "test").map(|v| v == "true")
}
pub fn check(pattern: &str, flags: &str) -> Result<(), String> {
    run(pattern, flags, "", "check")
        .map(|_| ())
        .map_err(|error| {
            let why = match error.as_str() {
                "unexpected end" if pattern.ends_with('\\') => "\\ at end of pattern",
                "unexpected end" if pattern.contains('[') => "Unterminated character class",
                "expecting ')'" => "Unterminated group",
                "nothing to repeat" => "Nothing to repeat",
                _ => &error,
            };
            format!("Invalid regular expression: /{pattern}/{flags}: {why}")
        })
}
pub fn remove(pattern: &str, input: &str) -> Result<String, String> {
    run(pattern, "g", input, "remove")
}
