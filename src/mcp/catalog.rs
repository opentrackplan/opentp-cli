//! Public tool declarations, group-specific instructions and argument checks.
//! Validate against the same input schemas that clients see in tools/list.
use super::Groups;
use crate::model::{entries, kind, strings, text};
use serde_json::{Value, json};

impl Groups {
    pub fn enabled(self, name: &str) -> bool {
        match name {
            "describe_plan" | "get_event" | "list_dictionaries" | "get_dictionary"
            | "suggest_event" => self.describe,
            "search_events" => self.search,
            "validate_event_draft" | "validate_plan" => self.validate,
            "generate" => self.generate,
            _ => false,
        }
    }
    pub fn tools(self) -> Vec<Value> {
        let mut tools: Vec<Value> =
            serde_json::from_str(include_str!("tools.json")).expect("MCP tool declarations");
        tools.retain(|d| self.enabled(text(&d["name"])));
        if !self.describe {
            for tool in &mut tools {
                match text(&tool["name"]) {
                    "search_events" => {
                        tool["description"] = text(&tool["description"])
                            .replace("Returns keys for get_event.", "Returns event keys.")
                            .into()
                    }
                    "validate_event_draft" => {
                        let desc = &mut tool["inputSchema"]["properties"]["path"]["description"];
                        *desc = text(desc).replace(" (see suggest_event)", "").into();
                    }
                    _ => (),
                }
            }
        }
        tools
    }
    pub fn capabilities(self) -> Value {
        let mut value = json!({"tools":{"listChanged":true}});
        if self.describe {
            value["resources"] = json!({"listChanged":true})
        }
        value
    }
    pub fn instructions(self) -> String {
        let mut lines = vec!["OpenTrackPlan tracking plan (read-only tools)."];
        if self.describe {
            lines.push("Start with describe_plan to learn the taxonomy, targets, field catalog, common payload fields (with their policies), key rules and the tracker binding.");
        }
        match (self.search,self.describe){
            (true,true)=>lines.push("Find events with search_events (plain words work best), then read one with get_event."),
            (true,false)=>lines.push("Find events with search_events (plain words work best)."),
            (false,true)=>lines.push("Read an event by its key with get_event."),
            (false,false)=>(),
        }
        match (self.describe,self.validate){
            (true,true)=>lines.push("To add or change an event: call suggest_event (file path, generated key, YAML skeleton), write the YAML file yourself, then call validate_event_draft (before writing) or validate_plan (after)."),
            (true,false)=>lines.push("To add an event: call suggest_event (file path, generated key, YAML skeleton) and write the YAML file yourself."),
            (false,true)=>lines.push("To check an event file: call validate_event_draft (before writing it) or validate_plan (after)."),
            (false,false)=>(),
        }
        if self.validate {
            lines.push("Only errors make an event invalid; warnings (for example an overlap with another event) are worth a look. Validation runs the plan's checks, including webhook bindings from opentp.cli.yaml for the event files on disk (never for drafts).");
        }
        if self.generate {
            lines.push("Export the plan (or some events) as text with generate: json or yaml, or a generate.run entry of opentp.cli.yaml.");
        }
        lines.push("These tools never write files.");
        lines.join("\n")
    }
}
pub fn validate(tool: &Value, args: &mut Value) -> Result<(), String> {
    let schema = &tool["inputSchema"];
    let mut errors = vec![];
    for (name, rule) in entries(&schema["properties"]) {
        let required = strings(&schema["required"]).any(|k| k == name);
        if required || args.get(name).is_some() {
            check(name, rule, args.get(name), &mut errors);
        }
    }
    if errors.is_empty() {
        if tool["name"] == "generate" {
            super::generate::read_only(args)?;
        }
        if let Some(map) = args.as_object_mut() {
            map.retain(|k, _| schema["properties"].get(k).is_some());
            for (name, v) in map {
                if schema["properties"][name]["type"] == "integer"
                    && let Some(n) = v.as_f64()
                {
                    *v = (n as u64).into()
                }
            }
        }
        Ok(())
    } else {
        Err(format!(
            "Input validation error: Invalid arguments for tool {}: {}",
            text(&tool["name"]),
            errors.join(", ")
        ))
    }
}
fn check(name: &str, rule: &Value, value: Option<&Value>, out: &mut Vec<String>) {
    let ty = text(&rule["type"]);
    let received = value.map_or("undefined", kind);
    let v = value.unwrap_or(&Value::Null);
    if let Some(options) = rule["enum"].as_array() {
        if !options.contains(v) {
            let choices = options
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("|");
            out.push(format!("{name}: Invalid option: expected one of {choices}"));
        }
        return;
    }
    let expected = match ty {
        "integer" if v.is_number() => "int",
        "integer" => "number",
        "object" => "record",
        _ => ty,
    };
    if (ty == "integer" && v.as_f64().is_none_or(|n| n.fract() != 0.))
        || (ty != "integer" && ty != received)
    {
        out.push(format!(
            "{name}: Invalid input: expected {expected}, received {received}"
        ));
        return;
    }
    match ty {
        "string" => {
            let size = text(v).encode_utf16().count() as u64;
            if let Some(min) = rule["minLength"].as_u64()
                && size < min
            {
                out.push(format!(
                    "{name}: Too small: expected string to have >={min} characters"
                ))
            }
            if let Some(max) = rule["maxLength"].as_u64()
                && size > max
            {
                out.push(format!(
                    "{name}: Too big: expected string to have <={max} characters"
                ))
            }
        }
        "integer" => {
            let n = v.as_f64().unwrap_or_default();
            if let Some(min) = rule["minimum"].as_f64()
                && n < min
            {
                out.push(format!("{name}: Too small: expected number to be >={min}"))
            }
            if let Some(max) = rule["maximum"].as_f64()
                && n > max
            {
                let target = if max >= 9_007_199_254_740_991. {
                    "int"
                } else {
                    "number"
                };
                out.push(format!("{name}: Too big: expected {target} to be <={max}"));
            }
        }
        "array" => {
            for (i, item) in crate::model::array(v).iter().enumerate() {
                check(&format!("{name}.{i}"), &rule["items"], Some(item), out)
            }
        }
        "object" => {
            for (key, item) in entries(v) {
                if !strings(&rule["additionalProperties"]["type"]).any(|ty| kind(item) == ty) {
                    out.push(format!("{name}.{key}: Invalid input"))
                }
            }
        }
        _ => (),
    }
}
