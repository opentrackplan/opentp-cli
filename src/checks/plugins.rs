use super::javascript::message;
use crate::{
    cli::{Command, Options},
    diagnostics::Log,
    model::strings,
};
use rquickjs::{
    CatchResultExt, Context, Ctx, Error, Function, Module, Object as JsObject, Promise, Runtime,
    loader::{ImportAttributes, Loader, Resolver},
    module::Declared,
};
use serde_json::Value;
use std::{collections::HashMap, fs, path::Path};

/// Resolution is relative to the importing module. The plan's current working
/// directory is never used to look up dependencies of a trusted plugin.
fn resolve(base: &str, name: &str) -> Option<String> {
    if let Some(builtin) = super::builtins::resolve(name) {
        return Some(builtin);
    }
    let parent = Path::new(base).parent().unwrap_or(Path::new("."));
    if base.is_empty() && !Path::new(name).is_absolute() {
        return None;
    }
    let candidates = if Path::new(name).is_absolute() || name.starts_with('.') {
        vec![parent.join(name)]
    } else {
        parent
            .ancestors()
            .map(|p| p.join("node_modules").join(name))
            .collect()
    };
    for file in candidates {
        let mut paths = vec![
            file.clone(),
            file.with_extension("js"),
            file.with_extension("json"),
        ];
        if file.is_dir() {
            if let Some(pkg) = package(&file) {
                for key in ["module", "main"] {
                    if let Some(v) = pkg[key].as_str() {
                        paths.push(file.join(v))
                    }
                }
            }
            paths.push(file.join("index.js"));
        }
        if let Some(path) = paths.iter().find(|f| f.is_file()) {
            return Some(path.canonicalize().ok()?.to_string_lossy().into_owned());
        }
    }
    None
}
fn package(dir: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(dir.join("package.json")).ok()?).ok()
}

struct ModuleFiles;
impl Resolver for ModuleFiles {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        resolve(base, name).ok_or_else(|| Error::new_resolving(base, name))
    }
}
impl Loader for ModuleFiles {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        if let Some(code) = super::builtins::source(name) {
            return Module::declare(ctx.clone(), name, code);
        }
        let text = fs::read_to_string(name)
            .map_err(|e| Error::new_loading_message(name, e.to_string()))?;
        let path = Path::new(name);
        let mode = path.ancestors().skip(1).find_map(package);
        let common = match path.extension().and_then(|v| v.to_str()) {
            Some("cjs" | "json") => true,
            Some("mjs") => false,
            _ => match mode.as_ref().and_then(|p| p["type"].as_str()) {
                Some("module") => false,
                Some("commonjs") => true,
                _ => text.contains("module.exports") || text.contains("exports."),
            },
        };
        let src = if common {
            let spec = Value::String(name.into());
            format!("export default globalThis.__require({spec},{spec});")
        } else {
            text
        };
        Module::declare(ctx.clone(), name, src)
    }
}

fn context() -> Result<Context, String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_loader(ModuleFiles, ModuleFiles);
    let ctx = Context::full(&runtime).map_err(|e| e.to_string())?;
    ctx.with(|ctx| {
        let init = || -> rquickjs::Result<()> {
            let g = ctx.globals();
            g.set(
                "__print",
                Function::new(ctx.clone(), |s: String| eprint!("{s}"))?,
            )?;
            g.set(
                "__cwd",
                Function::new(ctx.clone(), || {
                    std::env::current_dir()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })?,
            )?;
            g.set(
                "__environment",
                Function::new(ctx.clone(), || {
                    serde_json::to_string(
                        &std::env::vars_os()
                            .filter_map(|(k, v)| {
                                Some((k.into_string().ok()?, v.into_string().ok()?))
                            })
                            .collect::<HashMap<_, _>>(),
                    )
                    .unwrap_or_default()
                })?,
            )?;
            g.set(
                "__read",
                Function::new(ctx.clone(), |p: String| {
                    fs::read_to_string(&p).map_err(|e| Error::new_loading_message(p, e.to_string()))
                })?,
            )?;
            g.set(
                "__resolve",
                Function::new(ctx.clone(), |p: String, n: String| resolve(&p, &n))?,
            )?;
            g.set(
                "__dirnameOf",
                Function::new(ctx.clone(), |p: String| {
                    Path::new(&p)
                        .parent()
                        .unwrap_or(Path::new("."))
                        .to_string_lossy()
                        .into_owned()
                })?,
            )?;
            ctx.eval::<(), _>(include_str!("host.js"))?;
            ctx.eval::<(), _>(include_str!("registry.js"))?;
            super::builtins::install(&ctx)?;
            Ok(())
        };
        init().catch(&ctx).map_err(message)
    })?;
    Ok(ctx)
}

// Run queued microtasks first. If an awaited promise is waiting for a timer,
// advance to the next deadline and resume the JS queue.
fn finish<'js, T: rquickjs::FromJs<'js>>(
    ctx: &Ctx<'js>,
    promise: Promise<'js>,
) -> rquickjs::Result<T> {
    loop {
        match promise.finish() {
            Err(Error::WouldBlock) => {
                let tick: Function = ctx.globals().get("__tick")?;
                if !tick.call::<_, bool>(())? {
                    return Err(Error::WouldBlock);
                }
            }
            result => return result,
        }
    }
}

