---
title: import
description: Validate the events of one YAML file and write each to its own event file.
sidebar:
  order: 9
---

# opentp import

Reads one YAML file with several events, validates them against the plan, and writes each event to its own file at the path of the events template. Use it when events arrive as one file: written by an analyst or an AI agent for one task, attached to a ticket, or pasted from a review.

```bash
opentp import task.yaml            # validate and write
opentp import task.yaml --dry-run  # validate and show the files; write nothing
opentp import task.yaml --force    # also replace event files that are already there
opentp import task.yaml --json     # the result as one JSON document
```

## The input file

Each event is a complete event file, and the events are separated by `---` lines (YAML documents). A `...` line ends a document; documents with only blanks or comments are skipped.

```yaml
opentp: 2026-09
event:
  key: catalog::apply_filters
  taxonomy:
    description: "Apply the filters"
  payload:
    schema:
      filter_name: { title: "Filter", required: true }
---
opentp: 2026-09
event:
  key: crm::open
  taxonomy: {}
  payload:
    schema:
      event_action: { value: Open }
```

Each document is written as it is: comments and formatting stay.

## Where each event goes

The file path comes from the events template (`spec.paths.events.template`). Its fields are taken from `event.taxonomy` of the document; the ones it does not have are read from `event.key` with the `keygen` template of [`opentp.cli.yaml`](/cli/config#keygen). With the template `{area}/{event}.yaml` and keygen `{area}::{event}`, the key `crm::open` goes to `events/crm/open.yaml`.

An event whose path fields cannot be found is an error. A key that keygen does not give back from the taxonomy is reported by validation as a key mismatch.

## Validation

Every document is checked the way [`validate`](/cli/validate) checks an event file. The checks cover the plan and all documents in the batch.

- Plan, event and dictionary files must match the bundled schemas.
- Event fields, keywords, values, types, taxonomy and keys must satisfy the plan.
- Each document needs an `event.key` that is unique across the batch and the rest of the plan.
- Two documents targeting the same file cause an error, even if their keys differ. On a case-insensitive volume, `login.yaml` and `LOGIN.yaml` name the same file.
- Overlaps with existing events or other documents in the batch produce warnings by default.

Any validation error stops the batch before writing and sets exit code `1`. With `--json`, document numbers start at 1. A problem in the plan itself has `document: 0`.

`--force` allows replacement of a file already on disk when the batch is checked. Two documents in the batch must still resolve to distinct paths. `--dry-run` performs the same checks. In a successful import, `+` marks a new file and `~` marks a replacement.

```text
  + events/catalog/apply_filters.yaml  catalog::apply_filters
  ~ events/crm/open.yaml  crm::open
✓ Wrote 2 event(s): 1 new, 1 replaced
```

Errors name the document by its number in the file and its key:

```text
  ✗ document 2 (crm::bad) payload.web.schema.page_size.value: Expected integer value, got string
✗ Nothing imported: 1 error(s) in 1 of 2 document(s)
```

`import` edits the plan, so it runs in plan repositories only (not where `opentp.cli.yaml` has `plan:`).

## Options

| Option | Description |
|--------|-------------|
| `--dry-run` | Validate and show the files; write nothing |
| `--force` | Replace event files that are already at the path of an imported event (without it, such a file is an error) |
| `--json` | Print the result as one JSON document on stdout: `documents`, `events` (document, key, file, text, replaces), `errors`, `warnings`, `written` |
| `--allow-plugins` | Load the plugins named in `opentp.cli.yaml` |
| `--external-rules <dir>` | Load custom checks (repeatable) |
| `--external-transforms <dir>` | Load custom transform steps used by keygen (repeatable) |
