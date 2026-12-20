//! Inject an application-owned SDK. No imports, initialization, retries or
//! global queues in generated modules. All input failures precede handoff.
pub(super) fn interface(provider: &str) -> &'static str {
    match provider {
        "gtm" => "export interface Tracker { push(message: Record<string, unknown>): unknown; }\n",
        "ga4" => {
            "export type Tracker = (command: \"event\", name: string, params: Record<string, unknown>) => unknown;\n"
        }
        "posthog" => {
            "export interface Tracker { capture(event: string, properties: Record<string, unknown>): unknown; }\n"
        }
        "amplitude" | "mixpanel" => {
            "export interface Tracker { track(event: string, properties: Record<string, unknown>): unknown; }\n"
        }
        "segment" => {
            "export interface Tracker { track(event: string, properties: Record<string, unknown>, options?: { context: Record<string, unknown> }): unknown; }\n"
        }
        _ => unreachable!(),
    }
}
pub(super) fn adapter(id: &str) -> String {
    let code = match id {
        "gtm" => {
            r#"  const message = { event: name, ...data };
  if (data.ecommerce !== undefined) tracker.push({ecommerce: null});
  tracker.push(message);"#
        }
        "ga4" => include_str!("ga4.ts.txt"),
        "posthog" => "  tracker.capture(name, (data.properties ?? {}) as Record<string, unknown>);",
        "amplitude" => {
            "  tracker.track(name, (data.event_properties ?? {}) as Record<string, unknown>);"
        }
        "mixpanel" => include_str!("mixpanel.ts.txt"),
        "segment" => {
            r#"  const properties = (data.properties ?? {}) as Record<string, unknown>;
  if (data.context === undefined) tracker.track(name, properties);
  else tracker.track(name, properties, {context: data.context as Record<string, unknown>});"#
        }
        _ => unreachable!(),
    };
    format!(
        "function deliver(tracker: Tracker, name: string, data: Record<string, unknown>): void {{\n{code}\n}}\n"
    )
}
