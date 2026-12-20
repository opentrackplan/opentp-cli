//! A deliberately narrow offline view. Adding fields to a live response,
//! a plan or the full export must never expand the HTML disclosure boundary.
use super::Context;

pub(crate) fn available() -> Result<(), String> {
    if cfg!(feature = "embed-ui") {
        Ok(())
    } else {
        Err("generate site needs the embedded UI. Use a release binary or run npm ci and npm run build in ui/ and cargo build --features embed-ui in the repository root".into())
    }
}

#[cfg(not(feature = "embed-ui"))]
pub(super) fn generate(_: &Context<'_>) -> Result<String, String> {
    available().map(|_| unreachable!())
}

#[cfg(feature = "embed-ui")]
pub(super) use html::generate;

#[cfg(feature = "embed-ui")]
mod html {
    use super::Context;
    use crate::{
        config::plan::Plan,
        inspection::protected,
        model::{entries, text},
        resolver::Shape,
    };
    use serde::Serialize;
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    use std::{
        collections::{BTreeMap, HashSet},
        io::{self, Write},
    };

    const LIMIT: usize = 32 * 1024 * 1024;
    const TOO_LARGE: &str =
        "The offline reference exceeds 32 MiB. Select fewer events with --taxonomy or --target.";

    #[derive(Serialize)]
    struct Header<'a> {
        title: &'a str,
        version: &'a str,
        spec: &'a str,
        cli: &'static str,
    }

    #[derive(Serialize)]
    struct Entry<'a> {
        id: String,
        key: &'a str,
        status: &'a str,
        taxonomy: BTreeMap<&'a str, &'a Value>,
    }

    #[derive(Serialize)]
    struct Target<'a> {
        id: String,
        name: &'a str,
    }

    #[derive(Serialize)]
    struct Version<'a> {
        id: String,
        name: Option<&'a str>,
        current: bool,
        deprecated: bool,
        fields: Vec<Field<'a>>,
    }

    #[derive(Serialize)]
    struct Field<'a> {
        name: &'a str,
        #[serde(rename = "typeId", skip_serializing_if = "Option::is_none")]
        type_id: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<&'a str>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        members: Vec<Member<'a>>,
        kind: &'a str,
        item: Option<&'a str>,
        required: bool,
        protected: bool,
        constraints: Vec<&'static str>,
        dictionary: Option<Dictionary<'a>>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Member<'a> {
        path: Vec<String>,
        kind: &'a str,
        type_id: Option<&'a str>,
        title: Option<&'a str>,
        required: bool,
    }

    #[derive(Serialize)]
    struct Dictionary<'a> {
        name: &'a str,
        kind: &'a str,
    }

    fn fields<'a>(plan: &'a Plan, shape: &'a Shape<'_>) -> Vec<Field<'a>> {
        shape
            .fields
            .iter()
            .map(|(&name, effective)| {
                let field = &*effective.field;
                let item = &field["items"];
                let december = plan.profile() == crate::Spec::December;
                let private = protected(field)
                    || effective.base.is_some_and(|b| protected(&b.field))
                    || effective.event.is_some_and(protected);
                let mut members = Vec::new();
                if december {
                    crate::type_info::children(field, &mut vec![], &mut |child, path| {
                        if !path.is_empty() {
                            members.push(Member {
                                path: path.to_vec(),
                                kind: text(&child["type"]),
                                type_id: child["typeId"].as_str(),
                                title: child["title"].as_str().filter(|_| !private),
                                required: child["required"] == true || child.get("value").is_some(),
                            })
                        }
                    });
                }
                let mut constraints = Vec::new();
                for (key, label) in [
                    ("value", "fixed"),
                    ("enum", "enum"),
                    ("dict", if december { "enum" } else { "dictionary" }),
                    ("template", "template"),
                    ("pattern", "pattern"),
                    ("format", "format"),
                    ("minimum", "minimum"),
                    ("maximum", "maximum"),
                    ("minLength", "min length"),
                    ("maxLength", "max length"),
                    ("minItems", "min items"),
                    ("maxItems", "max items"),
                    ("checks", "checks"),
                ] {
                    if field.get(key).is_some() || item.get(key).is_some() {
                        constraints.push(label);
                    }
                }
                let dictionary = field["dict"]
                    .as_str()
                    .or_else(|| item["dict"].as_str())
                    .filter(|_| !december)
                    .map(|name| Dictionary {
                        name,
                        kind: plan.dict_types.get(name).map_or("", String::as_str),
                    });
                Field {
                    name,
                    type_id: field["typeId"].as_str(),
                    title: field["title"].as_str().filter(|_| december && !private),
                    members,
                    kind: text(&field["type"]),
                    item: item["type"].as_str(),
                    required: shape.required(field),
                    protected: private,
                    constraints,
                    dictionary,
                }
            })
            .collect()
    }

    // Hash length-prefixed components so arbitrary labels never become routes.
    fn identity(seen: &mut HashSet<String>, components: &[&str]) -> Result<String, String> {
        let mut h = Sha256::new();
        for part in components {
            h.update((part.len() as u64).to_be_bytes());
            h.update(part.as_bytes());
        }
        let id = format!("{:x}", h.finalize())[..24].to_owned();
        if !seen.insert(id.clone()) {
            return Err("Duplicate reference identity".into());
        }
        Ok(id)
    }

    // Bound the escaped output itself. Keep at most one resolved version alive
    // while serializing, even for thousands of events sharing the same fields.
    struct Page {
        bytes: Vec<u8>,
        limit: usize,
    }
    impl Write for Page {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > self.limit - self.bytes.len() {
                return Err(io::Error::other(TOO_LARGE));
            }
            self.bytes.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    struct Safe;
    impl serde_json::ser::Formatter for Safe {
        fn write_string_fragment<W: ?Sized + Write>(
            &mut self,
            out: &mut W,
            value: &str,
        ) -> io::Result<()> {
            let mut start = 0;
            for (i, c) in value.char_indices() {
                let escape = match c {
                    '<' => "\\u003c",
                    '>' => "\\u003e",
                    '&' => "\\u0026",
                    '\u{2028}' => "\\u2028",
                    '\u{2029}' => "\\u2029",
                    _ => continue,
                };
                out.write_all(&value.as_bytes()[start..i])?;
                out.write_all(escape.as_bytes())?;
                start = i + c.len_utf8();
            }
            out.write_all(&value.as_bytes()[start..])
        }
    }
    impl Page {
        fn push(&mut self, s: &str) -> Result<(), String> {
            self.write_all(s.as_bytes()).map_err(|e| e.to_string())
        }
        fn value(&mut self, v: impl Serialize) -> Result<(), String> {
            v.serialize(&mut serde_json::Serializer::with_formatter(self, Safe))
                .map_err(|e| e.to_string())
        }
    }

    pub(in crate::generators) fn generate(ctx: &Context<'_>) -> Result<String, String> {
        let (start, end) = std::str::from_utf8(&crate::bundle::TEMPLATE)
            .expect("verified UTF-8 site template")
            .split_once("<!--OPENTP_DATA-->")
            .ok_or("Missing site template marker")?;
        let plan = ctx.plan;
        let info = &plan.config["info"];
        let mut seen = HashSet::new();
        let mut page = Page {
            bytes: Vec::new(),
            limit: LIMIT,
        };
        page.push(start)?;
        page.push("{\"info\":")?;
        page.value(Header {
            title: text(&info["title"]),
            version: text(&info["version"]),
            spec: plan.profile().version(),
            cli: crate::VERSION,
        })?;
        page.push(",\"events\":[")?;
        for (i, event) in ctx.events.iter().enumerate() {
            if i > 0 {
                page.push(",")?;
            }
            page.push("{\"entry\":")?;
            page.value(Entry {
                id: identity(&mut seen, &[&event.key])?,
                key: &event.key,
                status: event.raw()["lifecycle"]["status"]
                    .as_str()
                    .unwrap_or("active"),
                taxonomy: entries(&event.taxonomy)
                    .filter(|(k, _)| plan.defs().get(k).is_some())
                    .map(|(k, v)| (k.as_str(), v))
                    .collect(),
            })?;
            page.push(",\"payload\":[")?;
            for (j, target) in plan
                .view()
                .event(event)
                .targets()
                .filter(|t| ctx.options["target"].as_str().is_none_or(|id| id == t.id()))
                .enumerate()
            {
                if j > 0 {
                    page.push(",")?;
                }
                page.push("{\"target\":")?;
                page.value(Target {
                    id: identity(&mut seen, &[&event.key, target.id()])?,
                    name: target.id(),
                })?;
                page.push(",\"versions\":[")?;
                for (k, shape) in target.versions().enumerate() {
                    if k > 0 {
                        page.push(",")?;
                    }
                    page.value(Version {
                        id: identity(
                            &mut seen,
                            &[&event.key, target.id(), shape.id().unwrap_or_default()],
                        )?,
                        name: shape.id(),
                        current: shape.current(),
                        deprecated: shape.deprecated,
                        fields: fields(plan, &shape),
                    })?;
                }
                page.push("]}")?;
            }
            page.push("]}")?;
        }
        page.push("]}")?;
        page.push(end)?;
        String::from_utf8(page.bytes).map_err(|e| e.to_string())
    }

    #[cfg(test)]
    #[test]
    fn escaped_output_is_bounded_and_routes_are_unambiguous() {
        let mut page = Page {
            bytes: Vec::new(),
            limit: 32,
        };
        page.value("<>&\u{2028}\u{2029}").unwrap();
        assert_eq!(page.bytes, br#""\u003c\u003e\u0026\u2028\u2029""#);
        assert!(page.push("x").unwrap_err().contains("--target"));
        let mut seen = HashSet::new();
        identity(&mut seen, &["a", "bc"]).unwrap();
        identity(&mut seen, &["ab", "c"]).unwrap();
        assert!(identity(&mut seen, &["a", "bc"]).is_err());
    }
}
