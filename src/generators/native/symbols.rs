//! Stable native names and domains are shared by files and the reference.
use super::super::records;
use super::{Language, Language::*, literal};
use crate::{config::plan::Plan, model::entries};
use crate::{
    config::settings::KOTLIN_KEYWORDS,
    generators::{
        calls::{CallPlan, Method, Source, values},
        names::{capitalize, parts, stem},
    },
    model::{Dictionaries, display, text},
};
use indexmap::IndexMap;
use serde_json::Value;
use std::{collections::HashMap, rc::Rc};

const SWIFT_KEYWORDS: &str = "associatedtype class deinit enum extension fileprivate func import init inout internal let open operator private precedencegroup protocol public rethrows static struct subscript typealias var break case catch continue default defer do else fallthrough for guard if in repeat return switch where while as Any false is nil self Self super throw throws true try actor async await some any macro package borrowing consuming sending";

fn escape(lang: Language, name: String) -> String {
    let reserved = match lang {
        Kotlin => KOTLIN_KEYWORDS,
        Swift => SWIFT_KEYWORDS,
    };
    if reserved.split_whitespace().any(|k| k == name) {
        format!("`{name}`")
    } else {
        name
    }
}

fn enum_case(lang: Language, value: &Value) -> String {
    let mut name = display(value);
    if value.is_number() && name.starts_with('-') {
        name.replace_range(..1, "negative_");
    }
    let fallback = || {
        let bytes = name
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        format!("value_{bytes}")
    };
    match lang {
        Swift => escape(lang, stem(&name).unwrap_or_else(fallback)),
        Kotlin => {
            let mut item = name
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("_")
                .to_uppercase();
            if item.is_empty() {
                item = fallback().to_uppercase()
            }
            if item.starts_with(char::is_numeric) {
                item.insert(0, '_')
            }
            item
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Kind {
    Text,
    Integer,
    Number,
    Bool,
    Scalar,
}

impl Kind {
    pub fn ty(self, lang: Language) -> &'static str {
        match (self, lang) {
            (Self::Text, _) => "String",
            (Self::Integer, Kotlin) => "Long",
            (Self::Integer, Swift) => "Int64",
            (Self::Number, _) => "Double",
            (Self::Bool, Kotlin) => "Boolean",
            (Self::Bool, Swift) => "Bool",
            (Self::Scalar, _) => "Scalar",
        }
    }
}

type Cases = Rc<[(String, Value)]>;
// Scope this cache to a single language and plan revision. A shared dictionary
// keeps its wire values and labels even when the enclosing enum name changes.
type DictionariesUsed = HashMap<(String, Kind), Cases>;

pub(super) struct Record {
    pub fields: Params,
    pub constants: IndexMap<String, String>,
}

#[derive(Clone)]
pub(in crate::generators) struct Param {
    pub(super) shared: bool,
    pub(super) record: Option<Rc<Record>>,
    pub name: String,
    pub ty: String,
    pub required: bool,
    pub array: bool,
    pub(super) kind: Kind,
    pub domain: String,
    pub(super) table: Option<String>,
    pub cases: Cases,
}

impl Param {
    fn new(
        lang: Language,
        key: &str,
        def: &Value,
        required: bool,
        scope: &str,
        dicts: &Dictionaries,
        cache: &mut DictionariesUsed,
    ) -> Result<Self, String> {
        let base = stem(text(&def["name"]))
            .or_else(|| stem(key))
            .ok_or_else(|| format!("field '{key}' has no usable parameter name"))?;
        // Backticks allow the spelling but do not prevent shadowing Swift's receiver.
        let name = if lang == Swift && base == "self" {
            "self_".to_owned()
        } else {
            escape(lang, base.clone())
        };
        let array = def["type"] == "array";
        let scalar = if array { &def["items"] } else { def };
        let allowed = values(scalar, dicts).unwrap_or_default();
        let kind = match text(&scalar["type"]) {
            "string" => Kind::Text,
            "integer" => Kind::Integer,
            "number" => Kind::Number,
            "boolean" => Kind::Bool,
            _ if !allowed.is_empty() && allowed.iter().all(Value::is_string) => Kind::Text,
            _ if !allowed.is_empty() && allowed.iter().all(Value::is_boolean) => Kind::Bool,
            _ if !allowed.is_empty() && allowed.iter().all(Value::is_number) => Kind::Number,
            _ => Kind::Scalar,
        };
        let dictionary = scalar["dict"]
            .as_str()
            .filter(|_| scalar.get("enum").is_none())
            .map(|id| (id.to_owned(), kind));
        let cases = if let Some(previous) = dictionary.as_ref().and_then(|id| cache.get(id)) {
            Rc::clone(previous)
        } else {
            let mut cases = Vec::new();
            if !(scalar.get("typeId").is_none()
                && kind == Kind::Bool
                && allowed.contains(&Value::Bool(true))
                && allowed.contains(&Value::Bool(false)))
            {
                let mut seen = HashMap::new();
                for value in allowed {
                    if kind == Kind::Integer {
                        literal(lang, value, kind)
                            .map_err(|why| format!("field '{key}': {why}"))?;
                    }
                    let label = enum_case(lang, value);
                    if let Some(first) = seen.insert(label.clone(), value) {
                        if value == first {
                            continue;
                        }
                        return Err(format!(
                            "field '{key}' has conflicting enum cases {first} and {value} named '{label}'"
                        ));
                    }
                    cases.push((label, value.clone()));
                }
            }
            let cases = Cases::from(cases);
            if let Some(id) = &dictionary {
                cache.insert(id.clone(), Rc::clone(&cases));
            }
            cases
        };
        let mut domain = capitalize(&base);
        if matches!(
            domain.as_str(),
            "String"
                | "Double"
                | "Int64"
                | "Long"
                | "Boolean"
                | "Bool"
                | "Any"
                | "Self"
                | "Scalar"
                | "List"
                | "Analytics"
                | "AppFields"
                | "Companion"
                | "Type"
                | "Protocol"
        ) {
            domain.push_str("Value");
        }
        // Large dictionaries share the getter implementations without sharing the
        // parameter type. Use a reversible name so filtering and order cannot rename it.
        let table = (cases.len() > 256).then(|| {
            if let Some((id, _)) = dictionary {
                let mut name = format!("__Dictionary{kind:?}_");
                for b in id.bytes() {
                    if b.is_ascii_alphanumeric() {
                        name.push(b as char);
                    } else {
                        name.push_str(&format!("_{b:02x}"));
                    }
                }
                name
            } else {
                format!("__Enum{}_{scope}_{domain}", scope.len())
            }
        });
        let element = if cases.is_empty() {
            kind.ty(lang).to_owned()
        } else {
            format!("{scope}.{domain}")
        };
        let ty = match (array, lang) {
            (false, _) => element,
            (true, Kotlin) => format!("List<{element}>"),
            (true, Swift) => format!("[{element}]"),
        };
        Ok(Self {
            shared: false,
            record: None,
            name,
            ty,
            required,
            array,
            kind,
            domain,
            table,
            cases,
        })
    }

    pub fn declaration(&self, lang: Language) -> String {
        let default = match (self.required, lang) {
            (true, _) => "",
            (false, Kotlin) => "? = null",
            (false, Swift) => "? = nil",
        };
        format!("{}: {}{default}", self.name, self.ty)
    }

    pub fn value(&self, lang: Language, prefix: &str) -> String {
        let mut expr = format!("{prefix}{}", self.name);
        if self.kind == Kind::Scalar || !self.cases.is_empty() {
            if !self.required {
                expr.push('?');
            }
            expr.push_str(match (self.array, lang) {
                (false, _) if self.record.is_some() => ".__encoded",
                (true, Kotlin) if self.record.is_some() => ".map { it.__encoded }",
                (true, Swift) if self.record.is_some() => ".map { $0.__encoded }",
                (false, _) => ".rawValue",
                (true, Kotlin) => ".map { it.rawValue }",
                (true, Swift) => ".map { $0.rawValue }",
            });
        }
        expr
    }

    pub fn sample(
        &self,
        lang: Language,
        value: &Value,
        scope: &str,
        imports: &mut Vec<String>,
    ) -> Result<String, String> {
        let root = scope.rsplit_once('.').map(|p| p.0).unwrap_or(scope);
        let shared_scope = format!("{root}.Types");
        let scope = if self.shared { &shared_scope } else { scope };
        let mut item = |v: &Value| {
            if let Some(record) = &self.record {
                let mut args = vec![];
                for (key, param) in &record.fields {
                    if let Some(child) = v.get(key).filter(|child| !child.is_null()) {
                        let rendered = param.sample(lang, child, scope, imports)?;
                        args.push(match lang {
                            Kotlin => format!("{} = {rendered}", param.name),
                            Swift => format!("{}: {rendered}", param.name.trim_matches('`')),
                        });
                    }
                }
                let constructor = if lang == Kotlin {
                    let import = format!("import {scope}.{}", self.domain);
                    if !imports.contains(&import) {
                        imports.push(import);
                    }
                    self.domain.as_str()
                } else {
                    ".init"
                };
                return Ok(format!("{constructor}({})", args.join(", ")));
            }
            if !self.cases.is_empty() {
                let case = self
                    .cases
                    .iter()
                    .find(|(_, val)| val == v)
                    .ok_or("Example outside domain")?;
                return Ok(match lang {
                    Swift => format!(".{}", case.0),
                    Kotlin => {
                        let import = format!("import {scope}.{}", self.domain);
                        if !imports.contains(&import) {
                            imports.push(import);
                        }
                        format!("{}.{}", self.domain, case.0)
                    }
                });
            }
            if self.kind == Kind::Scalar {
                return Err("Specify a scalar type for an example".to_string());
            }
            literal(lang, v, self.kind)
        };
        if self.array {
            let list = value
                .as_array()
                .ok_or("Expected an array")?
                .iter()
                .map(item)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            Ok(match lang {
                Kotlin => format!("listOf({list})"),
                Swift => format!("[{list}]"),
            })
        } else {
            item(value)
        }
    }
}

pub(super) type Params = IndexMap<String, Param>;
pub(in crate::generators) struct Symbols {
    pub scope: String,
    pub path: Vec<String>,
    pub params: Params,
}
pub(super) struct Group {
    pub name: String,
    pub children: IndexMap<String, usize>,
    pub methods: Vec<usize>,
}
#[derive(Default)]
pub(in crate::generators) struct Api {
    pub(super) shared: Params,
    pub app: Params,
    pub methods: Vec<Symbols>,
    pub(super) groups: Vec<Group>,
}

fn parameters<'p>(
    lang: Language,
    scope: &str,
    dicts: &Dictionaries,
    cache: &mut DictionariesUsed,
    fields: impl Iterator<Item = (&'p str, &'p Value, bool)>,
) -> Result<Params, String> {
    let mut names = HashMap::new();
    let mut domains = HashMap::new();
    let mut params = Params::new();
    for (field, def, required) in fields {
        let p = Param::new(lang, field, def, required, scope, dicts, cache)?;
        if let Some(previous) = names.insert(p.name.clone(), field) {
            return Err(format!(
                "fields '{previous}' and '{field}' map to '{}'",
                p.name
            ));
        }
        if !p.cases.is_empty()
            && let Some(previous) = domains.insert(p.domain.clone(), field)
        {
            return Err(format!(
                "fields '{previous}' and '{field}' both define '{}'",
                p.domain
            ));
        }
        params.insert(field.to_owned(), p);
    }
    if lang == Kotlin {
        // Count JVM slots for the receiver, unboxed wide primitives and the
        // synthetic default-argument method (one mask per 32 parameters, plus its marker).
        let mut slots = 1
            + params.len()
            + params
                .values()
                .filter(|p| p.required && matches!(p.ty.as_str(), "Long" | "Double"))
                .count();
        if params.values().any(|p| !p.required) {
            slots += params.len().div_ceil(32) + 1;
        }
        if slots > 255 {
            return Err(format!(
                "Kotlin signature requires {slots} JVM parameter slots (maximum 255)"
            ));
        }
    }
    Ok(params)
}

impl Api {
    pub fn new(lang: Language, calls: &CallPlan, plan: &Plan) -> Result<Self, String> {
        let dicts = &plan.dicts;
        let mut cache = DictionariesUsed::new();
        let app = parameters(
            lang,
            "AppFields",
            dicts,
            &mut cache,
            calls.app.iter().map(|&(key, def)| (key, def, false)),
        )
        .map_err(|why| format!("AppFields on target {}: {why}", calls.target))?;
        let mut api = Self {
            app,
            ..Self::default()
        };
        let mut types = HashMap::<String, String>::new();
        let mut prefixes = HashMap::<Vec<String>, (String, bool)>::new();
        for reserved in [
            "Analytics",
            "AppFields",
            "Scalar",
            "String",
            "Int64",
            "Long",
            "Double",
            "Boolean",
            "Bool",
            "Any",
            "List",
            "Self",
            "Type",
            "Protocol",
            "TrackerController",
            "Event",
            "SelfDescribing",
            "Structured",
            "SelfDescribingJson",
            "Map",
            "Pair",
            "NSNumber",
            "JSONSerialization",
        ] {
            types.insert(reserved.to_owned(), format!("reserved type {reserved}"));
        }
        if plan.profile() == crate::Spec::December {
            types.insert("Types".into(), "reserved type Types".into());
        }
        api.groups.push(Group {
            name: "Analytics".into(),
            children: IndexMap::new(),
            methods: vec![],
        });
        for (i, Method { event, fields, .. }) in calls.methods.iter().enumerate() {
            let key = &event.key;
            let at = format!("Event '{key}' on target {}", calls.target);
            let name = stem(key).ok_or_else(|| format!("{at}: no usable method name"))?;
            let mut scope = capitalize(&name);
            if types
                .get(&scope)
                .is_some_and(|s| s.starts_with("reserved type "))
            {
                scope.push_str("Event");
            }
            if let Some(other) = types.insert(scope.clone(), key.clone()) {
                return Err(format!("{at}: '{other}' and '{key}' both use '{scope}'"));
            }
            let mut path = Vec::new();
            let mut group = 0;
            let mut parts = parts(key).peekable();
            while let Some(part) = parts.next() {
                let mut name = escape(
                    lang,
                    stem(part).ok_or_else(|| format!("{at}: invalid method segment '{part}'"))?,
                );
                let leaf = parts.peek().is_none();
                if leaf
                    && lang == Kotlin
                    && matches!(
                        name.as_str(),
                        "hashCode"
                            | "toString"
                            | "getClass"
                            | "wait"
                            | "notify"
                            | "notifyAll"
                            | "equals"
                    )
                {
                    name.push('_');
                }
                path.push(name.clone());
                if let Some((other, is_leaf)) = prefixes.get(&path) {
                    if leaf || *is_leaf {
                        return Err(format!(
                            "{at}: '{}' conflicts with '{other}' at '{}'",
                            key,
                            path.join(".")
                        ));
                    }
                } else {
                    prefixes.insert(path.clone(), (key.clone(), leaf));
                }
                if !leaf {
                    let child = if let Some(&j) = api.groups[group].children.get(&name) {
                        j
                    } else {
                        let group_name = format!(
                            "{}Group",
                            path.iter()
                                .map(|p| capitalize(p.trim_matches('`')))
                                .collect::<String>()
                        );
                        if let Some(other) = types.insert(group_name.clone(), key.clone()) {
                            return Err(format!(
                                "{at}: group type '{group_name}' conflicts with '{other}'"
                            ));
                        }
                        let j = api.groups.len();
                        api.groups.push(Group {
                            name: group_name,
                            children: IndexMap::new(),
                            methods: vec![],
                        });
                        api.groups[group].children.insert(name, j);
                        j
                    };
                    group = child;
                }
            }
            if path.is_empty() {
                return Err(format!("{at}: no usable method path"));
            }
            let params = parameters(
                lang,
                &scope,
                dicts,
                &mut cache,
                fields
                    .iter()
                    .filter(|f| matches!(f.source, Source::Param))
                    .map(|f| (f.key, f.def.as_ref(), f.required)),
            )
            .map_err(|e| format!("{at}: {e}"))?;
            api.groups[group].methods.push(i);
            api.methods.push(Symbols {
                scope,
                path,
                params,
            });
        }
        if plan.profile() == crate::Spec::December {
            let mut registry = Registry {
                plan,
                lang,
                cache,
                names: records::Names::default(),
                definitions: &mut api.shared,
            };
            for &(field, def) in &calls.app {
                registry.link(&mut api.app[field], def, "AppFields", field, false)?;
            }
            for (method, symbols) in calls.methods.iter().zip(&mut api.methods) {
                for f in &method.fields {
                    if let Some(param) = symbols.params.get_mut(f.key) {
                        registry
                            .link(param, &f.def, &symbols.scope, f.key, false)
                            .map_err(|why| {
                                format!(
                                    "Event '{}' on target {}: {why}",
                                    method.event.key, calls.target
                                )
                            })?;
                    }
                }
            }
        }
        Ok(api)
    }
}

struct Registry<'a> {
    plan: &'a Plan,
    lang: Language,
    cache: DictionariesUsed,
    names: records::Names,
    definitions: &'a mut Params,
}

