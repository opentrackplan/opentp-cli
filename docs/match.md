---
title: opentp match
description: Find every event and version that recognizes one logical analytics hit, then check its payload.
---

# opentp match

Use `match` to answer two questions about **one hit**. Which event keys could this be? Does the payload satisfy the fields of each recognized version?

For a stream of processed hits, [coverage](/cli/coverage) uses this same evaluator and reports aggregate counts. Both commands select candidates by identity constraints, then check every possible version. The index never assumes a field named `event_name`. Optional identities, historical versions and events without identity constraints all participate.

From the [getting started](/cli/getting-started) plan, run the following command.

```sh
printf '%s\n' '{"event_name":"login_click","auth_method":"email"}' |
  opentp match - --target web --expect auth::login_click --json
```

The result is `matched`. Removing `auth_method` makes this hit `unmatched` because the required enum participates in recognition. A missing required free string instead yields an issue after recognition.

## Input

```sh
opentp match hit.json --target web
opentp match hit.json --target web --current-only --json
opentp match --target web -- -file.json
```

- Supply one UTF-8 JSON object from a file or stdin (`-`). The limit is 1 MiB and 64 levels, counting the root. Keys must be unique at every depth, including escaped equivalents. Duplicate keys, trailing documents and numbers that cannot round-trip in the CLI number model are input errors. Use strings for exact identifiers when the schema allows them.
- Use logical payload names, exactly as defined by the plan. A dot in a field name is literal. Extract the event data from a vendor envelope before running the command. The CLI never flattens nested fields, applies tracker mappings, injects fixed values or uses taxonomy to identify a hit.
- Select a concrete `--target` when the plan declares multiple targets. A single target is automatic. A declared target with no applicable events gives `unmatched`. An unknown target is a usage error.
- All payload versions, including deprecated versions, participate by default. `--current-only` uses the resolved current version on each selected event. Version aliases do not create extra rows.
- `--expect <key>` accepts a canonical key or an unambiguous event alias. It preserves other matches. A unique success for a different key still fails this assertion. `expectationIssues` can identify a conflicting field or an uncovered target without returning the submitted values.

## Recognition and validation

The CLI evaluates each version independently. All its fixed values must match. A restricted field must contain a typed member of its inline or named domain when present. Optional restricted fields permit absence. Missing and `null` both mean absent. The values `0`, `false` and `""` are present. Fixed arrays compare in order.

In December, recognition uses the effective finite constraints at the top level. It does not choose between two otherwise identical events using a child price, an array member or a fragment of a template. A nonnegative price requirement on `items[].price` checks every product after recognition. An offending second item reports `["items", 1, "price"]`. The diagnostic can point to the named type and the field that uses it. A literal key named `items.price` is one segment.

Missing and null object properties follow the field's presence rules. A present object must satisfy all required children. A null element in a list is invalid. Unknown properties are permitted. Composite fields are sent as their original strings.

Free fields do not restrict recognition. A version without identity constraints recognizes every hit on its target. Validation then checks presence, type, constraints, array items and enabled local checks. The result retains each version and its literal issue path, such as `["items.sku", 2]`. It reports extra fields as a count. Extra fields do not disqualify an event.

Portable checks, built-ins and local rule bindings run without webhooks. A disabled check is ignored. Webhooks and unresolved checks appear in `skippedChecks` when applicable. A known violation makes that version invalid even if another check was skipped. Diagnostics are capped at 100 issues and 100 skipped checks per version with `truncated` when necessary.

## Results

`--json` writes one document to stdout. `matches` contains **all recognized versions**, each with a canonical `key`, actual `version` (or `null`), current and deprecated flags and a `validation` verdict. `recognizedKeys` and `validKeys` count distinct keys. `historicalOnly` means a version passed and no current version passed.

| Outcome | Meaning |
|---|---|
| `matched` | Exactly one key recognized the hit and at least one of its versions passed |
| `ambiguous` | Multiple keys recognized the hit, even if only one passed validation |
| `invalid` | One key recognized the hit and all its recognized versions failed known checks |
| `incomplete` | One key recognized the hit, none passed and at least one verdict depends on unavailable checks |
| `unmatched` | No version recognized the hit |

Exit `0` means `matched` and any expectation succeeded. Exit `1` is a negative result, including `expectationMet: false`. Exit `2` means invalid input, options or plan. Diagnostics go to stderr. Ordinary warnings, including skipped event paths, remain visible.

This is a read-only local operation. For a pinned Git plan, populate the application cache with [the usual workflow](/cli/config) first. There is no network lookup. Results omit submitted values. Shell history, files and other programs in a pipeline remain under your control. Use synthetic data when sharing a reproduction.

To investigate ambiguity, use [opentp overlap](/cli/overlap) or paste the same object into [Try a hit](/cli/serve).
