# Start a tracking plan

Inspect existing tracker imports and actual call sites statically. Cite paths and lines. Identify the concrete platform, logical payload and any vendor envelope. Separate observed examples from confirmed invariants. A sample string does not justify a constant, an enum, required presence or a new target.

If no evidence exists, ask for the actual targets and one representative action, when it fires and what the app sends. Clarify identity, ownership and any sensitive collection that affects the contract. Do not invent a sample production event. With confirmed targets only, an empty scaffold is an honest intermediate result.

Preview with the approved directory and targets. The following example assumes web and iOS are both confirmed.

```sh
opentp init --root tracking --title Store --target web --target ios --dry-run --json
```

Repeat `--target` once per concrete target. Only add `--event-field event_name` if every event must fix that shared string. Review the three proposed files. On a disposable copy or authorized new root, omit `--dry-run` and verify `opentp validate --root tracking --offline --json`. A conflict calls for inspection. Never overwrite an existing root to start again.

The new plan uses `opentp: 2026-11`, `events/{area}/{event}.yaml` and `{area}::{event}`. Folder taxonomy describes the event to humans. Only payload fields are sent. Declare confirmed event-specific fields in `spec.events.payload.schema` and shared fields under `spec.targets`. Preserve literal field names and types. Review changes to the root, dictionaries and settings separately from event files.

Validate catalog edits on the copy first. Use the [batch workflow](import.md) for one or two evidence-backed events. Require a positive current match and a negative counterexample on the intended target. A valid empty directory alone proves no instrumentation.
