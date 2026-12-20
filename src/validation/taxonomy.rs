use super::{Validator, constraints::portable, ignore::Ignores, schema::matches_type};
use crate::{
    diagnostics::Issue,
    model::{Event, array, display, entries, kind, text},
    transforms::template::capture,
};
use serde_json::Value;

impl Validator<'_> {
    pub(super) fn taxonomy(&self, e: &Event, ig: &Ignores<'_>, out: &mut Vec<Issue>) {
        for (name, def) in entries(self.plan.defs()) {
            if !self.taxonomy_field(e, ig, name, def, e.taxonomy.get(name), false, out) {
                continue;
            }
            let Some(s) = e.taxonomy[name].as_str() else {
                continue;
            };
            let Some((_, matcher)) = self.plan.taxonomy.fragments.iter().find(|(k, _)| k == name)
            else {
                continue;
            };
            let Some(values) = matcher.extract(s) else {
                out.push(Issue::new(
                    format!("taxonomy.{name}"),
                    format!("Value does not match template {}", def["template"]),
                ));
                continue;
            };
            for (frag, rule) in entries(&def["fragments"]) {
                let value = values[frag]
                    .as_str()
                    .map(|raw| capture(raw, text(&rule["type"]), self.plan.profile()));
                self.taxonomy_field(e, ig, frag, rule, value.as_ref(), true, out);
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn taxonomy_field(
        &self,
        e: &Event,
        ig: &Ignores<'_>,
        name: &str,
        def: &Value,
        value: Option<&Value>,
        fragment: bool,
        out: &mut Vec<Issue>,
    ) -> bool {
        let at = format!("taxonomy.{name}");
        if !def.is_object() || ig.paths.contains(at.as_str()) {
            return false;
        }
        let empty =
            value.is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()));
        if def["required"] == true && empty {
            let what = if fragment { "fragment" } else { "field" };
            out.push(
                Issue::new(at, format!("Required {what} '{name}' is missing"))
                    .november_rule(self.plan.profile(), "requiredTaxonomy"),
            );
            return false;
        }
        let Some(value) = value else { return false };
        let ty = match text(&def["type"]) {
            t @ ("integer" | "number" | "string") => t,
            _ => "boolean",
        };
        if !matches_type(ty, value) {
            let mut actual = kind(value);
            if value.is_null() || value.is_array() {
                actual = "object"
            }
            let reason = if ty == "integer" && value.is_number() {
                "Expected integer".into()
            } else {
                format!("Expected {ty}, got {actual}")
            };
            out.push(Issue::new(at, reason));
            return false;
        }
        let members = array(&def["enum"]);
        if !members.is_empty() && !members.contains(value) {
            out.push(Issue::new(
                &at,
                format!(
                    "Value '{}' is not in allowed values for '{name}'",
                    display(value)
                ),
            ))
        }
        if let Some(id) = def["dict"].as_str()
            && let Some(domain) = self.plan.dicts.get(id)
            && !self
                .plan
                .types
                .membership
                .get(id)
                .map_or_else(|| domain.contains(value), |index| index.contains(value))
        {
            let source = if self.plan.profile() == crate::Spec::December {
                "type"
            } else {
                "dictionary"
            };
            out.push(Issue::new(
                &at,
                format!("Value '{}' is not in {source} '{id}'", display(value)),
            ))
        }
        out.extend(
            portable(value, def)
                .into_iter()
                .map(|msg| Issue::new(&at, msg)),
        );
        self.run_checks(value, &def["checks"], name, &e.key, &at, out);
        true
    }
}
