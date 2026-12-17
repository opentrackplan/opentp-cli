---
title: import
description: Validate the events of one YAML file and write each to its own event file.
sidebar:
  order: 9
---

# opentp import

Each batch document needs the same explicit `opentp` header as its destination. On a December draft, `event.taxonomy` can be omitted if every necessary path value can be recovered. The reader verifies that the generated path yields the same typed metadata. Even `--force` cannot replace a dictionary or the selected settings file. See [December draft](/cli/migrate#december-draft) for availability.

Reads one YAML file with several events, validates them against the plan, and writes each event to its own file at the path of the events template. Use it when events arrive as one file: written by an analyst or an AI agent for one task, attached to a ticket, or pasted from a review.

```bash
opentp import task.yaml --dry-run  # preview the new files
opentp import task.yaml            # validate and write the batch
opentp validate                    # check the resulting plan
```

## The input file

Each event is a complete YAML document. Separate events with `---` lines. A `...` line ends a document. The CLI skips empty documents and documents containing only comments.

Start with the plan and key generation settings from [Getting Started](/cli/getting-started). Save this batch as `task.yaml` in the plan root.

```yaml
opentp: 2026-09
event:
  key: catalog::apply_filters
  taxonomy:
    action: Apply the catalog filters
  payload:
    schema:
      event_name: { value: apply_filters }
---
opentp: 2026-09
event:
  key: crm::open
  taxonomy:
    action: Open the customer record
  payload:
    schema:
      event_name: { value: open_customer }
```

After a successful import, the plan has three events, including the original login event. The CLI preserves comments and formatting in each document. To replace an existing file, run `opentp import task.yaml --force --dry-run` and review the preview before removing `--dry-run`.

## Where each event goes

The file path comes from the events template (`spec.paths.events.template`). Its fields are taken from `event.taxonomy` of the document; the ones it does not have are read from `event.key` with the `keygen` template of [`opentp.cli.yaml`](/cli/config#keygen). With the template `{area}/{event}.yaml` and keygen `{area}::{event}`, the key `crm::open` goes to `events/crm/open.yaml`.

If key generation changes case, replaces spaces, transliterates or truncates text, the key can lose information. Include the original path values in `event.taxonomy` when assembling the batch. For example, suppose the plan uses `{area}/{event}.yaml` and a transform turns `Product Catalog` into `product_catalog`. With `key: product_catalog::filters`, set `area: Product Catalog` in the taxonomy to import into `events/Product Catalog/filters.yaml`. Without that field the CLI tries `product_catalog`, which can fail a dictionary check or select a different directory.

Use `--dry-run` to check the destination. A path field missing from both sources is an error. The key must still match the one generated from the taxonomy. [`fix`](/cli/fix) recomputes keys for existing event files. It cannot recover original folder names from a transformed key.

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
