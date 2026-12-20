# Verify a change or explain coverage

For a coverage question, use only the supplied aggregate. Identify the target, actual time window, incomplete records, ambiguity and current versus historical matches. “Unseen in this sample” does not establish missing instrumentation. Never start a collector, connect to a source or request raw traffic to answer an aggregate question.

For a ticket, identify the existing canonical event and target. Inspect current and historical shapes, aliases, shared definitions, common fields and tracker mappings. Follow type references through parents, properties, array items and fragments. Check all affected events and generated public names. Preserve history. If a replacement or new version is needed, explain the choice and follow the [batch review](import.md).

For a nested issue, keep the typed segments. `["items", 1, "price"]` points to the second product. Contrast the defining constraint in `source` with its event use in `useSource`. Check whether a parent is optional before adding missing children. Test one valid payload, one invalid item, and an absent optional parent with the same logical fields as the consumer.

On a copy, inspect the textual diff and run `opentp diff --base-dir ../base --fail-on breaking,new-overlap --json`. Review new collisions with `opentp overlap --event KEY --target TARGET --json` and compare `--current-only`. For a payload change, replay the same historical example with and without `--current-only`. A historical match alone is insufficient for new code.

## Check the consumer

Read `tracker` in `opentp.cli.yaml`. Confirm the application API, argument names, consent boundary and selected generator. Web clients support `gtm`, `ga4`, `posthog`, `amplitude`, `mixpanel` and `segment`. Firebase uses Kotlin on Android and Swift on Apple. Check event names, mapping collisions, item paths, payload size and dynamic limits with the chosen provider. For GA4, check both the 25 event parameters and the 200-item limit. Keep a captured synthetic call local and verify its mapping back to the logical contract.

Use the application's configured generator or the agreed language and target. Review paths first. The following commands assume a web TypeScript client and an approved synthetic logout example. An output path can write even with `--offline`.

```sh
opentp generate ts --target web -o events.gen.ts --offline --check
opentp generate ts --target web -o events.gen.ts --offline
opentp generate ts --target web -o events.gen.ts --offline --check
printf '%s\n' '{"event_name":"logout","session_id":"sample"}' | opentp match - --target web --current-only --expect auth::logout --json
```

Report drift before regenerating. Run the writing command only in a copy or for an authorized output. Use `generate kotlin` or `generate swift` for the corresponding native client. Check configured runs with `opentp generate --offline --check`.

A byte comparison does not exercise a call. With authorized tooling, compile the consumer and call the generated function using a synthetic tracker double. Capture its real arguments. For Snowplow verify the vendor mapping and reconstruct the logical fields explicitly. Feed the resulting logical payload to `match`. Test a missing required field or wrong type and a wrong target where applicable. Distinguish invalid, ambiguous, unmatched and historical-only results. If compilation or a call was unavailable, state exactly what remains unverified.
