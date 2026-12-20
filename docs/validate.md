---
title: validate
description: Validate all events in your tracking plan.
sidebar:
  order: 2
---

# opentp validate

Validates the tracking plan: `opentp.yaml`, named types or legacy dictionaries, every event file, and the settings in `opentp.cli.yaml` that depend on the plan. `validate` is the default command, so `opentp` alone runs it.

## Usage

```bash
opentp validate [options]
```

## Options

| Option | Description |
|--------|-------------|
| `--root <path>`, `-r <path>` | Project root directory |
| `--cli-config <path>` | The [`opentp.cli.yaml`](/cli/config) to use (default: the one in the project root, if there is one) |
| `--verbose`, `-v` | Debug logs (on stderr) |
| `--json` | Print the result as one JSON document on stdout |
| `--fail-on <rule>[,<rule>...]` | Treat `overlap`, `unknownCheck` or `unmatchedEventPath` as errors. Repeatable. Overrides `checks.severity` in `opentp.cli.yaml` |
| `--offline` | Use available local plan inputs and skip external webhook checks. Cannot be combined with `--fix`. |
| `--fix`, `-f` | Rewrite event keys first (same as `opentp fix`) |

## Local validation

```sh
opentp validate --offline --json
```

Read `localValid` for local checks and `complete` for whether any applicable external check was skipped. Each entry in `skippedChecks` contains an `id` and the reason `webhook_offline`. An incomplete result has `success: false` and exits `1`, including when there are no local errors. Local errors and ordinary warnings still appear. Disabled checks stay disabled.

A pinned Git dependency must already be in the local cache. An unavailable pin exits `2`. When authorized, a trusted maintainer can run ordinary `opentp validate` to populate the cache and run configured checks. Use [the agent guide](/cli/agents) to keep draft review separate from this step.

## Examples

### Basic validation

```bash
opentp validate
```

Output (on stderr):

```
✓ All events are valid count=1
```

### With custom project root

```bash
opentp validate --root ./my-tracking-plan
```

### With verbose output

```bash
opentp validate --verbose
```

Adds debug lines (config, types or dictionaries and events loaded) to stderr.

### In CI or scripts

```bash
opentp validate --json > report.json
opentp validate --fail-on overlap,unknownCheck
```

stdout holds only the JSON document, also with `--verbose`; logs stay on stderr. `--fail-on` turns warnings of those rules into errors, so the job fails on them.

## Source locations

```sh
opentp validate --offline --json --locations
```

This adds a stable `code` to each issue, using the existing rule ID or a fallback category such as `configuration`, `settings`, `dictionary`, `eventFile` or `event`. A verified declaration can include the following `location`.

```json
{"file":"events/auth/login.yaml","segments":["event","payload","v1.0","schema","user.id","value"],"line":11,"column":17}
```

Paths are relative to that side's plan root and use forward slashes. String keys stay literal. Array positions are zero-based numbers. Lines and columns start at one. Columns count Unicode scalar values, excluding a leading BOM. Use only the line when an editor expects a different unit. A missing field may point to its owning mapping. An alias can point at its use. A changed file, unreadable document or ambiguous declaration may have just a file and an empty segment list. External settings may have no location. Startup errors still use stderr and exit 2.

