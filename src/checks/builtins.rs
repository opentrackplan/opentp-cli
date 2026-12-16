//! Host functions are installed only for user-enabled plugins. Both module
//! loaders share the same exports so CJS and ESM dependencies can interoperate.
use crate::config::files::{absolute, clean};
use rquickjs::{Ctx, Error, Function, Result, TypedArray};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn exports(name: &str) -> Option<&'static str> {
    match name {
        "buffer" => Some("Buffer"),
        "timers" => Some("setTimeout, clearTimeout, setImmediate, clearImmediate"),
        "timers/promises" => Some("setTimeout, setImmediate"),
        "fs" => Some(
            "existsSync, readFileSync, writeFileSync, appendFileSync, mkdirSync, readdirSync, statSync, realpathSync, promises",
        ),
        "fs/promises" => Some("readFile, writeFile, appendFile, mkdir, readdir, stat, realpath"),
        "path" => Some(
            "resolve, normalize, join, relative, dirname, basename, extname, isAbsolute, sep, delimiter",
        ),
        "process" => Some("env, cwd, stdout, stderr, platform, arch, pid"),
        "os" => Some("homedir, tmpdir, platform, arch, EOL"),
        _ => None,
    }
}
pub(super) fn resolve(name: &str) -> Option<String> {
    let spec = name.strip_prefix("node:").unwrap_or(name);
    exports(spec).map(|_| format!("node:{spec}"))
}
pub(super) fn source(name: &str) -> Option<String> {
    let spec = name.strip_prefix("node:")?;
    let list = exports(spec)?;
    Some(format!(
        "const api=globalThis.__builtin('{spec}');export default api;export const {{ {list} }}=api;"
    ))
}
fn path_call(op: &str, items: Vec<String>) -> String {
    let first = items.first().map(Path::new).unwrap_or(Path::new(""));
    let path = match op {
        "resolve" => absolute(&items.iter().collect::<PathBuf>()),
        "relative" => crate::config::files::relative(
            first,
            items.get(1).map(Path::new).unwrap_or(Path::new("")),
        ),
        "join" => clean(&PathBuf::from(items.join(std::path::MAIN_SEPARATOR_STR))),
        "dirname" => {
            return first
                .parent()
                .and_then(Path::to_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(if first.has_root() {
                    std::path::MAIN_SEPARATOR_STR
                } else {
                    "."
                })
                .into();
        }
        "basename" => {
            return first
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
        }
        "extname" => {
            return first
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default();
        }
        "absolute" => return first.is_absolute().to_string(),
        _ => clean(first),
    };
    path.to_string_lossy().into_owned()
}
fn fs_call(op: &str, path: &str, data: &str) -> io::Result<Value> {
    let file = Path::new(path);
    match op {
        "exists" => return Ok(json!(file.exists())),
        "read" => return Ok(json!(String::from_utf8_lossy(&fs::read(file)?))),
        "mkdir" if data == "recursive" => fs::create_dir_all(file)?,
        "mkdir" => fs::create_dir(file)?,
        "realpath" => return Ok(json!(fs::canonicalize(file)?)),
        "readdir" => {
            let mut list = fs::read_dir(file)?
                .map(|e| Ok(e?.file_name().to_string_lossy().into_owned()))
                .collect::<io::Result<Vec<String>>>()?;
            list.sort();
            return Ok(json!(list));
        }
        "stat" => {
            let m = file.metadata()?;
            return Ok(
                json!({"size":m.len(),"isFile":m.is_file(),"isDirectory":m.is_dir(),"mtimeMs":m.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()}),
            );
        }
        _ => return Err(io::Error::other("Unsupported operation")),
    }
    Ok(Value::Null)
}
fn bytes(ctx: Ctx<'_>, file: String) -> Result<TypedArray<'_, u8>> {
    let data = fs::read(&file).map_err(|e| Error::new_loading_message(file, e.to_string()))?;
    TypedArray::new(ctx, data)
}
fn encode(ctx: Ctx<'_>, text: String) -> Result<TypedArray<'_, u8>> {
    TypedArray::new(ctx, text.into_bytes())
}
fn write(path: String, bytes: Vec<u8>, flag: String) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    match flag.as_str() {
        "w" => options.truncate(true).create(true),
        "wx" => options.create_new(true),
        "a" => options.append(true).create(true),
        "ax" => options.append(true).create_new(true),
        _ => {
            return Err(Error::new_loading_message(
                path,
                format!("unsupported write flag: {flag}"),
            ));
        }
    };
    options
        .open(&path)
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| Error::new_loading_message(path, e.to_string()))
}
pub(super) fn install(ctx: &Ctx) -> Result<()> {
    let g = ctx.globals();
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        s => s,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        s => s,
    };
    let home = std::env::home_dir();
    g.set(
        "__sleep",
        Function::new(ctx.clone(), |ms: u32| {
            std::thread::sleep(std::time::Duration::from_millis(ms as u64))
        })?,
    )?;
    g.set("__bytes", Function::new(ctx.clone(), bytes)?)?;
    g.set("__encode", Function::new(ctx.clone(), encode)?)?;
    g.set(
        "__decode",
        Function::new(ctx.clone(), |data: Vec<u8>| {
            String::from_utf8_lossy(&data).into_owned()
        })?,
    )?;
    g.set("__write", Function::new(ctx.clone(), write)?)?;
    g.set("__host",json!({"platform":platform,"arch":arch,"pid":std::process::id(),"home":home,"tmp":std::env::temp_dir()}).to_string())?;
    g.set(
        "__path",
        Function::new(ctx.clone(), |op: String, items: Vec<String>| {
            path_call(&op, items)
        })?,
    )?;
    g.set(
        "__fs",
        Function::new(ctx.clone(), |op: String, path: String, data: String| {
            match fs_call(&op, &path, &data) {
                Ok(value) => json!({"value":value}),
                Err(err) => json!({"error":format!("{op} '{path}': {err}")}),
            }
            .to_string()
        })?,
    )?;
    ctx.eval::<(), _>(include_str!("builtins.js"))
}
