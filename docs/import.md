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

Every document is checked the way [`validate`](/cli/validate) checks an event file, against the plan and against the other documents of the file:

- the errors of the event (unknown fields and keywords, values, types, taxonomy, key);
- a document without `event.key`, and a key that another document of the file or another file of the plan already has;
- overlaps with the events of the plan and of the file (warnings, as in `validate`).

When any document has an error, nothing is written and the exit code is `1`. An event file that is already at the path of an imported event is an error too, unless `--force` is given: then it is replaced and listed with `~`. Otherwise every event is written (here with `--force`, which replaced one file):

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
