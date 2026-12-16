use super::{Context, Rendered, fields::event_doc, names::method_segments, property_key};
use indexmap::{IndexMap, map::Entry};

#[derive(Default)]
pub(super) struct Tree(IndexMap<String, Node>);
enum Node {
    Expr(String),
    Object(Tree),
}
impl Tree {
    pub fn place(&mut self, segments: &[&str], expr: String, at: &str) -> Result<(), String> {
        let Some((head, tail)) = segments.split_first() else {
            return Ok(());
        };
        let entry = self.0.entry((*head).to_owned());
        if tail.is_empty() {
            match entry {
                Entry::Vacant(slot) => {
                    slot.insert(Node::Expr(expr));
                    Ok(())
                }
                Entry::Occupied(_) => Err(format!("{at}: two fields at the same path")),
            }
        } else {
            match entry.or_insert_with(|| Node::Object(Self::default())) {
                Node::Expr(_) => Err(format!("{at}: a field path lies inside another")),
                Node::Object(child) => child.place(tail, expr, at),
            }
        }
    }
    pub fn render(&self, indent: &str) -> String {
        if self.0.is_empty() {
            return "{}".into();
        }
        let mut out = "{\n".to_owned();
        let inner = format!("{indent}  ");
        for (key, value) in &self.0 {
            out.push_str(&inner);
            out.push_str(&property_key(key, true));
            out.push_str(": ");
            match value {
                Node::Object(tree) => out.push_str(&tree.render(&inner)),
                Node::Expr(expr) => out.push_str(expr),
            }
            out.push_str(",\n");
        }
        out + indent + "}"
    }
}

#[derive(Default)]
pub(super) struct Analytics<'a>(IndexMap<String, Method<'a>>);
struct Method<'a> {
    source: &'a Rendered<'a>,
    children: Option<Analytics<'a>>,
}
impl<'a> Analytics<'a> {
    pub fn add(&mut self, item: &'a Rendered<'a>) -> Result<(), String> {
        let key = &item.event.key;
        let parts = method_segments(key)?;
        let mut level = self;
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let slot = level.0.entry(part.clone());
            let branch = match slot {
                Entry::Occupied(slot) => {
                    let existing = slot.into_mut();
                    if last || existing.children.is_none() {
                        let path = parts[..=i].join(".");
                        return Err(format!(
                            "Events '{}' and '{key}': '{path}' is both a method and a group of the analytics object",
                            existing.source.event.key
                        ));
                    }
                    existing
                }
                Entry::Vacant(slot) => slot.insert(Method {
                    source: item,
                    children: (!last).then(Self::default),
                }),
            };
            if last {
                break;
            }
            level = branch.children.as_mut().unwrap();
        }
        Ok(())
    }
    pub fn render(&self, ctx: &Context, indent: &str) -> String {
        let mut out = String::new();
        for (part, method) in &self.0 {
            let prop = property_key(part, true);
            if let Some(children) = &method.children {
                let body = children.render(ctx, &format!("{indent}  "));
                out.push_str(&format!("{indent}{prop}: {{\n{body}{indent}}},\n"))
            } else {
                let item = method.source;
                let doc = event_doc(item.event, ctx, indent);
                let opt = if item.optional { "?" } else { "" };
                let app = if item.uses_app { ", app()" } else { "" };
                let (params, args) = if let Some(ty) = &item.params {
                    (format!("params{opt}: {ty}"), ", params")
                } else {
                    (String::new(), "")
                };
                out.push_str(&format!(
                    "{doc}{indent}{prop}: ({params}) => {}(tracker{args}{app}),\n",
                    item.function
                ));
            }
        }
        out
    }
}
