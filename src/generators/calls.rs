//! One target's current methods, with no language-specific expressions.
use super::{Context, layout::Layout};
use crate::{
    model::{Dictionaries, Event, array, display, entries, numbers, strings, text},
    resolver::{Shape, layers::target_ids},
};
use serde_json::{Value, json};
use std::borrow::Cow;

fn pick_target<'a>(ctx: &'a Context) -> Result<&'a str, String> {
    let all = target_ids(&ctx.plan.config);
    let list = if all.is_empty() {
        "none".to_owned()
    } else {
        all.iter().copied().collect::<Vec<_>>().join(", ")
    };
    if let Some(want) = ctx.options.get("target") {
        if let Some(name) = want.as_str().filter(|s| all.contains(s)) {
            return Ok(name);
        }
        return Err(format!(
            "Unknown target '{}' (targets: {list})",
            display(want)
        ));
    }
    match all.len() {
        0 => Err("The plan has no targets (spec.events.payload.targets.all)".into()),
        1 => Ok(all[0]),
        _ => Err(format!(
            "The plan has several targets: choose one with --target ({list})"
        )),
    }
}

pub(super) fn values<'a>(def: &'a Value, dicts: &'a Dictionaries) -> Option<&'a [Value]> {
    let values = array(&def["enum"]);
    if !values.is_empty() {
        Some(values)
    } else {
        dicts
            .get(def["dict"].as_str()?)
            .map(Vec::as_slice)
            .filter(|v| !v.is_empty())
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub(super) enum Mode {
    Generic,
    SelfDescribing,
    Structured,
}

pub(super) enum Source {
    Param,
    Fixed(Value),
    App,
}

pub(super) enum Destination<'a> {
    Data(Vec<&'a str>),
    Entity(&'a str, Vec<&'a str>),
    Column(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Cast {
    Identity,
    Text,
    Number,
}

pub(super) struct Placement<'a> {
    pub key: &'a str,
    pub def: Cow<'a, Value>,
    pub required: bool,
    pub source: Source,
    pub dest: Destination<'a>,
    pub cast: Cast,
}

pub(super) struct Method<'a> {
    pub event: &'a Event,
    pub wire_name: String,
    pub members: Value,
    pub fields: Vec<Placement<'a>>,
    pub layout: Layout<'a>,
}

pub(super) struct CallPlan<'a> {
    pub provider: &'a str,
    pub target: &'a str,
    pub binding: &'a Value,
    pub mode: Mode,
    pub app: Vec<(&'a str, &'a Value)>,
    pub methods: Vec<Method<'a>>,
}

fn column_name(column: &str) -> Option<&'static str> {
    match column {
        "se_category" => Some("category"),
        "se_action" => Some("action"),
        "se_label" => Some("label"),
        "se_property" => Some("property"),
        "se_value" => Some("value"),
        _ => None,
    }
}

fn cast_for(dest: &Destination, def: &Value, dicts: &Dictionaries) -> Cast {
    match dest {
        Destination::Column("value")
            if !matches!(text(&def["type"]), "integer" | "number")
                && !values(def, dicts).is_some_and(|v| v.iter().all(Value::is_number)) =>
        {
            Cast::Number
        }
        Destination::Column("value") => Cast::Identity,
        Destination::Column(_)
            if def["type"] != "string"
                && !values(def, dicts).is_some_and(|v| v.iter().all(Value::is_string)) =>
        {
            Cast::Text
        }
        _ => Cast::Identity,
    }
}

fn fixed(v: &Value, dest: &Destination) -> Result<Value, String> {
    Ok(match dest {
        Destination::Column("value") => {
            let n = match v {
                Value::Null | Value::Bool(false) => 0.,
                Value::Bool(true) => 1.,
                _ => numbers::parse(&display(v)).ok_or_else(|| {
                    format!("The fixed value {v} of atomic.se_value is no number")
                })?,
            };
            numbers::number(n)
        }
        Destination::Column(_) => json!(display(v)),
        _ => v.clone(),
    })
}

