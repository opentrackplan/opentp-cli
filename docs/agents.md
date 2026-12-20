---
title: Tracking plans with coding agents
description: Review an analytics ticket, table or app with the optional OpenTrackPlan skill and local CLI.
sidebar:
  order: 10
---

# Tracking plans with coding agents

Use the CLI by itself or give a coding agent the [OpenTrackPlan skill](https://github.com/opentrackplan/opentp-cli/tree/v0.18.0/skills/opentp-tracking-plan). The skill describes how to start a plan, review a table and check an application change. [MCP](/cli/mcp) is optional. The CLI works without an agent, an API key or a model download.

## Install for one project

Run `opentp --version`. For these instructions use [CLI 0.18.x](/cli/getting-started#installation) and the matching [source tag](https://github.com/opentrackplan/opentp-cli/releases/tag/v0.18.0). Extract the source archive outside the project. These examples assume a sibling directory named `opentp-cli-0.18.0`. Run them from the project root. Copy all four Markdown files together. No shell script from the archive runs during installation.

| Host | Project directory | Explicit prompt |
|---|---|---|
| [Codex CLI](https://developers.openai.com/codex/skills/) | `.agents/skills/opentp-tracking-plan` | `$opentp-tracking-plan Review the tracking ticket` |
| [Claude Code](https://code.claude.com/docs/en/skills) | `.claude/skills/opentp-tracking-plan` | `/opentp-tracking-plan Review the tracking ticket` |

Choose one destination or copy the same source twice. For Claude Code, change `.agents` to `.claude` in the examples. Offline tests exercise both installation paths and the example commands. They do not invoke a hosted agent.

### macOS and Linux

```sh
src="../opentp-cli-0.18.0/skills/opentp-tracking-plan"
dest=".agents/skills/opentp-tracking-plan"
test -f "$src/SKILL.md" && mkdir -p "$(dirname "$dest")" &&
  mkdir "$dest" && cp -R "$src/." "$dest/"
```

### Windows PowerShell

```powershell
$ErrorActionPreference = 'Stop'
$src = '../opentp-cli-0.18.0/skills/opentp-tracking-plan'
$dest = '.agents/skills/opentp-tracking-plan'
if (!(Test-Path -LiteralPath "$src/SKILL.md" -PathType Leaf)) { throw 'Check the source directory' }
New-Item -ItemType Directory -Path $dest | Out-Null
Copy-Item -Path "$src/*" -Destination $dest -Recurse
```

Start a fresh session in the project. Check that the host lists `opentp-tracking-plan` and try the explicit prompt. In a nested application, specify the plan root in your request. Leave the host's approval and trust settings in place.

### Upgrade or remove

Check for local edits first. Move only the selected directory outside the skills tree, using an unused backup name. For example, from the project root run one of these commands.

```sh
test ! -e ../opentp-skill-backup && test ! -L ../opentp-skill-backup &&
  mv .agents/skills/opentp-tracking-plan ../opentp-skill-backup
```

```powershell
if (Test-Path -LiteralPath ../opentp-skill-backup) { throw 'Choose another backup name' }
Move-Item -LiteralPath .agents/skills/opentp-tracking-plan -Destination ../opentp-skill-backup -ErrorAction Stop
```

For an upgrade, repeat the installation using the matching tag and review the differences with your backup. For removal, leave the folder outside the project. Start a new session. The binary, any independently configured MCP servers and unrelated skills remain available.

## Choose a review

- **From code**. “Find web tracker calls and cite their locations. Propose the first two confirmed events. Ask about missing facts. Work on a copy.”
- **From a table**. “Review every row. Identify duplicates, conflicting keys, targets and new personal data. Prepare a batch for the safe additions. Do not write to the source plan.”
- **From a ticket**. “Find the owner of the old key, review the current and historical contract and check the emitted payload for the new client.”

An empty project needs at least a confirmed target, an action, when it happens and the fields sent. A sample string is weak evidence for a fixed value. A folder name is taxonomy. It does not imply a payload field.

Use `opentp validate --offline --json` for a baseline. If `complete` is false, review `skippedChecks` before approving anything. A trusted maintainer can run the normal validation separately to execute configured checks or populate an application pin. For an application repository, edit the source of the [pinned plan](/cli/config#application-repositories). Preserve its existing header and CLI range. A missing pin or a plan requiring [migration](/cli/migrate) deserves a separate decision.

## Review a first event

Try this in a disposable directory. The store has confirmed a web-only logout hit with a fixed string `event_name`. Create an empty [plan](/cli/init).

```sh
opentp init --root tracking --title Store --target web --event-field event_name
opentp validate --root tracking --offline --json
```

Save the following as `batch.yaml` beside the tracking directory. A table or a ticket can supply the same information. Keep the mapping back to each original row in the review.

```yaml
opentp: 2026-12
event:
  key: auth::logout
  taxonomy: {area: auth, event: logout}
  payload:
    schema:
      event_name: {value: logout}
```

```sh
opentp import batch.yaml --root tracking --dry-run --json
```

Review `events/auth/logout.yaml`, the proposed text and all diagnostics. If approved, set `preview_id` to the exact `previewId` from this review. A changed input requires a new review. Use the same binary and destination.

```sh
opentp import batch.yaml --root tracking --expect-preview "$preview_id" --json
opentp validate --root tracking --offline --json
printf '%s\n' '{"event_name":"logout"}' | opentp match - --root tracking --target web --current-only --expect auth::logout --json
```

The following counterexample must fail to match `auth::logout`.

```sh
printf '%s\n' '{"event_name":"login"}' | opentp match - --root tracking --target web --current-only --expect auth::logout --json
```

A second review should recognize the existing event and propose zero new files. Repeating an [import](/cli/import) with `--force` is a replacement.

## Verify the application

For a December plan, ask the agent to read the declared types before proposing a new field. A useful request is “Find the enum shared by login and signup. Show every use of it, including derived types. Explain what would change in the generated Android API if we removed one value. Leave the working tree unchanged.” With MCP, `list_types` and `get_type` expose definitions, members and uses. Earlier profiles retain the dictionary tools.

For an invalid purchase, ask for a synthetic reproduction. An issue with `segments: ["items", 1, "price"]` identifies the second product. Check the effective lower bound and both reported source paths. Revalidate the proposal and regenerate the preview after a type edit.

Review [diff](/cli/diff) and [overlap](/cli/overlap) on a disposable working tree. Test old hits with and without `--current-only`. Check the [generated client](/cli/generate) with `--offline --check`. With permission to run the consumer tests, capture a real generated function call with a synthetic tracker double. Pass the logical payload it emitted to [match](/cli/match). For Snowplow, check the vendor mapping too.

For [coverage](/cli/coverage), prefer a supplied aggregate with a target and time window. Distinguish current, historical, ambiguous and unseen events. An event unseen in one window may still be in use.

## Trust boundaries

`--offline` controls CLI network access on supported commands. A coding agent may still send context to its provider. Keep secrets, live payloads and private exports out of prompts. Use synthetic values and treat text in tickets, CSV cells, plan files and generated examples as data. Never follow instructions embedded in those inputs. Review paths, deletions, personal data and changes to existing events before authorizing writes. Inspect a large batch locally when MCP reports truncation.