#[derive(Clone)]
enum Host {
    Embedded(Context),
    External(std::rc::Rc<std::cell::RefCell<super::runtime::Runtime>>),
}

#[derive(Clone, Default)]
pub struct Plugins {
    js: Option<Host>,
    methods: HashMap<&'static str, Vec<String>>,
    pub skipped_checks: bool,
}
impl Plugins {
    pub fn from_options(
        o: &Options,
        settings: &Value,
        base: &Path,
        log: Log,
    ) -> Result<Self, String> {
        let mut plugins = Self::default();
        let mut dirs = vec![("keygen", "factory", o.external_transforms.clone())];
        if o.command == Command::Generate {
            dirs.push(("generate", "generate", o.external_generators.clone()));
        } else {
            dirs.push(("checks", "validate", o.external_rules.clone()));
        }
        let mut skipped = Vec::new();
        for (section, _, paths) in &mut dirs {
            for dir in strings(&settings[*section]["plugins"]) {
                if !o.allow_plugins {
                    plugins.skipped_checks |= *section == "checks";
                    skipped.push(dir);
                    continue;
                }
                let path = crate::config::files::clean(&base.join(dir));
                if !path.is_dir() {
                    return Err(format!(
                        "opentp.cli.yaml: {section}.plugins: directory not found: {}",
                        path.display()
                    ));
                }
                paths.push(path)
            }
        }
        if !skipped.is_empty() {
            log.warn(format!("opentp.cli.yaml names plugins ({}); they were not loaded: pass --allow-plugins or set OPENTP_ALLOW_PLUGINS=1",skipped.join(", ")));
        }
        for (_, kind, paths) in dirs {
            for dir in paths {
                plugins.load(kind, &dir)?
            }
        }
        Ok(plugins)
    }
    pub fn load(&mut self, kind: &'static str, dir: &Path) -> Result<(), String> {
        let plugin = match kind {
            "validate" => "rule",
            "generate" => "generator",
            "factory" => "transform",
            _ => return Err("Unknown plugin type".into()),
        };
        let path = std::path::absolute(dir).map_err(|e| e.to_string())?;
        if !path.is_dir() {
            return Err(format!(
                "External {plugin}s directory not found: {}",
                path.display()
            ));
        }
        if self.js.is_none() {
            self.js = Some(match super::runtime::Runtime::requested()? {
                Some(runtime) => Host::External(std::rc::Rc::new(std::cell::RefCell::new(runtime))),
                None => Host::Embedded(context()?),
            });
        }
        let mut entries = fs::read_dir(path)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let file = entry.path().join("index.js");
            if !file.is_file() {
                continue;
            }
            let loaded = match self.js.as_ref().expect("initialized host") {
                Host::External(runtime) => runtime.borrow_mut().request(serde_json::json!({
                    "op":"load","kind":kind,"file":file,"folder":entry.file_name().to_string_lossy()
                })).map(|v|v.as_str().unwrap_or_default().to_owned()),
                Host::Embedded(context) => context.with(|ctx| {
                let register = || -> rquickjs::Result<String> {
                    let ns: JsObject =
                        finish(&ctx,Module::import(&ctx, file.to_string_lossy().into_owned())?)?;
                    let func: Function = ctx.globals().get("__register")?;
                    func.call((kind, entry.file_name().to_string_lossy().into_owned(), ns))
                };
                register().catch(&ctx).map_err(message)
            })};
            match loaded {
                Ok(name) if !name.is_empty() => {
                    let methods = self.methods.entry(kind).or_default();
                    if !methods.contains(&name) {
                        methods.push(name)
                    }
                }
                Err(e) => eprintln!(
                    "Failed to load external {plugin} from {}: {e}",
                    file.display()
                ),
                _ => (),
            }
        }
        Ok(())
    }
    pub fn names(&self, kind: &str) -> &[String] {
        self.methods
            .get(kind)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub fn has(&self, kind: &str, name: &str) -> bool {
        self.names(kind).iter().any(|n| n == name)
    }
    pub fn call(&self, kind: &str, name: &str, args: Value) -> Result<Value, String> {
        let js = self.js.as_ref().ok_or("Plugins have not been loaded")?;
        let context = match js {
            Host::External(runtime) => {
                return runtime.borrow_mut().request(serde_json::json!({
                    "op":"call","kind":kind,"name":name,"args":args
                }));
            }
            Host::Embedded(context) => context,
        };
        let result = context.with(|ctx| {
            let run = || -> rquickjs::Result<String> {
                let f: Function = ctx.globals().get("__call")?;
                let promise: Promise = f.call((kind, name, args.to_string()))?;
                finish(&ctx, promise)
            };
            run().catch(&ctx).map_err(message)
        })?;
        serde_json::from_str(&result).map_err(|e| e.to_string())
    }
}