This option also works with [diff JSON](/cli/diff#source-locations). It requires `--json` and is unavailable with `--fix`. Omitting it preserves the previous JSON contract.

## December validation

The root header selects the reader. A December plan uses `opentp: 2026-12` on the plan, events, type files and settings. A header error cannot be ignored. The older readers continue to use their versioned schemas. To convert an existing plan, [preview the migration](/cli/migrate#december-upgrade) before changing any headers.

### Names and types

Choose a directory under `spec.paths.types.root`. The type ID is the file's relative path without the YAML suffix. For example, `types/shop/Product.yaml` defines `shop/Product` under `/types`. A type file declares one scalar, record, array or refinement. Use the ID as the value of `type`. A taxonomy field, including one extracted from a folder, must resolve to a scalar. Its title is optional. The field key is available as a fallback.

```yaml
# types/Amount.yaml
opentp: 2026-12
type: number
minimum: 0
```

```yaml
# types/Product.yaml
opentp: 2026-12
type: object
properties:
  product_id: {type: string, required: true}
  price: {type: Amount, required: true}
```

List a basket in the catalog as `items: {type: array, items: {type: Product}}`. An event can require it with `items: {required: true, minItems: 1}`. An overlay can narrow an existing member without repeating its siblings. A named base admits the same ID or an explicit descendant. Another name with the same shape has its own identity. Inline choices still work. New fields cannot be added to a record from an event.

Validation resolves declarations before checking uses, including declarations that no event references. Fix unknown names, cycles, reserved IDs, colliding files, incompatible refinements and excessive expansion at the definition. The CLI bounds logical shapes at 64 levels and named dependency chains at 96 declarations. Wide expansions and large exports have separate memory guards. An unused broken type still invalidates the plan.

### Hits and composite strings

A missing or null optional object skips its children. A present empty object must satisfy required children. A present list can be empty unless its bounds exclude zero. List elements cannot be null. Use an object containing a list to represent another level. There are no direct lists of lists. Whole objects and record lists cannot be fixed values or enum members. Unknown properties in a hit remain extra data.

A `string` can pair `template` with `fragments`. This works inline or inside a shared type, including a string used as a list element.

```yaml
opentp: 2026-12
type: string
template: "{verb} - {subject} - {detail}"
fragments:
  verb: {type: string, enum: [Open, Close]}
  subject: {type: string, enum: [Panel, Screen]}
  detail: {type: string, required: true}
```

For `Open - Panel - Cart - Summary`, the last capture is `Cart - Summary`. The caller still passes a string. A bad split gives a parent error. A failing capture reports the specific fragment. In a taxonomy, fragment keys can also be used for key generation and filtering. They must be unambiguous. Payload captures stay inside the field's validation.

Recognition uses top-level constraints. A bad nested price can produce an invalid purchase. A second event with only a different nested price rule still overlaps it. Use [match](/cli/match), [overlap](/cli/overlap) and [coverage](/cli/coverage) to inspect those cases.

## Rules shared with November

CLI 0.18.0 selects the rules from `opentp.yaml`. An invalid declaration
cannot cause a fallback to an older version. Every included document needs
its own matching `opentp` header. A key exception can skip naming rules.
It cannot excuse a missing or blank key, conflicting alias or invalid successor.

The reader checks typed path captures, unique names, target expansion,
references, dictionary types and every surviving finite value against the
effective constraints. An invalid inherited example disappears from resolved
output. An invalid example written at the failing layer is an error. Portable
constraints apply even when a tool rule is disabled. A diagnostic can include
a semantic `rule` such as `finiteSet` or `dictionaryType`. Such a rule cannot
be downgraded in tool settings. A numeric token the CLI cannot round-trip
produces a precision diagnostic.

The following checks also apply to September unless noted. See the
[November upgrade](/cli/migrate#november-upgrade) for the differences
between checking the source and checking a proposed upgrade.

## What validate checks

In the following rules, `dict` and dictionary files apply only to September and November. December resolves named types before checking the effective field, including its finite domain.

The CLI checks `opentp.yaml`, events, types or dictionaries against the matching bundled `2026-09`, `2026-11` or `2026-12` JSON Schemas without fetching them from the network. It keeps YAML types intact. For example, `required: "true"` produces `Expected boolean, got string`. Write `required: true` instead. A structural error on a shared field is reported once at the path written in the file, even if several targets use that field.

The September profile retains JavaScript number precision for validation and generation. For example, `9007199254740993` rounds to `9007199254740992` on September. The November reader rejects this loss of precision. For identifiers that must retain every digit, declare the field as `type: string` and quote the value in YAML.

1. **Loading.** Every event file that matches `spec.paths.events.template` must be valid YAML (YAML 1.2, no duplicate keys) with an `event` mapping. Only September always requires an explicit `event.taxonomy` mapping. Every type or legacy dictionary file must load. YAML merge keys are not supported (YAML 1.2 has none): a plain `<<` key anywhere in `opentp.yaml`, an event, type or legacy dictionary file is an error that no `ignore` entry silences (a quoted `"<<"` is an ordinary key) (`YAML merge keys (<<) are not supported: write the keys out or use an alias`); in `opentp.cli.yaml` it stops the command with exit code `2`. Use `$ref` between payload versions to reuse a schema. A template that ends in `.yaml` also matches `.yml` files. See [Broken files and configuration problems](#broken-files-and-configuration-problems).
2. **`opentp.yaml`.** Templates, regexes, target ids (`spec.events.payload.targets.all` is a non-empty list of unique, non-empty ids), `spec.checks`, check ids (`^[A-Za-z][A-Za-z0-9_.-]*$` wherever `checks` is written; in an event file too, where it is an error that no `ignore` entry silences), `enum` and `dict` together on a taxonomy field, fragment or PII setting, removed `2026-01` keywords (`x-opentp`, `valueRequired`), and the base layers: the catalog (`spec.events.payload.schema`), `spec.targets.all.schema` and `spec.targets.<target>.schema` (types, policies, values, enum members and examples, conflicts between the layers, dictionaries). Each problem is reported once, against `opentp.yaml`.
3. **`opentp.cli.yaml`.** The `keygen` and `tracker` settings against the plan (unknown taxonomy variables, pipelines or steps, unknown fields, invalid tracker paths). Each problem is reported once, against `opentp.cli.yaml`.
4. **Keys.** `event.key` is required, satisfies `spec.events.key` (`minLength` and `maxLength` in code points, `pattern`, `format`) and is unique in the plan. With `keygen` in `opentp.cli.yaml`, it must equal the generated key.
5. **Taxonomy.** Required fields, types, `enum`, `dict`, constraints (`minLength`, `maxLength`, `pattern`, `format`, `minimum`, `maximum`, ...), `checks`, and composite fields (`template` + `fragments`). Values from the file path are typed first (`2` is an integer for an `integer` field).
6. **Payload.** For every target an event covers and every payload version:
   - selectors, `current`, aliases and `$ref` resolve;
   - **closed vocabulary**: every field is a catalog field or a common field of that target (`Unknown field 'auth_methd': ... Did you mean 'auth_method'?`);
   - the effective field (catalog, then `spec.targets.all`, then `spec.targets.<target>`, then the event) has a type, and no layer changes it; an event field needs no `type` of its own;
   - an event cannot change a fixed `value` of a base layer, or replace it with `enum` or `dict`; an event `value`, `enum` or `dict` must stay within the base `enum` or dictionary;
   - **presence**: a field with a `value`, `required: true` in any layer, or `policy: restricted` / `fixed` is always present, so `required: false` on it is an error;
   - **policy**: every event lists a `specified` field, restricts a `restricted` one with `value`, `enum` or `dict`, and sets the `value` of a `fixed` one; versions with `meta.deprecated` are exempt. An array field can satisfy `restricted` only with a `value`, because `enum` and `dict` are not allowed on arrays;
   - values, enum members and examples satisfy the field's type and constraints (an `example` is checked where it is written: one inherited through `$ref` is checked in the version that writes it, and a derived version that narrows the field with `value`, `enum`, `dict` or `items` drops an inherited example it no longer allows, also when a dictionary's values leave it out);
   - the keywords fit the effective type, also when the event field inherits it: no top-level `enum` or `dict` on an array (`enum is not allowed on an array field: use items.enum`), string constraints (`minLength`, `maxLength`, `pattern`, `format`) only on strings, number constraints (`minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf`) only on numbers and integers, `items`, `minItems`, `maxItems` and `uniqueItems` only on arrays, and the same string and number rules inside `items` by the item type. Reported once per file where the keyword is written (the catalog and common fields: once, against `opentp.yaml`);
   - code-facing names (`name`, else the key) are unique per event version;
   - `checks` and PII settings.
7. **Checks.** Check ids resolve to a portable check in `spec.checks`, a binding in `opentp.cli.yaml` or a built-in check. An unknown id produces a warning (rule `unknownCheck`). See [Checks](/cli/rules).
8. **Overlap.** Events whose payloads can match the same hit are reported as warnings (rule `overlap`, see [Overlapping events](#overlapping-events)).

## Errors and warnings

Errors make `validate` exit with code `1`. Warnings are printed after the errors and never change the exit code. The following tool rules have configurable severity.

| Rule | Reports | Default |
|---|---|---|
| `unknownCheck` | A check id that `spec.checks`, the built-in checks and the bindings in `opentp.cli.yaml` do not define. Reported once for `opentp.yaml` and once per event file; the check is skipped | warning |
| `overlap` | Two events whose payloads can match the same hit | warning |
| `unmatchedEventPath` | A YAML file skipped because its path does not match the [event template](#skipped-yaml-files) | warning |

- `--fail-on <rule>` reports the rule as errors for this run (`--fail-on overlap,unknownCheck`, or the option twice).
- `checks.severity.<rule>` in `opentp.cli.yaml` sets `off`, `warning` or `error` for the plan; `--fail-on` wins over it.

## Skipped YAML files

The CLI matches each `.yaml` or `.yml` path relative to `spec.paths.events.root`. The template needs at least one `{field}` placeholder. Each placeholder matches within one path segment. For example, `{area}/{event}.yaml` accepts `auth/login.yml`, while `login.yaml` is one directory short and `auth/old/login.yaml` has one extra directory.

`validate` and `fix` skip these files before parsing their contents. They count only loaded events. For each skipped path, `--json` includes one `unmatchedEventPath` entry with the relative file name in `event` and an empty `path`. Text output shows the template once and up to three paths, even when the rule is an error.

```text
⚠ 2 YAML files skipped (unmatchedEventPath)
  Path does not match spec.paths.events.template "{area}/{event}.yaml"
  "auth/old/login.yaml"
  "login.yaml"
```

Move the event to a matching path or correct the template. Other YAML files can live outside the events root. The plan and default CLI settings at the plan root, the selected `--cli-config` file and files under the configured types or dictionaries root produce no path warnings. An invalid template produces a configuration error instead.

Use `opentp validate --fail-on unmatchedEventPath` in CI to fail with exit code `1` on any skipped path. To allow unrelated YAML files in a shared root, set `checks.severity.unmatchedEventPath` to `off` in `opentp.cli.yaml`. The files are still skipped.

## Overlapping events

Two events **overlap** when one hit on a target could match both of them. For every target that both events are sent to, `validate` compares each payload version of one event with each version of the other. A version allows the hits that match all of its effective fields (the common fields of the target plus the fields the version lists, merged with the catalog):

| Effective field | Allowed in a hit |
|---|---|
| `value: X` | exactly `X` (arrays: equal element by element) |
| `enum`, or `dict` with known values, always present | one of those values |
| `enum`, or `dict` with known values, optional | one of those values, or absent (missing or `null`) |
| anything else: free fields, arrays without `value` (`items.enum` does not count), a `dict` that does not exist | any value |

A field is always present when any layer sets `required: true`, when it has a `value`, or when its `policy` is `restricted` or `fixed`; versions marked `meta.deprecated` are exempt from policy, so there such a field may be absent. A field that only one of the two events constrains, or that one of them does not list at all, does not tell them apart. Values compare by type: `"1"` and `1` differ.

Each overlapping pair is reported once, as a warning at path `payload` (with `"rule": "overlap"` in `--json`):

```
[settings/view.yaml]
  ⚠ payload: Overlaps with event 'settings::home_view' (settings/home_view.yaml) on web, ios: every hit of 'settings::home_view' also matches 'settings::view'
```

The message lists the targets where some version pair overlaps, in `spec.events.payload.targets.all` order, and the strongest kind found over those targets and versions:

| Kind | The message ends with | Reported on |
|---|---|---|
| identical | `identical: no constrained field tells them apart`, plus `; they differ only in free fields: a, b` when one event lists free fields that the other does not | the event whose file path sorts first |
| contains | `every hit of '<narrower key>' also matches '<broader key>'` | the broader event |
| overlaps | `some hits match both` | the event whose file path sorts first |

When the versions of a `contains` pair disagree about which event is the broader one (a newer version contains the other event, an older one is contained in it), the first target in `targets.all` order and the first versions in file order decide. File order is the order of the version keys in the event file, also for keys that look like numbers (`"2"` before `"1"`).

When **more than 20** overlap warnings would be attached to one event (each pair is reported on one of its two events, see the table above), they become one summary warning on that event:

```
[search/any_click.yaml]
  ⚠ payload: Overlaps with 412 other events on web, ios (3 identical, 397 contained in this event, 12 partial); for example 'auth::login_click' (auth/login_click.yaml), 'auth::logout_click' (auth/logout_click.yaml), 'cart::add' (cart/add.yaml)
```

It counts the other events of those pairs by kind, as seen from this event: `identical`, `contained in this event` (it is the broader one), `containing this event` (only for a draft checked by MCP `validate_event_draft`, where every overlap is attached to the draft) and `partial` (`some hits match both`); kinds with no events are left out. The targets are those of all these overlaps, and the examples are the first three other events by file path. Pairs silenced with `ignore` are not counted. An event with 20 attached overlap warnings or fewer keeps one warning per pair, whatever the number of events it overlaps: in a group of 22 identical events, every event overlaps 21 others, but each pair is attached to the event whose path sorts first, so only the first event gets a summary (21 pairs) and the others keep 20, 19, … 1 and 0 warnings. This keeps the report small when an event lost its identity field and contains most of the plan.

Every loaded event takes part, whatever its `lifecycle.status`. Under `2026-09` the ordinary warning skips pairs linked by `lifecycle.replacedBy` or `aliases[].key`. Under `2026-11` and `2026-12` a replacement link leaves both identities independent. Each alias must also have one unambiguous owner.

[opentp overlap](/cli/overlap) shows the underlying version pairs, including suppressed and summarized cases, and can supply a recognition example. [opentp match](/cli/match) tests an actual hit. [opentp diff](/cli/diff) can fail CI only for newly intersecting pairs.

Typical causes are an event that lost its identity field (for example `event_name`), which then contains every event of its category, and an event that leaves an optional field free, which also matches the events that pin it. Pin the field in both events, or accept the overlap and silence it.

### Silencing overlap warnings

- `ignore` entries in an event file; either event of a pair can carry them:

  ```yaml
  ignore:
    - path: overlap.cart::add   # only the pair with the event whose key is cart::add
      reason: Both events are sent until the old app versions are gone
    - path: overlap             # every overlap warning that involves this event
  ```

- `checks.severity.overlap` in `opentp.cli.yaml` sets the severity for the whole plan: `warning` (the default), `error`, or `off` (the comparison does not run at all):

  ```yaml
  checks:
    severity:
      overlap: off
  ```

- `--fail-on overlap` reports overlaps as errors, so `validate` exits with code `1` (useful in CI). It wins over `checks.severity`.

Warnings never change the exit code. In text mode at most 20 overlap warnings are printed (from the events with the most attached overlap warnings first; a summary counts as the pairs it stands for), followed by `… <N> more overlap warnings (--json lists all; set checks.severity.overlap in opentp.cli.yaml)`; `--json` lists every one of them under `warnings`. Overlaps reported as errors are all printed.

## Ignoring checks in an event

An event file can silence some checks for itself with `ignore` entries (`reason` is optional):

```yaml
opentp: 2026-12
event:
  key: legacy::old_click
  taxonomy:
    action: Old click
  payload:
    schema:
      event_name: { value: old_click }
  ignore:
    - path: key
      reason: Kept for old dashboards
    - path: payload::dimension_1
```

| Path | Silences |
|---|---|
| `key` or `event.key` | Key constraints and keygen mismatch. November and December still require an unambiguous nonblank key. |
| `opentp` | The event file's version check in September only. November and December always check the header. |
| `taxonomy.<field>` | Checks on this field, including its captures. Naming one fragment leaves the parent and sibling checks in force. |
| `payload::<field>` | The field-level checks of one payload field on every target and version: values, enum members, examples, policy, names, checks (also unknown check ids), dictionaries (also unknown ones). The only form for a field whose name contains `.` |
| `payload.<...>.schema.<field>[...]` | The same, for the field right after the first `.schema.` (`payload.web.1.0.0.schema.user_id.value` silences `user_id` everywhere) |
| `payload.<field>[.<keyword>]` | The same |
| `overlap` / `overlap.<key>` | Overlap warnings (above) |

Never ignorable: load errors, duplicate YAML keys and duplicate event keys, payload resolution errors, unknown fields, `policy`, `x-opentp` or `valueRequired` written in an event, `required: false` contradictions, null field definitions, YAML merge keys (`<<`), type conflicts, keywords that the field's type does not allow, a changed or replaced fixed value, a weakened `required`, and every problem in `opentp.yaml` and `opentp.cli.yaml`. An entry that matches nothing is not an error, and `fix` ignores the list.

## Broken files and configuration problems

The CLI fails closed: anything it cannot read is an error, never a silent skip. `validate` (and `fix`) exits with code `1` when:

- An event file has a YAML syntax error or duplicate keys (reported with the line and column), is empty, or has no `event` or `event.taxonomy` mapping. The file is not loaded, so it is not counted in `count=` / `eventCount=`.
- An event, type or dictionary file has a different `opentp` version than its plan. A January file inside a September plan gets migration guidance. For a November upgrade, restore a consistent source snapshot before retrying. In an application repository, pin a ref with matching headers throughout.
- A dictionary file has a YAML syntax error or is not a mapping, or the same dictionary exists as both `.yaml` and `.yml` (the `.yaml` file is used).
- The expected key cannot be generated for an event (for example, a keygen variable has no value for it). The event is still validated; the error is reported at `event.key` (an `ignore` entry for `event.key` suppresses it).
- A payload selector covers no target listed in `spec.events.payload.targets.all`.
- `opentp.yaml` has one of these problems, each reported once (not once per event file):
  - `spec.paths.events.template` has an unclosed, empty, invalid (not an identifier) or duplicate placeholder, or uses transforms. No event file is loaded.
  - `spec.paths.events.root` does not exist.
  - `x-opentp` (anywhere) or `valueRequired`: removed in `2026-09` (run `opentp migrate`).
  - A taxonomy, fragment or payload `dict` names a dictionary that does not exist (`Unknown dictionary`).
  - An invalid regex, an unusable composite `template`, a field definition that is not a mapping, an empty `enum`, or `value`, `enum` and `dict` together in one definition.
  - A group in `spec.events.payload.targets` lists a target that is not in `targets.all`, or a key of `spec.targets` is not `all` or in `targets.all`.
  - A base field without a type after merging (`Field 'x' has no type: give it a type in the catalog or in spec.targets`), a lowered policy, or conflicting layers.
- `opentp.cli.yaml` has a `keygen` or `tracker` problem (see [opentp.cli.yaml](/cli/config#errors-and-exit-codes)). Keys are not generated and `fix` rewrites nothing until it is fixed.

See [Skipped YAML files](#skipped-yaml-files) for paths that do not match `spec.paths.events.template`.

`validate` exits with code `2` instead, without a report, when it cannot start: `opentp.yaml` is missing or cannot be loaded (YAML syntax error, an `opentp` version other than `2026-09`, `2026-11` or `2026-12`, missing required fields, `opentp.yaml` next to `opentp.yml`), `opentp.cli.yaml` cannot be used (wrong shape, another `opentp` than the plan, a `cli` range this opentp does not satisfy, invalid `checks.bindings`, a `plan:` that cannot be found or fetched), the arguments are invalid, or `OPENTP_LOG_LEVEL` is not a valid level. A `2026-01` plan gets:

```
✗ This plan uses OpenTrackPlan 2026-01; opentp 0.18.0 reads 2026-09, 2026-11 and 2026-12. Run "opentp migrate" for 2026-09, "opentp migrate --to 2026-11" for 2026-11 or "opentp migrate --to 2026-12" for 2026-12 (or keep opentp 0.9.1: OPENTP_VERSION=0.9.1). file="opentp.yaml"
```

## Output

The CLI visits event files depth first and sorts each directory by name. When comparing a report with a previous version, match diagnostics by file, path, rule and message.


### Text

The report goes to stdout: errors grouped by file, then warnings. Event files are shown relative to the events root, type files as `types/<file>`, legacy dictionaries as `dictionaries/<file>`, and problems of the settings under `opentp.yaml` and `opentp.cli.yaml`. Each line shows the check path and the message (`✗` for errors, `⚠` for warnings); problems with the whole file (such as YAML syntax errors) have no path. The summary line goes to stderr, last:

```
[auth/help_click.yaml]
  ✗ Invalid YAML at line 5, column 1: Flow map in block collection must be sufficiently indented and end with a }

[auth/logout_click.yaml]
  ✗ payload.web.schema.auth_methd: Unknown field 'auth_methd': add it to the catalog (spec.events.payload.schema) or to spec.targets.all/web.schema. Did you mean 'auth_method'?
  ✗ payload.ios.schema.auth_methd: Unknown field 'auth_methd': add it to the catalog (spec.events.payload.schema) or to spec.targets.all/ios.schema. Did you mean 'auth_method'?
  ✗ payload.android.schema.auth_methd: Unknown field 'auth_methd': add it to the catalog (spec.events.payload.schema) or to spec.targets.all/android.schema. Did you mean 'auth_method'?

[auth/signup_click.yaml]
  ✗ event.key: Key mismatch: got 'auth::sign_up', expected 'auth::signup_click'
  ✗ payload.web.schema.event_name: Field 'event_name' has policy 'fixed': every event must list it
  ✗ payload.ios.schema.event_name: Field 'event_name' has policy 'fixed': every event must list it
  ✗ payload.android.schema.event_name: Field 'event_name' has policy 'fixed': every event must list it

[auth/logout_click.yaml]
  ⚠ payload.schema.dimension_1.checks.acme.no-pii: Unknown check 'acme.no-pii': not in spec.checks, not a built-in check, not bound in opentp.cli.yaml
  ⚠ payload: Overlaps with event 'auth::sign_up' (auth/signup_click.yaml) on web, ios, android: some hits match both

[auth/signup_click.yaml]
  ⚠ payload: Overlaps with event 'auth::login_click' (auth/login_click.yaml) on web, ios, android: every hit of 'auth::login_click' also matches 'auth::sign_up'
✗ Validation failed errorCount=8 warningCount=3 eventCount=3
```

Payload problems are reported per target id (and per version), with the resolved target ids rather than the selector written in the file. The warnings of a file form one block: its other warnings, then its overlap warnings. Files with only overlap warnings come after the files with other warnings.

The summary line is one of:

| Summary | Meaning |
|---|---|
| `✓ All events are valid count=N` | No errors, no warnings |
| `✓ All events are valid warnings=W count=N` | No errors and `W` warnings about loaded files or settings (exit code `0`) |
| `✓ Validation passed warnings=W count=N` | No errors and `W` warnings, including at least one skipped path (exit code `0`) |
| `✗ Validation failed errorCount=E warningCount=W eventCount=N` | `E` errors (exit code `1`) |

`count=` and `eventCount=` count the loaded event files. `count=` is always the last field of a success line, so a script can match `count=N$`.

### JSON

With `--json`, stdout holds one JSON document and nothing else; no summary line is printed. For a plan with one wrong key and one unknown check:

```json
{
  "success": false,
  "events": 2,
  "errors": [
    {
      "event": "auth/signup_click.yaml",
      "path": "event.key",
      "message": "Key mismatch: got 'auth::sign_up', expected 'auth::signup_click'",
      "severity": "error"
    }
  ],
  "warnings": [
    {
      "event": "auth/signup_click.yaml",
      "path": "payload.schema.dimension_1.checks.acme.no-pii",
      "message": "Unknown check 'acme.no-pii': not in spec.checks, not a built-in check, not bound in opentp.cli.yaml",
      "severity": "warning",
      "rule": "unknownCheck"
    }
  ]
}
```

| Key | Meaning |
|---|---|
| `success` | `true` when there are no errors (warnings allowed) |
| `events` | The number of loaded event files |
| `errors`, `warnings` | `{ event, path, message, severity }`, plus `rule` (`overlap`, `unknownCheck`, `unmatchedEventPath`) for tool rules. The draft can also identify semantic errors by rule. `event` is the display label of the file (as in the text report); `path` is an empty string for a problem with the whole file. A tool rule raised with `--fail-on` appears under `errors` with `"severity": "error"` |

When `validate` exits with code `2`, stdout is empty.
