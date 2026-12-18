//! A target's nested values are indexed by placement, before any source is printed.
//! A literal field key containing a dot remains one segment.
use super::calls::{Destination, Placement};
use indexmap::{IndexMap, map::Entry};

pub(super) type Object<'a> = IndexMap<&'a str, Node<'a>>;

pub(super) enum Node<'a> {
    Field(usize),
    Object(Object<'a>),
}

#[derive(Default)]
pub(super) struct Layout<'a> {
    pub data: Object<'a>,
    pub contexts: IndexMap<&'a str, Object<'a>>,
    pub columns: IndexMap<&'static str, usize>,
}

impl<'a> Layout<'a> {
    pub fn new(fields: &[Placement<'a>]) -> Result<Self, String> {
        let mut layout = Layout::default();
        for (i, field) in fields.iter().enumerate() {
            let conflict = |other: usize| {
                format!(
                    "fields '{}' and '{}' have conflicting tracker paths",
                    fields[other].key, field.key
                )
            };
            let (mut object, path) = match &field.dest {
                Destination::Column(name) => {
                    if let Some(other) = layout.columns.insert(name, i) {
                        return Err(conflict(other));
                    }
                    continue;
                }
                Destination::Data(path) => (&mut layout.data, path),
                Destination::Entity(alias, path) => {
                    (layout.contexts.entry(*alias).or_default(), path)
                }
            };
            let Some((leaf, parents)) = path.split_last() else {
                return Err(format!("field '{}' has no tracker path", field.key));
            };
            if parents.len() >= 128 {
                return Err(format!(
                    "tracker path of '{}' exceeds 128 segments",
                    field.key
                ));
            }
            for part in parents {
                match object
                    .entry(*part)
                    .or_insert_with(|| Node::Object(Object::default()))
                {
                    Node::Field(previous) => return Err(conflict(*previous)),
                    Node::Object(child) => object = child,
                }
            }
            match object.entry(*leaf) {
                Entry::Vacant(slot) => {
                    slot.insert(Node::Field(i));
                }
                Entry::Occupied(slot) => {
                    let mut node = slot.get();
                    while let Node::Object(children) = node {
                        node = children.first().expect("nonempty tracker branch").1;
                    }
                    if let Node::Field(previous) = node {
                        return Err(conflict(*previous));
                    }
                }
            }
        }
        Ok(layout)
    }
}
