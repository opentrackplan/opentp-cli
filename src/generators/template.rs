use super::Context;
use crate::{config::files::absolute, model::array};
use regex::{Captures, Regex};
use serde_json::{Value, json};
use std::{borrow::Cow, fs, path::Path, sync::LazyLock};

struct Scope<'a> {
    root: &'a Value,
    item: Option<(usize, &'a Value)>,
}
impl Scope<'_> {
    fn get(&self, key: &str) -> Cow<'_, Value> {
        let mut path = key.split('.');
        let name = path.next().unwrap();
        let mut cur = match self.item {
            Some((i, _)) if name == "@index" => return Cow::Owned(json!(i)),
            Some((_, v)) if name == "@item" => v,
            Some((_, v)) => v.get(name).unwrap_or(&self.root[name]),
            _ => &self.root[name],
        };
        for part in path {
            cur = match cur {
                Value::Array(a) if part == "length" => return Cow::Owned(json!(a.len())),
                Value::String(s) if part == "length" => {
                    return Cow::Owned(json!(s.encode_utf16().count()));
                }
                Value::Array(a) => part
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| a.get(i))
                    .unwrap_or(&Value::Null),
                o => &o[part],
            }
        }
        Cow::Borrowed(cur)
    }
    fn render(&self, source: &str) -> String {
        static EACH: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?s)\{\{#each\s+([a-zA-Z0-9_]+(?:\.[a-zA-Z0-9_]+)*)\}\}(.*?)\{\{/each\}\}")
                .unwrap()
        });
        static IF: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?s)\{\{#if\s+([a-zA-Z0-9_]+(?:\.[a-zA-Z0-9_]+)*)\}\}(.*?)\{\{/if\}\}")
                .unwrap()
        });
        static VAR: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\{\{([a-zA-Z0-9_]+(?:\.[a-zA-Z0-9_]+)*|@[a-zA-Z0-9_]+)\}\}").unwrap()
        });
        let loops = EACH.replace_all(source, |c: &Captures| {
            array(&self.get(&c[1]))
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    Scope {
                        root: self.root,
                        item: Some((i, item)),
                    }
                    .render(&c[2])
                })
                .collect::<String>()
        });
        let blocks = IF.replace_all(&loops, |c: &Captures| {
            let v = self.get(&c[1]);
            if v.is_null() || *v == false || *v == "" || v.as_f64() == Some(0.0) {
                String::new()
            } else {
                self.render(&c[2])
            }
        });
        VAR.replace_all(&blocks, |c: &Captures| match self.get(&c[1]).as_ref() {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            x => crate::model::numbers::literal(x),
        })
        .into_owned()
    }
}
pub(super) fn generate(ctx: &Context) -> Result<String, String> {
    let file = ctx.options["file"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Template generator requires --file option")?;
    let path = absolute(Path::new(file));
    if !path.exists() {
        return Err(format!("Template file not found: {}", path.display()));
    }
    let template = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut data = ctx.export();
    data["tracker"] = ctx.tracker.clone();
    data["config"] = ctx.plan.source_config().clone();
    Ok(Scope {
        root: &data,
        item: None,
    }
    .render(&template))
}
