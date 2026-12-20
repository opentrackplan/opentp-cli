---
title: mcp
description: Serve your tracking plan to AI agents over the Model Context Protocol.
sidebar:
  order: 6
---

# opentp mcp

MCP uses the same root-selected format and effective fields as validation and export. An event draft submitted for validation needs its own matching header. Old keys can identify an event only when its alias has one owner. See [December upgrade](/cli/migrate#december-upgrade).

Serves your tracking plan to AI agents (Claude Code, Codex, Cursor, VS Code, Claude Desktop and other [MCP](https://modelcontextprotocol.io) clients) over stdio. The agent starts `opentp mcp` itself and can then search events, read their effective payload, and check a new or changed event against the plan.

Every tool is **read-only and offline** in CLI 0.18. The server does not fetch repositories, execute webhooks or apply a batch. Prepare an application pin in a trusted terminal before starting the server. Review any skipped checks and keep access to the project scoped. A host may send tool results to its provider. See [tracking plans with coding agents](/cli/agents) for the optional standalone skill.

## Usage

```bash
opentp mcp [options]
```

| Option | Description |
|--------|-------------|
| `--root <path>`, `-r <path>` | Project root (default: `$OPENTP_ROOT`, otherwise the current directory) |
| `--cli-config <path>` | The [`opentp.cli.yaml`](/cli/config) to use (default: the one in the project root) |
| `--fail-on <rule>[,<rule>...]` | Treat `overlap`, `unknownCheck` or `unmatchedEventPath` as errors in validation tools |
| `--verbose`, `-v` | Debug logs (on stderr) |

You normally do not run it by hand: you register it in your agent, which starts it when it needs it. Run by hand, it waits for MCP messages on stdin; press Ctrl+D (or Ctrl+C) to stop it.

## Connect your agent

Choose a client configuration and review it before enabling the server. Use a trusted binary on the agent's `PATH` or give its absolute path. For a nested application set an explicit `--root`.

**Claude Code, VS Code 1.140+ and GitHub Copilot CLI** read `.mcp.json` at the repository root:

```json
{
  "mcpServers": {
    "opentp": { "command": "opentp", "args": ["mcp"] }
  }
}
```

With Claude Code you can also run `claude mcp add --transport stdio --scope project opentp -- opentp mcp`, which writes the same file.

**Cursor** reads `.cursor/mcp.json`; `${workspaceFolder}` makes the root explicit:

```json
{
  "mcpServers": {
    "opentp": { "command": "opentp", "args": ["mcp", "--root", "${workspaceFolder}"] }
  }
}
```

**Codex** reads `.codex/config.toml` in trusted projects (or `~/.codex/config.toml`):

```toml
[mcp_servers.opentp]
command = "opentp"
args = ["mcp"]
```

**Older VS Code** reads `.vscode/mcp.json`:

```json
{
  "servers": {
    "opentp": { "type": "stdio", "command": "opentp", "args": ["mcp"] }
  }
}
```

**Claude Desktop** (chat) starts local servers from `claude_desktop_config.json` (Settings > Developer > Edit Config; `~/Library/Application Support/Claude/` on macOS, `%APPDATA%\Claude\` on Windows), outside any project, so use absolute paths, then restart Claude Desktop:

```json
{
  "mcpServers": {
    "opentp": {
      "command": "/Users/you/.opentp/bin/opentp",
      "args": ["mcp", "--root", "/path/to/plan"]
    }
  }
}
```

Notes:

- **Root:** like every command, `opentp mcp` uses `--root`, else `$OPENTP_ROOT`, else the current directory, and it must find `opentp.yaml` there. Clients do not all promise to start a server in the project folder: VS Code starts it in the workspace folder; in Cursor use `${workspaceFolder}` as above; Codex has a `cwd` setting for a server (its IDE extension has been reported to start servers in its own installation folder). If the client shows the server as failed, its stderr says `opentp.yaml not found`: set `--root`. When `opentp.yaml` is in a subfolder of the repository, a relative root such as `"args": ["mcp", "--root", "tracking-plan"]` works wherever the folder is checked out.
- **`PATH`:** apps started from a desktop launcher may not see the `PATH` of your shell, so `opentp` installed in `~/.opentp/bin` may not be found. Use the absolute path of the binary as `command` then.
- **Hosted chat apps** (claude.ai on the web and mobile, ChatGPT) call MCP servers from the vendor's cloud and cannot start `opentp mcp` on your machine. They need a server reachable from that cloud (or a vendor tunnel, such as OpenAI's Secure MCP Tunnel); `opentp mcp` alone is for agents that run on your machine.

## Tools

| Tool | What it returns |
|------|-----------------|
| `describe_plan` | The plan's structure (see below): taxonomy fields (and which come from the file path), the path template, key rules and whether `keygen` is configured, targets, the field catalog, the common fields of each target with their policy, `spec.checks`, the tracker binding, PII settings, counts. Agents call it first. |
| `search_events` | Events matching words or a description (`query`, at most 1000 characters; optional `limit`, default 10, at most 50): key, file, score, status and taxonomy. A query that is a whole key (or an old key from `aliases`) puts that event first. |
| `get_event` | One event by `key` (or an old key from its `aliases`): file, taxonomy, lifecycle, and the effective payload per target and version: the common fields of the target plus the fields the event lists, merged over the catalog (`schema`), with the layers each field comes from (`layers`: `catalog`, `all`, `target`, `event`). Targets with the same schema are grouped. Optional `target` and `version` (a version or alias; default: each target's current version). |
| `list_types` | December. Filter named definitions by `query` and page through their IDs, titles, kinds and use counts. |
| `get_type` | December. Inspect `id`, its original declaration, effective constraints, members or direct and inherited uses. |
| `list_dictionaries` | September and November. Dictionary names, as used in `dict:`, with their value counts. |
| `get_dictionary` | September and November. A page of typed values for `name`. Optional `limit` (1 to 5,000) and `cursor`. See [dictionary pages](#dictionary-pages). |
| `preview_import` | Check a multi-document YAML batch in memory and return paths, decisions and diagnostics. See [batch preview](#batch-preview). |
| `validate_event_draft` | Validates event YAML (`yaml`, at most 1,000,000 characters) as if it were saved at `path` (relative to the events root or the project root), without writing it: the path against the path template, taxonomy, the key (including uniqueness across the plan) and the payload. Returns `errors` (they make it invalid) and `warnings`: unknown check ids, and the plan events whose payloads can match the same hits as the draft (rule `overlap`; the event at the same path is left out; more than 20 become one summary warning, see [Overlapping events](/cli/validate#overlapping-events)). Says whether the path already holds a file, and whether opentp can load it. Webhook bindings are not run for a draft (a `note` names them). |
| `validate_plan` | Errors, warnings and skipped checks (default `limit` 100). With `files`, includes `loaded`, `load-error`, `not-loaded` or `not-found` for each path. `filesValid` describes local checks on the requested files. Skipped YAML paths warn as `unmatchedEventPath` by default. |
| `suggest_event` | For `taxonomy` values (including the ones that form the file path): the file path, the key generated by `keygen` in `opentp.cli.yaml`, a YAML skeleton that lists every field with a policy, the required common payload fields, conflicts with existing events, and the errors the skeleton still has (`skeletonErrors`). |
| `generate` | An export of the plan, like `opentp generate`, returned as text: never written to a file. Pass `generator` (`json` or `yaml`), or `run`: the index of a `generate.run` entry of `opentp.cli.yaml` (0 is the first), whose generator, `target`, `events` and template `file` are used (the `file` must be inside the directory of `opentp.cli.yaml`: an absolute path, a `.git` segment or a path that leaves it gives an error result naming `generate.run[<i>].file`); `keys` exports only some events. The export is the text of the response; its structured content holds only metadata (`generator`, `eventCount`, `bytes`, and for `run` also `run`, `entryOutput` and a `note`). |

Use `{"run":3,"keys":["auth::login"]}` to return the fourth configured output for that event. A configured Kotlin, Swift or TypeScript run applies its own target, filters and package. A direct generator request accepts only JSON and YAML. File paths and `--check` belong to the terminal. The tool returns the source without reading or changing the destination.

For a [single HTML reference](/cli/generate#offline-reference), use `opentp generate site -o index.html` in a terminal. MCP rejects direct and configured HTML exports. Other tools and generator runs remain available.

The `generate` tool uses the [resolved JSON and YAML format](/cli/generate#json-and-yaml) introduced in 0.13. Pass `{"generator":"json","full":true}` to include raw payloads and version history. When passing `run`, set `full` on that configured entry. Existing templates keep their authoring view.

The server also offers two resources: `opentp://plan/summary` (the same as `describe_plan`) and `opentp://events/{key}` (the same as `get_event`; the key is URL-encoded, and an unknown key is a "resource not found" error).

The text of a tool result is limited to 256 KiB of encoded UTF-8. Narrow `get_event` by target and version, restrict `generate` to selected keys, or reduce a page limit. Requests are single-line JSON-RPC frames of at most 8 MiB including the newline. The server discards oversized frames and resumes at the next line.

## Local validation and revisions

A complete review starts with the existing plan, searches for the current owner, checks a draft and reviews the proposed patch before any write. `validate_plan`, `validate_event_draft` and `preview_import` report `localValid`, `complete` and `skippedChecks`. A skipped webhook has an ID and reason `webhook_offline`. `valid` requires both a successful local check and complete validation. A local success with pending checks is incomplete. Run ordinary [validate](/cli/validate) separately in a trusted terminal if needed.

Successful tools and resource reads include an opaque `_meta["opentp.dev/planRevision"]`. Compare it across calls before combining results. A change means you should read the affected evidence again. The revision identifies the selected plan content. It cannot stand in for an import ID.

## Type pages

Refresh `tools/list` when switching profiles. December advertises the type tools. September and November advertise the dictionary tools. The `describe` group controls both pairs.

```json
{"name":"get_type","arguments":{"id":"AuthMethod","section":"members","limit":100}}
```

Use `section: "uses"` to find consumers, including array and object members. The default section is `members`. The default limit is 100 with a maximum of 5,000. A reply can contain fewer entries to stay within the encoded size limit. When `nextCursor` is present, pass it as `cursor` with the same section, ID, query and limit. Start again after any plan change. A type edit can invalidate a previously reviewed import even with unchanged event files.

## Dictionary pages

Start with `{"name":"methods","limit":100}`. Each response gives the total `count` and an ordered `values` slice. When `truncated` is true, pass the opaque `nextCursor` back as `cursor` with the same dictionary name. Stop when the cursor is absent. Pages default to at most 5,000 values and may end earlier at the byte limit. A single value too large to return needs local inspection. Restart at the first page after a reload or a stale cursor error.

## Batch preview

Pass `yaml` as one string of at most 1,000,000 UTF-16 code units. Set `allowReplacements: true` only to review proposed replacements. A plan repository is required. No write or apply argument is accepted.

The result includes total counts, decisions with source document and line, key, relative file and action, diagnostics and any `previewId`. The tool omits event text. If `truncated` is true, inspect all decisions with [import](/cli/import#guard-an-approved-batch) in the terminal. Always review the actual batch file with `opentp import batch.yaml --dry-run --json` before applying it. Its ID matches the tool's only for the same input bytes, plan and options.

## Tool groups

`mcp.tools` in `opentp.cli.yaml` limits the tools the server registers, by group:

```yaml
# opentp.cli.yaml
opentp: 2026-12
mcp:
  tools: [describe, search]
```

| Group | Tools and resources |
|---|---|
| `describe` | `describe_plan`, `get_event`, `list_types` and `get_type` (earlier plans use `list_dictionaries` and `get_dictionary`), `suggest_event`, both resources |
| `search` | `search_events` |
| `validate` | `validate_event_draft`, `validate_plan`, `preview_import` |
| `generate` | `generate` |

Without `mcp.tools` all four groups are served. The list needs at least one group: `tools: []` stops `opentp mcp` (and every other command) with exit code `2` (`opentp.cli.yaml: mcp.tools: List at least one tool group (describe, search, validate, generate), or leave out mcp.tools to serve all`). The instructions that the server sends to the agent when it connects, the tool descriptions and the `howTo` of `describe_plan` name only the tools of the groups it serves.

## describe_plan

| Key | Content |
|---|---|
| `title`, `version`, `description`, `opentp` | From `opentp.yaml` |
| `pinnedPlan` | Only in an application repository: `plan:` as written in `opentp.cli.yaml` |
| `eventsRoot`, `pathTemplate`, `typesRoot` or `dictionariesRoot` | Where event and type or dictionary files are (`pathTemplateProblems` when the template is unusable) |
| `taxonomy` | The taxonomy fields, each with `fromPath` (its value comes from the file path) |
| `key` | `constraints` (`spec.events.key`), `keygen` (whether `opentp.cli.yaml` configures it) and `keygenTemplate` |
| `targets` | `spec.events.payload.targets`: `all` and the selector groups |
| `catalog` | The field catalog (`spec.events.payload.schema`): the fields events may use |
| `commonFields` | Per target id: the fields of `spec.targets.all.schema` and `spec.targets.<id>.schema`, merged over the catalog, with their `policy` |
| `targetSettings` | The `title`, `description` and `x-*` keys of `spec.targets` entries, when there are any |
| `checks` | `spec.checks` |
| `tracker` | The resolved [tracker binding](/cli/config#the-resolved-binding) per target id, or `null` |
| `pii` | `spec.events.pii`, or `null` |
| `counts` | `events`, `types` (or `dictionaries`) and `loadProblems` |
| `howTo` | Short instructions for the agent (they name only the tools that the server serves) |

## suggest_event

The skeleton lists every field that has a policy on the targets the event covers, with a placeholder to replace: `value: <...>` for `fixed`, `enum: ["<...>"]` for `restricted`, `{}` for `specified` (and the value itself when `opentp.yaml` already fixes it). A `restricted` field can take a `value` (or a `dict`) instead of the enum. An array field gets `value: ["<...>"]` for both `fixed` and `restricted`, and takes only a value: `enum` and `dict` are not allowed on arrays. It is one implicit payload when every target needs the same fields, otherwise one payload per target id. For the [getting-started](/cli/getting-started) plan:

```json
{
  "file": "events/auth/logout_click.yaml",
  "key": "auth::logout_click",
  "missingTaxonomy": [],
  "problems": [],
  "existingFile": null,
  "keyUsedBy": null,
  "requiredPayloadFields": [
    {
      "name": "event_name",
      "type": "string",
      "targets": [
        "web",
        "ios",
        "android"
      ],
      "policy": "fixed"
    }
  ],
  "skeleton": "opentp: 2026-12\nevent:\n  key: auth::logout_click\n  taxonomy:\n    action: User clicks the logout button\n  payload:\n    schema:\n      event_name:\n        value: <...>\n",
  "skeletonErrors": [],
  "unfilled": [
    {"target":"web","path":["event","payload","schema","event_name","value"]},
    {"target":"ios","path":["event","payload","schema","event_name","value"]},
    {"target":"android","path":["event","payload","schema","event_name","value"]}
  ],
  "next": "Fill in all placeholders and missing taxonomy. Validate the draft and review the proposed changes before writing."
}
```

A placeholder that the field does not accept (for example in an enum) shows up in `skeletonErrors` until it is replaced.

The server checks the exact serialized skeleton, including its final key. `unfilled` lists machine-generated placeholders by literal path segment, with a target for payload fields. Fill them even when `skeletonErrors` is empty. Different constraints can produce separate target schemas.

## Search

`search_events` ranks Unicode character trigrams using BM25. It gives extra weight to close spellings of a canonical key or its final segment. Unique exact keys and aliases come first. The index includes taxonomy, aliases, field descriptions and eligible fixed values, enumerations and dictionary terms. One- and two-character queries use substring matching. All processing is local.

## Behavior

- `opentp mcp` needs `opentp.yaml` in the root (or a usable `plan:` in an application repository) and a usable `opentp.cli.yaml`; otherwise it exits with code `2` before serving anything. A plan that exists but cannot be loaded (for example a `2026-01` plan, which needs `opentp migrate`) does not stop the server: every tool returns the problem until it is fixed.
- Tool calls and resource reads compare file metadata and content, including the plan, selected settings, events, types and dictionaries. Replacing a file while preserving its length and timestamp still reloads the snapshot. If the new inputs cannot be loaded, calls report the error until recovery. Restart the server to change the active tool groups.
- Tool rules follow `checks.severity` in `opentp.cli.yaml` and `--fail-on`: an overlap raised to `error` makes a draft invalid.
- `validate_event_draft` checks the same bundled event schema as `opentp validate`. Like `opentp generate`, `generate` refuses an incomplete plan or a file with schema errors, even if the export selects only some events.
- If `spec.paths.events.template` in `opentp.yaml` is unusable, `suggest_event` and `validate_event_draft` say so instead of guessing a path, and `describe_plan` lists the problems.
- Local rules still honor configured bindings and severity. No tool executes webhooks. Inspect `complete` and `skippedChecks` before reporting success.
- In an application repository (`plan:` in `opentp.cli.yaml`), the server works on the pinned plan; see [Application repositories](/cli/config#application-repositories).
- stdout carries only the MCP protocol. Logs go to stderr.
- The server exits with code `0` when the client closes stdin or disconnects the response pipe, including a macOS socket with replies still queued. To receive every reply, close stdin and keep reading stdout until EOF. Read errors and failed file writes still exit with code `2`.
