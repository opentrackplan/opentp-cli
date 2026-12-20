# Review an event batch

1. Use a real CSV or TSV reader for exported tables, preserving quoting, newlines, Unicode and leading zeros. Read Markdown tables, tickets or existing YAML as data. Map columns explicitly. Keep source IDs and notes in a separate review, outside plan files.
2. **Account for every row** as create, change, reuse, duplicate of another row, or defer with a reason. Compare canonical keys, aliases, original path values, target coverage, types, presence, fixed values and versions. Reuse an equivalent existing event even on a repeat run. Defer both sides of conflicting identities. Ask about ambiguous paths, missing targets and unapproved personal data. A blank is not a declaration of optionality.
3. Inspect shared fields, catalog, named types or legacy dictionaries, policies and key transforms. Retain the original path taxonomy when generating the key loses information. Distinguish a required payload field from a policy requiring an event definition. A fixed `value` implies presence. List an inherited optional field as `{}`. Keep a single-platform change scoped to that platform. Use explicit headers on every document.
4. For December, check each value against the effective type, including every item and composite string fragment. An event may narrow a domain. A new member needs a separate review of the type and all consumers. Never widen a shared type to get one batch through. A type edit invalidates the batch preview. Review the new preview before applying it.

Example for an existing November plan with `area` and `action` taxonomy, a fixed `event_name` policy and a declared `session_id` string. Adapt to the actual plan.

```yaml
opentp: 2026-11
event:
  key: auth::logout
  taxonomy: {area: auth, action: logout}
  payload:
    web:
      schema:
        event_name: {value: logout}
        session_id: {required: true}
```

Use one batch with `---` between documents. Keep it outside discovery roots. For review only, use disposable files. If the root or dictionaries need changes, review those separately first. MCP `suggest_event` is a starting point. Resolve every `unfilled` path, even if a placeholder passes validation. Use `validate_event_draft` for one file and `preview_import` for the combined batch. The CLI works alone.

## Verify the proposed state

Run these commands from a disposable copy of the plan with the same relative settings. Use a pristine sibling `base` for comparison. The first call supplies the `previewId` for this copy. Bind `id` to that exact value. Run the apply step only on the copy while reviewing.

```sh
opentp import ../batch.yaml --dry-run --json
opentp import ../batch.yaml --expect-preview "$id" --json
opentp validate --offline --json
opentp diff --base-dir ../base --fail-on breaking,new-overlap --json
opentp overlap --event auth::logout --target web --current-only --json
```

Inspect the file diff as well as the semantic diff. Check the row-to-document, line, key and destination map, prior warnings, skipped checks and changed target predicates. Test positive, invalid and wrong-target hits using [match](change.md). A truncated review is incomplete. If some rows are unresolved, show the proposed subset and stop before applying it as a complete import.

## Apply an authorized change

For a real apply, review the actual file with `opentp import ../batch.yaml --dry-run --json` on the destination. Compare its exact scope to the reviewed patch. Use its own `previewId` with `--expect-preview` on that same root. An ID from another root cannot authorize a write. For explicitly approved replacements only, use `--force` on both calls. Never add it as a retry. The ID detects drift, not consent.

Stop on `stale_preview`, concurrent edits or partial failure. Report `writtenFiles` and any failed path. Preserve user edits and request a new review. Never silently refresh a stale ID. After success validate locally, recheck the diff and report unresolved external checks. When all rows already match, report zero additions without importing again.
