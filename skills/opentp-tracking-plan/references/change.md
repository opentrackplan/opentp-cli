# Verify a change or explain coverage

For a coverage question, use only the supplied aggregate. Identify the target, actual time window, incomplete records, ambiguity and current versus historical matches. “Unseen in this sample” does not establish missing instrumentation. Never start a collector, connect to a source or request raw traffic to answer an aggregate question.

For a ticket, identify the existing canonical event and target. Inspect current and historical shapes, aliases, dictionaries, common fields and tracker mappings. Distinguish documentation changes, compatible extensions and breaking changes. Preserve history. If a replacement or new version is needed, explain the choice and follow the [batch review](import.md).

On a copy, inspect the textual diff and run `opentp diff --base-dir ../base --fail-on breaking,new-overlap --json`. Review new collisions with `opentp overlap --event KEY --target TARGET --json` and compare `--current-only`. For a payload change, replay the same historical example with and without `--current-only`. A historical match alone is insufficient for new code.

## Check the consumer

Use the application's configured generator or the agreed language and target. Review paths first. The following commands assume a web TypeScript client and an approved synthetic logout example. An output path can write even with `--offline`.

```sh
opentp generate ts --target web -o events.gen.ts --offline --check
opentp generate ts --target web -o events.gen.ts --offline
opentp generate ts --target web -o events.gen.ts --offline --check
printf '%s\n' '{"event_name":"logout","session_id":"sample"}' | opentp match - --target web --current-only --expect auth::logout --json
```

Report drift before regenerating. Run the writing command only in a copy or for an authorized output. Use `generate kotlin` or `generate swift` for the corresponding native client. Check configured runs with `opentp generate --offline --check`.

A byte comparison does not exercise a call. With authorized tooling, compile the consumer and call the generated function using a synthetic tracker double. Capture its real arguments. For Snowplow verify the vendor mapping and reconstruct the logical fields explicitly. Feed the resulting logical payload to `match`. Test a missing required field or wrong type and a wrong target where applicable. Distinguish invalid, ambiguous, unmatched and historical-only results. If compilation or a call was unavailable, state exactly what remains unverified.
