use super::{
    Labels, Module, Rendered,
    fields::{event_doc, member},
    names::{capitalize, constant_key, property_access},
    tree::render,
};
use crate::{
    generators::calls::{Cast, Method, Source},
    model::numbers,
};
use serde_json::json;

impl Module<'_> {
    pub(super) fn render_event<'e>(
        &self,
        method: &Method<'e>,
        labels: Labels,
        registry: &mut super::types::Types,
    ) -> Result<Rendered<'e>, String> {
        let ctx = self.context;
        let event = method.event;
        let key = &event.key;
        let mut params = vec![];
        let mut values = Vec::with_capacity(method.fields.len());
        let layout = &method.layout;
        let contexts = &layout.contexts;
        let mut uses_app = false;
        let mut optional = true;
        for placement in &method.fields {
            let field = placement.key;
            let def = &placement.def;
            let required = placement.required;
            let expr = match &placement.source {
                Source::App => {
                    uses_app = true;
                    registry
                        .field(
                            ctx.plan,
                            &format!("AppFields.{}", self.app[field]),
                            def,
                            format!("app{}", property_access(&self.app[field])),
                            true,
                        )?
                        .expr
                }
                Source::Fixed(value) => numbers::literal(value),
                Source::Param => {
                    let param = &labels.params[field];
                    optional &= !required;
                    let f = registry.field(
                        ctx.plan,
                        &format!("{}.{param}", capitalize(&labels.name)),
                        def,
                        format!("params{}", property_access(param)),
                        !required,
                    )?;
                    params.push(member(param, def, required, &f.ty));
                    f.expr
                }
            };
            let expr = if let Some(rule) = method.members.get(field) {
                format!("rename({expr}, {rule})")
            } else {
                expr
            };
            values.push(match placement.cast {
                Cast::Identity => expr,
                _ if matches!(placement.source, Source::Fixed(_)) => expr,
                cast => {
                    let name = if cast == Cast::Number {
                        "Number"
                    } else {
                        "String"
                    };
                    if required {
                        format!("{name}({expr})")
                    } else {
                        format!("{expr} === undefined ? undefined : {name}({expr})")
                    }
                }
            });
        }
        let name = capitalize(&labels.name);
        let function = format!("track{name}");
        let mut signature = "tracker: Tracker".to_owned();
        let mut code = String::new();
        let params = if params.is_empty() {
            None
        } else {
            let ty = format!("{name}Params");
            code.push_str(&format!(
                "export type {ty} = {{\n{}\n}};\n\n",
                params.join("\n")
            ));
            signature.push_str(&format!(", params: {ty}"));
            if optional {
                signature.push_str(" = {}")
            }
            Some(ty)
        };
        if uses_app {
            signature.push_str(", app: AppFields = {}")
        }
        let context_arg = if contexts.is_empty() {
            "[]".into()
        } else {
            let lines = contexts
                .iter()
                .map(|(alias, tree)| {
                    format!(
                        "    {{ schema: CONTEXTS{}, data: {} }},",
                        constant_key(alias),
                        render(tree, &values, "    ")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("[\n{lines}\n  ]")
        };
        let call = if !self.provider.is_empty() {
            format!(
                "  deliver(tracker, {}, compact({}) ?? {{}});",
                json!(method.wire_name),
                render(&layout.data, &values, "  ")
            )
        } else if self.generic {
            format!(
                "  tracker.send({}, compact({}) ?? {{}});",
                json!(key),
                render(&layout.data, &values, "  ")
            )
        } else if self.structured {
            let members = layout
                .columns
                .iter()
                .map(|(prop, index)| format!("    {prop}: {},", values[*index]))
                .collect::<Vec<_>>()
                .join("\n");
            format!("  tracker.trackStructEvent(structured({{\n{members}\n  }}, {context_arg}));")
        } else {
            format!(
                "  tracker.trackSelfDescribingEvent(selfDescribing({}, {context_arg}));",
                render(&layout.data, &values, "  ")
            )
        };
        code.push_str(&event_doc(event, ctx, ""));
        code.push_str(&format!(
            "export function {function}({signature}): void {{\n{call}\n}}\n"
        ));
        Ok(Rendered {
            event,
            parts: labels.path,
            function,
            params,
            optional,
            uses_app,
            contexts: !contexts.is_empty(),
            code,
        })
    }
}