impl Registry<'_> {
    fn link(
        &mut self,
        param: &mut Param,
        def: &Value,
        scope: &str,
        key: &str,
        nested: bool,
    ) -> Result<(), String> {
        let def = if param.array { &def["items"] } else { def };
        let record = def["type"] == "object";
        if !record && param.cases.is_empty() {
            return Ok(());
        }
        let (symbol, origin) = if let Some(id) = records::shared(self.plan, def) {
            (records::symbol(id)?, format!("type {id}"))
        } else if record || nested {
            (format!("{scope}{}", param.domain), format!("{scope}.{key}"))
        } else {
            return Ok(());
        };
        param.domain = symbol.clone();
        param.shared = true;
        let element = format!("Types.{symbol}");
        param.ty = match (param.array, self.lang) {
            (false, _) => element,
            (true, Kotlin) => format!("List<{element}>"),
            (true, Swift) => format!("[{element}]"),
        };
        if !self.names.reserve(&symbol, &origin)? {
            let previous = self
                .definitions
                .get(&symbol)
                .ok_or_else(|| format!("Recursive generated type {symbol}"))?;
            param.record = previous.record.clone();
            return Ok(());
        }
        if record {
            let properties = &def["properties"];
            let mut fields = parameters(
                self.lang,
                &format!("Types_{symbol}"),
                &self.plan.dicts,
                &mut self.cache,
                entries(properties)
                    .filter(|(_, v)| v.get("value").is_none())
                    .map(|(k, f)| (k.as_str(), f, f["required"] == true)),
            )
            .map_err(|e| format!("{origin}: {e}"))?;
            let mut constants = IndexMap::new();
            for (name, child) in entries(properties) {
                if let Some(value) = child.get("value") {
                    constants.insert(name.clone(), super::domain::fixed(self.lang, child, value)?);
                } else {
                    self.link(&mut fields[name], child, &symbol, name, true)?;
                }
            }
            param.record = Some(Rc::new(Record { fields, constants }));
        }
        self.definitions.insert(symbol, param.clone());
        Ok(())
    }
}
