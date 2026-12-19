---
title: init
description: Preview or create a small tracking plan with explicit targets and no sample events.
sidebar:
  order: 2
---

# opentp init

Start with the targets the application actually uses. This example assumes that web and iOS are confirmed and that each hit carries a fixed string field named `event_name`.

```sh
opentp init --root tracking --title Store --target web --target ios --event-field event_name --dry-run --json
```

Read the proposed files. To create them, repeat the command without `--dry-run`.

```sh
opentp init --root tracking --title Store --target web --target ios --event-field event_name
opentp validate --root tracking --offline --json
```

The result is a valid November plan with **zero events**. The first event still needs evidence from the application or its owner. See the [worked example](/cli/agents#review-a-first-event).

## Options

| Option | Meaning |
|---|---|
| `--root <path>`, `-r <path>` | Use the selected directory. A missing destination can be created on apply. |
| `--target <id>` | Required. Repeat once per distinct concrete target. `all` and `schema` are reserved. |
| `--title <title>` | Use a single line for the title. The default is `Tracking plan`. |
| `--event-field <name>` | Declare a shared string with `policy: fixed`. Omit this option if the contract has no such field. |
| `--dry-run` | Preview without creating the directory or any files. |
| `--json` | Print the proposed paths, actions, new file text, errors, warnings, `written` and `writtenFiles`. |

## Files

| Path | Contents |
|---|---|
| `opentp.yaml` | `opentp: 2026-11`, `info.version: "1"`, concrete targets and two required string taxonomy fields derived from `events/{area}/{event}.yaml`. |
| `opentp.cli.yaml` | The same header, schema modeline and key template `{area}::{event}`. |
| `events/.gitkeep` | An empty placeholder to keep the event directory in Git. |

The area and event identify the file. They do not determine the contents of a hit. Review any field catalog, dictionaries, tracker settings and application code separately.

New scaffolds leave the optional `cli` range unset. Pin the exact executable in [CI](/cli/ci). An older scaffold with a pin stays unchanged. Inspect the existing repository before any [version upgrade](/cli/compatibility).

## Conflicts and recovery

A matching scaffold is safe to repeat, including after adding events. A preview describes each file as `create`, `unchanged` or `conflict`. Creating a plan never overwrites a file or upgrades an existing plan. A partial scaffold, different settings, alternate YAML extension, linked destination or populated event tree without a matching plan requires inspection. Choose a separate root or work with the existing plan. See [migrate](/cli/migrate) for a format change.

The writer stages all three files and publishes the plan header last. If a write fails it tries to remove only its own unchanged files. Check `writtenFiles` for any remainder before retrying.

Exit code `0` means a successful preview, write or unchanged plan. Code `1` means a conflict or write error. Code `2` means an unusable root or invocation, including `--force` and `--cli-config`.