impl<'a> CallPlan<'a> {
    pub fn new(ctx: &'a Context<'a>, language: &str) -> Result<Self, String> {
        let target = pick_target(ctx)?;
        let base = &ctx.plan.bases[target].fields;
        let binding = &ctx.tracker[target];
        let provider = super::providers::select(binding, ctx.plan.profile(), language, target)?;
        let mode = if binding.is_null() || binding["type"] == "generic" || !provider.is_empty() {
            Mode::Generic
        } else if binding["type"] != "snowplow" {
            return Err(format!(
                "Tracker type {} is not supported by the {language} generator yet (supported: snowplow, generic)",
                text(&binding["type"])
            ));
        } else if binding["structured"] == true {
            Mode::Structured
        } else if !binding["event"].is_string() {
            return Err("A Snowplow binding needs tracker.event (self-describing events) or tracker.structured: true (structured events) in opentp.cli.yaml".into());
        } else {
            Mode::SelfDescribing
        };
        let mut app = Vec::new();
        for (field, entry) in entries(&binding["fields"]) {
            if entry["setBy"] == "app"
                && (mode == Mode::Generic || entry["segments"][0] != "atomic")
            {
                app.push((
                    field.as_str(),
                    base.get(field)
                        .map(|item| &item.field)
                        .unwrap_or(&Value::Null),
                ));
            }
        }
        let mut plan = Self {
            provider,
            target,
            binding,
            mode,
            app,
            methods: Vec::new(),
        };
        for &event in ctx.events {
            if let Some(view) = ctx.plan.view().event(event).target(target) {
                let mut fields = plan.place(event, view.current()?, &ctx.plan.dicts)?;
                let route = &binding["routes"][&event.key];
                let members = crate::config::tracker::members::compile(&route["members"])?;
                let wire_name = if provider.is_empty() {
                    event.key.clone()
                } else {
                    super::providers::prepare(provider, &mut fields, route, &members).map_err(
                        |why| {
                            format!(
                                "{provider} {language} event '{}' on target {target}: {why}",
                                event.key
                            )
                        },
                    )?
                };
                let layout = Layout::new(&fields)
                    .map_err(|why| format!("Event '{}' on target {target}: {why}", event.key))?;
                plan.methods.push(Method {
                    event,
                    wire_name,
                    members,
                    fields,
                    layout,
                });
            }
        }
        Ok(plan)
    }

    fn place(
        &self,
        event: &'a Event,
        mut shape: Shape<'a>,
        dicts: &Dictionaries,
    ) -> Result<Vec<Placement<'a>>, String> {
        let mut fields = Vec::new();
        let at = format!("Event '{}' on target {}", event.key, self.target);
        let placed = &self.binding["events"][&event.key];
        let mut missing = vec!["se_category", "se_action"];
        for (key, item) in std::mem::take(&mut shape.fields) {
            let entry = placed.get(key).or_else(|| self.binding["fields"].get(key));
            let (entry, path) = match entry {
                Some(e) => (e, strings(&e["segments"]).collect::<Vec<_>>()),
                None if self.binding.is_null() => (&Value::Null, vec![key]),
                None => return Err(format!("{at}: field '{key}' has no tracker path")),
            };
            let app = entry["setBy"] == "app";
            if entry["setBy"] == "tracker"
                || (app && self.mode != Mode::Generic && path.first() == Some(&"atomic"))
            {
                continue;
            }
            let mut required = shape.required(&item.field);
            let dest = match (self.mode, path.as_slice()) {
                (Mode::Generic, _) => Destination::Data(path),
                (_, ["atomic", col]) => {
                    let Some(name) = column_name(col).filter(|_| self.mode == Mode::Structured)
                    else {
                        return Err(format!(
                            "{at}: field '{key}' travels in atomic.{col}, which a tracking call cannot set per event (mark it setBy in the tracker binding of opentp.cli.yaml)"
                        ));
                    };
                    if matches!(name, "category" | "action") {
                        required = true;
                        missing.retain(|v| v != col);
                    }
                    Destination::Column(name)
                }
                (_, ["contexts", alias, tail @ ..]) => Destination::Entity(alias, tail.to_vec()),
                (Mode::Structured, ["event", ..]) => {
                    return Err(format!(
                        "{at}: field '{key}' travels in event.*, which structured events (tracker.structured) do not have"
                    ));
                }
                (_, ["event", tail @ ..]) => Destination::Data(tail.to_vec()),
                _ => {
                    return Err(format!(
                        "{at}: field '{key}' has an unknown Snowplow path '{}'",
                        text(&entry["path"])
                    ));
                }
            };
            let def = item.field;
            if matches!(dest, Destination::Column(_))
                && matches!(text(&def["type"]), "object" | "array")
                && def.get("properties").is_some()
                || matches!(dest, Destination::Column(_)) && def["items"]["type"] == "object"
            {
                return Err(format!(
                    "{at}: structured Snowplow column '{key}' requires a scalar"
                ));
            }
            let source = if app {
                Source::App
            } else if let Some(v) = def.get("value") {
                Source::Fixed(fixed(v, &dest).map_err(|why| format!("{at}: field '{key}': {why}"))?)
            } else {
                Source::Param
            };
            let cast = cast_for(&dest, &def, dicts);
            fields.push(Placement {
                key,
                def,
                required,
                source,
                dest,
                cast,
            });
        }
        if self.mode == Mode::Structured && !missing.is_empty() {
            let columns = missing
                .iter()
                .map(|col| format!("atomic.{col}"))
                .collect::<Vec<_>>()
                .join(" and ");
            return Err(format!(
                "{at}: a structured Snowplow event (tracker.structured) needs a field always sent to {columns}"
            ));
        }
        Ok(fields)
    }
}
