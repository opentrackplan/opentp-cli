# OpenTrackPlan

**Tracking plans in Git.** Define analytics events in YAML, test real hits and review changes before merge.

[![License](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](https://opensource.org/licenses/Apache-2.0)
[![CI](https://github.com/opentrackplan/opentp-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/opentrackplan/opentp-cli/actions/workflows/ci.yml)

## Catch analytics mistakes before merge

A web checkout sends `{"event_name":"pay","kind":"express"}`. A change lets the ordinary payment accept any string for `kind`. Now one hit fits both `checkout::pay` and `checkout::express`.

[Try the checkout example](https://opentp.dev/demo/) without installing anything. The proposed change fails the [CI review](docs/ci.md) with one new overlapping pair. The fix accepts `normal` and `gift` on the ordinary event and leaves `express` to the express event. Both required policies pass.

After extracting the example, run this from its directory with [OpenTP](#installation).

```sh
opentp serve --root proposed --coverage hits.jsonl --port 0
```

[Start with one event](#first-event) or [review it with an agent](docs/agents.md). You can also [generate a single offline HTML reference](docs/generate.md#offline-reference) for a teammate.

CLI 0.18.0 reads OpenTrackPlan **2026-12**, **2026-11** and **2026-09**.
The [specification](https://github.com/opentrackplan/opentp-spec) defines the
format. Each file declares the same `opentp` version as the root. Existing
September plans can stay on September. For January and September copies,
[preview the November upgrade](docs/migrate.md#november-upgrade) before writing.

## Installation

The `opentp` CLI is distributed only as standalone binaries for macOS (arm64 and x64), Linux (x64) and Windows (x64). They do not need Node.js.

**macOS / Linux:**
```bash
curl -fsSL https://opentp.dev/install | bash
```

**Windows (PowerShell):**
```powershell
irm https://opentp.dev/install.ps1 | iex
```

The installers download the latest [GitHub release](https://github.com/opentrackplan/opentp-cli/releases) into `~/.opentp/bin` and verify it against the `SHA256SUMS` file of the same release (releases up to 0.7.4 have none and install with a warning). To pin a version, set `OPENTP_VERSION` on the shell that runs the script (not on `curl`):

```bash
curl -fsSL https://opentp.dev/install | OPENTP_VERSION=0.18.0 bash
```

```powershell
$env:OPENTP_VERSION = "0.18.0"; irm https://opentp.dev/install.ps1 | iex
```

**Manual download:** every [GitHub release](https://github.com/opentrackplan/opentp-cli/releases) has four binaries, `opentp-mac` (macOS arm64), `opentp-mac-intel` (macOS x64), `opentp-linux` (Linux x64) and `opentp.exe` (Windows x64), and a `SHA256SUMS` file. Download the binary for your platform and `SHA256SUMS`, verify the binary, and put it on your `PATH` as `opentp`:

```bash
curl -fsSL -O https://github.com/opentrackplan/opentp-cli/releases/latest/download/opentp-linux \
  -O https://github.com/opentrackplan/opentp-cli/releases/latest/download/SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS   # macOS: shasum -a 256 --check --ignore-missing SHA256SUMS
chmod +x opentp-linux
mv opentp-linux ~/.local/bin/opentp             # any directory on your PATH
```

On Windows, compare `(Get-FileHash .\opentp.exe -Algorithm SHA256).Hash` with the `opentp.exe` line of `SHA256SUMS`.

> **The npm package `opentp` is obsolete.** The CLI is not published to npm. The old npm package (last version 0.5.0, spec `2025-06`) cannot read current plans; if you installed it, remove it with `npm uninstall -g opentp`.

### Building from source

Building from source needs rustup, a C/C++ toolchain and CMake. The repository pins Rust in `rust-toolchain.toml` and its dependencies in `Cargo.lock`. The public installers use the latest published release. To try a development branch, check it out before building.

```bash
git clone https://github.com/opentrackplan/opentp-cli.git
cd opentp-cli
(cd ui && npm ci --ignore-scripts && npm run build)
cargo build --release --locked --features embed-ui
./target/release/opentp --version
```

Node.js 24 and npm build the reference UI once. The executable runs standalone, including `serve` and `generate site`. For development on the other commands, `cargo build --release --locked` works with Rust alone and omits both UI features. Git is needed for a Git baseline or an uncached Git dependency.

See [Contributing](CONTRIBUTING.md) and the [executable checks](tests/compat/README.md) to test the Rust CLI.

## First event

Assume a web application sends `{"event_name":"logout"}`. Start in an empty directory with the [installed CLI](#installation). For an existing plan, check the selected root and its CLI range first. Validate offline, review any skipped checks and try a redacted hit from a known target.

```sh
opentp --version
opentp init --root tracking --target web --event-field event_name
```

Save these seven lines as `batch.yaml` beside `tracking/`. The taxonomy chooses the file path. The payload rule decides which hits belong to this event.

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

Read the proposed `events/auth/logout.yaml`, the action, checks and diagnostics. Only after approving this exact proposal, paste its `previewId` at the prompt. Stop on any error or changed input and review again.

### Bash

```bash
read -r -p 'Approved previewId: ' preview_id
opentp import batch.yaml --root tracking --expect-preview "$preview_id" --json &&
  opentp validate --root tracking --offline --json &&
  printf '%s\n' '{"event_name":"logout"}' | opentp match - --root tracking --target web --current-only --expect auth::logout --json
```

### PowerShell

```powershell
$preview_id = Read-Host 'Approved previewId'
opentp import batch.yaml --root tracking --expect-preview "$preview_id" --json
if ($LASTEXITCODE -ne 0) { throw 'Import failed' }
opentp validate --root tracking --offline --json
if ($LASTEXITCODE -ne 0) { throw 'Validation failed' }
'{"event_name":"logout"}' | opentp match - --root tracking --target web --current-only --expect auth::logout --json
if ($LASTEXITCODE -ne 0) { throw 'Unexpected match' }
```

Expect one event, `complete: true` and one current match. For a UTF-8 file, replace the pipe and `match -` with `opentp match hit.json` and the same flags. Replacing `logout` with `login` in the hit must exit 1. Importing the same path again reports a conflict. An existing event can be reviewed in place.

```sh
opentp generate site --root tracking --offline -o dist/index.html
opentp serve --root tracking --port 0
```

Open `tracking/dist/index.html` to browse offline. The last command prints the live local address. Stop it with Ctrl+C.

## Manual example

The following example adds a field catalog and a fuller taxonomy. Use a separate directory.

### 1. Create `opentp.yaml`

```yaml
# yaml-language-server: $schema=https://opentp.dev/schemas/2026-12/opentp.schema.json
opentp: 2026-12

info:
  title: My App Tracking Plan
  version: 1.0.0

spec:
  paths:
    events:
      root: /events
      template: "{area}/{event}.yaml"

  events:
    key:
      minLength: 3
      maxLength: 160
      pattern: "^[a-z0-9_]+::[a-z0-9_]+$"
    taxonomy:
      area:
        title: Area
        type: string
        required: true
      event:
        title: Event
        type: string
        required: true
      action:
        title: Action
        type: string
        required: true
    payload:
      targets:
        all: [web, ios, android]
      # The field catalog: the fields events may use
      schema:
        auth_method:
          type: string
          enum: [email, google, github]
        dimension_1:
          type: string
          name: orgType
          title: Organization Type
          example: enterprise

  # Common fields: part of every event on a target
  targets:
    all:
      schema:
        event_name:
          type: string
          policy: fixed
```

The **catalog** (`spec.events.payload.schema`) lists the fields an event may use; **common fields** (`spec.targets.all.schema`, or `spec.targets.<target>.schema`) are part of every event. `policy: fixed` makes every event set the field's `value`.

### 2. Create `opentp.cli.yaml` (optional)

CLI settings live next to the plan. Key generation, for example, lets `opentp validate` check every key and `opentp fix` rewrite the wrong ones:

```yaml
# yaml-language-server: $schema=https://opentp.dev/schemas/cli/opentp.cli.schema.json
opentp: 2026-12
cli: ">=0.18 <0.19"

keygen:
  template: "{area | slug}::{event | slug}"
  transforms:
    slug:
      - lower
      - trim
      - replace:
          from: " "
          to: "_"
      - truncate: 160
```

### 3. Create Events

```yaml
# events/auth/login_click.yaml
# yaml-language-server: $schema=https://opentp.dev/schemas/2026-12/event.schema.json
opentp: 2026-12

event:
  key: auth::login_click

  taxonomy:
    action: User clicks the login button

  payload:
    schema:
      event_name:
        value: login_click
      auth_method:
        required: true
      dimension_1: {}
```

Note: taxonomy fields referenced in `spec.paths.events.template` (e.g. `area`, `event`) are extracted from the file path, so you don't need to duplicate them in `event.taxonomy`.

Event fields take their type (and enum, name, title, example) from the catalog or the common fields. Use `name` when a payload field key is a transport or vendor slot, but the field has a clearer logical/code-facing name. `example` provides a representative value for documentation, mock data, and generators.

### 4. Validate

```bash
opentp validate
# ✓ All events are valid count=1
```

The CLI bundles versioned JSON Schemas for `opentp.yaml`, events and types. Both `validate` and `generate` check file structure offline. For example, `required: "true"` is an error. Write `required: true` to make the generated parameter mandatory.

`opentp validate` also checks the plan as a whole. Unreadable event or type files, unknown fields, failed key generation, checks that throw and configuration problems such as unknown transform steps or target ids produce errors (exit code `1`). If a YAML file under the events root does not match the path template, `validate` and `fix` warn and skip it. Use `--json` to see every skipped path. These warnings, unknown check ids and overlapping events leave the exit code unchanged by default. See [docs/validate.md](docs/validate.md).

### Upgrading a plan

Preview December on a disposable copy of a `2026-01`, `2026-09` or `2026-11` plan.
Review `fileMap`, `types`, `apiChanges`, skipped paths, `presenceChanges`, `exceptions` and `blockers`. Use the resulting `previewId` with `--expect-preview` for a checked write.

```bash
opentp migrate --root ./copy --to 2026-12 --dry-run --json
opentp migrate --root ./copy --to 2026-12
opentp validate --root ./copy
opentp migrate --root ./copy --to 2026-12 --check
```

Use `--accept-required-values` only if every reported optional constant should
be present on every affected hit. Resolve all other blockers in the source.
Update the plan and application pins, for example `cli: ">=0.18 <0.19"`,
together with `OPENTP_VERSION`, CI images and editor URLs.

Plain `opentp migrate` keeps the original January to September route.
A repository that stays on `2026-01` can keep `OPENTP_VERSION=0.9.1`.
See [the migration guide](docs/migrate.md).

## Observe processed events

Point the CLI at a file or pipe of logical payloads with fields at the top level.
One valid, uniquely identified current hit covers that event on its target.
See the [coverage guide](docs/coverage.md) for source setup and a [worked example](tests/data/silver).

```sh
opentp coverage silver.jsonl --target web
cat silver.jsonl | opentp coverage - --target web --json

# Stream a growing file or inspect a static export in the reference
opentp coverage silver.jsonl --target web --window 15m --metrics
opentp serve --coverage silver.jsonl --target web
```

Use any reader that emits one processed JSON object per line. Examples for
[kcat and ClickHouse](docs/coverage.md#external-readers) keep credentials,
queries, offsets and retries in the upstream client. The CLI automatically
uses up to four matching workers. Use `--workers 1` to process hits inline.
The optional [Prometheus endpoint](docs/coverage.md#prometheus) serves aggregate
counts on `127.0.0.1:9108/metrics` by default.

## CLI Commands

| Command | Description                                         |
|---------|-----------------------------------------------------|
| [`opentp init --target web`](docs/init.md) | Create an empty tracking plan. Add `--dry-run` for a preview. |
| `opentp validate` | Validate the plan (the default command) |
| `opentp fix` | Rewrite `event.key` from `keygen` in `opentp.cli.yaml` (only the key's text changes; comments and formatting stay), then validate |
| [`opentp match hit.json --target web`](docs/match.md) | Recognize one logical JSON hit and validate every matching version |
| [`opentp coverage silver.jsonl --target web`](docs/coverage.md) | Measure current event coverage and explain historical, ambiguous and invalid traffic from a JSONL file or stdin |
| [`opentp overlap`](docs/overlap.md) | Inspect every intersecting event pair and replay recognition examples |
| [`opentp diff`](docs/diff.md) | Compare working files with a local commit or another plan and optionally fail CI |
| [`opentp serve`](docs/serve.md) | Browse the plan, search and test a hit in a local read-only reference |
| [`opentp generate json`](docs/generate.md#json-and-yaml) | Export plan metadata and an event array with resolved taxonomy and current fields |
| `opentp generate yaml` | Export the same document as YAML |
| `opentp generate json --full` | Keep the previous authoring view with raw payloads and version history. YAML also accepts `--full` |
| `opentp generate ts --target <id>` | Self-contained TypeScript module of the target: one typed function per event that calls the tracker |
| `opentp generate kotlin --target android` | Generate a typed Kotlin client. Use `--package com.example.analytics` to set its package |
| `opentp generate swift --target ios` | Generate a typed Swift client |
| `opentp generate --check` | Check all configured outputs without changing them. Add `--check -o <path>` to a named generator for a single file |
| `opentp generate` | Run the `generate.run` entries of `opentp.cli.yaml` |
| `opentp migrate` | Upgrade `2026-01` to `2026-09` by default. Pass `--to 2026-12` to upgrade January, September or November. |
| `opentp mcp` | Serve the plan to AI agents over MCP (stdio, read-only tools) |
| `opentp import <file>` | Validate YAML documents separated by `---` and write each event to a distinct file. Two documents targeting the same path always fail the batch, even with `--force`. |
| `opentp --help` | Show help                                           |
| `opentp --version` | Show version                                        |

### Generate typed tracking calls

```sh
opentp generate ts --target web -o src/Analytics.ts
opentp generate kotlin --target android --package com.example.analytics -o app/Analytics.kt
opentp generate swift --target ios -o Sources/App/Analytics.swift
```

Use target IDs from your plan. [Generated clients](docs/generate.md#kotlin-and-swift) use the current payload, omit fixed arguments and preserve enumerated values. Use a [provider binding](docs/generate.md#tracker-bindings) or pass your Snowplow tracker or a generic callback. In `opentp serve`, open **Tracking code** on an event to copy a call for your target.

### Review a hit and a change

```sh
printf '%s\n' '{"event_name":"login_click","auth_method":"email"}' |
  opentp match - --target web --expect auth::login_click --json
opentp overlap --event auth::login_click
opentp diff --base HEAD --fail-on breaking,new-overlap
opentp serve --port 0
```

Run these commands in the example plan above. Git comparisons require a committed baseline. The four commands read local files without running webhooks. A successful `match` means one key recognized the hit and at least one of its versions passed validation. A valid version of one key cannot remove ambiguity with another.

**Upgrading to 0.13** changes the default `generate json` and `generate yaml` output, including configured runs and MCP exports. Consumers can now iterate `events` and read `event.payload.web.fields` directly. Folder captures, filename captures and explicit taxonomy all appear under `event.taxonomy`. For the previous format pass `--full` or set `full: true` in the corresponding run. Review any `<0.13` version pin before upgrading.

### Options

```bash
opentp validate --root ./my-project     # Custom project root (-r; default: $OPENTP_ROOT or cwd)
opentp validate --cli-config ci.opentp.cli.yaml   # Another opentp.cli.yaml (relative to cwd)
opentp validate --verbose               # Debug logs on stderr (-v)
opentp validate --json > report.json    # Machine-readable result; stdout holds only the JSON
opentp validate --fail-on overlap              # Fail on overlapping events
opentp validate --fail-on unmatchedEventPath   # Fail on skipped YAML paths
opentp generate json -o events.json     # Write to a file (relative to --root) instead of stdout
opentp generate json | jq '.events | length'   # stdout is complete and parseable
```

Logs go to stderr; stdout carries only the report, the `--json` document, the generator output, the list of migrated files, or the MCP protocol (`opentp mcp`). Arguments are strict: an unknown command or option (`opentp valdiate`), an option the command does not accept, or an unexpected argument exits with code `2`. Run `opentp --help` for every option.

| Exit code | Meaning |
|-----------|---------|
| `0` | Success (warnings do not change the exit code) |
| `1` | A hit failed to match uniquely and validly, an expectation or diff policy failed, validation or generation failed, a plan cannot be loaded completely, migration needs review `generate --check` found drift or `migrate --check` found pending edits |
| `2` | Usage or configuration error: unknown command or option, invalid `OPENTP_LOG_LEVEL`, unknown generator, `opentp.yaml` missing or invalid (including a `2026-01` plan), `opentp.cli.yaml` not usable, `fix` without `keygen` |

### opentp.cli.yaml

Use `opentp.cli.yaml` next to `opentp.yaml` or pass `--cli-config` to choose another file. Configure key generation with `keygen`, check bindings and severities with `checks`, tracker fields with `tracker`, generator runs with `generate` and MCP tool groups with `mcp`. Application repositories use `plan` to select a directory or a Git plan pinned to a tag or commit. See [the configuration guide](docs/config.md).

### Coding agents and local MCP

Copy the optional [tracking plan skill](skills/opentp-tracking-plan/SKILL.md) from the matching tag. Follow the [setup and review guide](docs/agents.md) for a new plan, a table or an application change. Use `opentp validate --offline --json` to see local errors and skipped checks. For an approved batch use `opentp import batch.yaml --expect-preview "$preview_id" --json` with the ID from the reviewed dry run.

`opentp mcp` lets an agent search and inspect the plan, browse named types and their uses, check drafts and preview a batch without writing any files. MCP operates offline. Prepare pinned Git plans separately and review any skipped webhook checks. A repository with a `cli` range ending at `<0.16` needs a pin review. For a client supporting `.mcp.json`, a project configuration can look like this.

```json
{
  "mcpServers": {
    "opentp": { "command": "opentp", "args": ["mcp"] }
  }
}
```

Tools: `describe_plan`, `search_events`, `get_event`, `list_types`, `get_type` (older plans use `list_dictionaries` and `get_dictionary`), `preview_import`, `validate_event_draft`, `validate_plan`, `suggest_event`, `generate`. Configuration for other clients and details: [docs/mcp.md](docs/mcp.md).

## Key Concepts

### Taxonomy vs Payload

| | Taxonomy | Payload |
|-|----------|---------|
| **Purpose** | Organize events for humans | Send data to analytics |
| **Contains** | area, event, action, owner | event_name, dimensions, properties |
| **Used for** | Folder structure, search, ownership | Amplitude, Mixpanel, GA |

They are intentionally separate for flexibility.

### Named types

A December plan can keep shared definitions under `spec.paths.types.root`. The relative path without the YAML suffix is the type ID. Write `type: AuthMethod` wherever the same choice applies. A title is optional.

```yaml
# types/AuthMethod.yaml
opentp: 2026-12
type: string
enum: [email, google, apple]
```

```yaml
# In opentp.yaml, under spec.events.payload
schema:
  auth_method: {type: AuthMethod}
  items: {type: array, items: {type: Product}}
```

```yaml
# types/Product.yaml
opentp: 2026-12
type: object
properties:
  product_id: {type: string, required: true}
  price: {type: number, minimum: 0, required: true}
```

[Orchard](tests/data/december/orchard) shares one Kotlin `Analytics.Types.AuthMethod` between login and signup. Its purchase has a list of products. A bad second price reports `["items", 1, "price"]`. [Labels](tests/data/december/labels) reuses one composite string in a filename, a payload and a list. September and November keep their dictionary files and `dict` references.

### Catalog, common fields and policy

`spec.events.payload.schema` is the field catalog: the fields an event may list (each with a `type`). `spec.targets.all.schema` and `spec.targets.<target>.schema` hold the common fields, which are part of every event on that target. An event field is merged over both (it needs no `type` of its own), and a field that is in neither is an error. A `policy` on a catalog or common field says what every event must write: `specified` (list the field), `restricted` (a narrower finite domain or a fixed value where supported) or `fixed` (a `value`).

### Transforms

Transforms modify taxonomy values when event keys are generated (`keygen.transforms` in `opentp.cli.yaml`). See [docs/transforms.md](docs/transforms.md).

| Transform | Description |
|-----------|-------------|
| `lower` | Lowercase |
| `upper` | Uppercase |
| `trim` | Remove whitespace (or the characters in `chars`) at both ends |
| `replace` | Replace every occurrence of a literal substring |
| `truncate` | Limit length |
| `collapse` | Remove every character outside `A-Z`, `a-z`, `0-9` |
| `keep` | Keep only the characters of a character class |
| `to-snake-case` | Convert to snake_case |
| `to-kebab` | Replace every run of non-alphanumeric characters with `-` (case unchanged) |
| `to-camel-case` | Convert to camelCase |
| `to-underscore` | Replace every run of non-alphanumeric characters with `_` (case unchanged) |
| `transliterate` | Character mapping |

### Validation Checks

Use constraints such as `minLength`, `maximum`, `pattern` and `format` for portable validation. A named check in `checks: { <id>: <params> }` can be defined in `spec.checks`, bound in `opentp.cli.yaml` or built into the CLI.

```yaml
# opentp.yaml
spec:
  checks:
    jira-key:
      pattern: "^[A-Z]+-[0-9]+$"
  events:
    taxonomy:
      area:
        title: Area
        type: string
        minLength: 1
        maxLength: 50
        pattern: "^[a-z_]+$"
        checks:
          starts-with: "a"
      ticket:
        title: Ticket
        type: string
        checks:
          jira-key: true
```

Built-in checks: `max-length`, `min-length`, `pattern`, `starts-with`, `ends-with`, `contains`, `not-empty`. An id that nothing defines is a warning (`unknownCheck`), so a plan can carry checks for other tools. See [docs/rules.md](docs/rules.md).

### Webhook Validation

Webhooks are bound in `opentp.cli.yaml` and referred to by id in the plan (`ticket-exists: true`):

```yaml
# opentp.cli.yaml
opentp: 2026-12

checks:
  bindings:
    ticket-exists:
      webhook:
        url: https://tickets.example.com/api/check
        headers:
          Authorization: "Bearer ${TICKETS_TOKEN}"
        timeout: 5000
        retries: 2
```

A webhook may read only the variables listed in `OPENTP_WEBHOOK_ENV` in the environment of the run (e.g. `OPENTP_WEBHOOK_ENV=TICKETS_TOKEN opentp validate` in CI); unset, it may read none. It limits which variables are read, not where they are sent: whoever can change `opentp.cli.yaml` can point a binding at another URL, so protect that file like code and do not run webhook checks that use secrets on untrusted changes. See [docs/rules.md](docs/rules.md).

## Extending the CLI

For custom validation, start with [portable checks](docs/rules.md), a built-in check with parameters or a webhook. Combine [key generation steps](docs/transforms.md) into a pipeline. Use [templates](docs/generate.md#template) for custom text output.

For behavior that needs new code, add a check, transform or generator to the [Rust source](CONTRIBUTING.md#code-style-and-extensions) and rebuild with `(cd ui && npm ci --ignore-scripts && npm run build)
cargo build --release --locked --features embed-ui`. TypeScript, Kotlin and Swift generation ships in the same binary.

Version 0.12 removes JavaScript plugins. See [upgrading the CLI](docs/config.md#upgrading-the-cli) for removed options and settings.

## Project Structure

```
my-tracking-plan/
├── opentp.yaml                 # The plan
├── opentp.cli.yaml             # CLI settings (optional)
├── events/                     # Event definitions
│   └── {area}/{event}.yaml
└── types/               # Reusable types
    ├── taxonomy/
    │   └── areas.yaml
    └── data/
        └── application_id.yaml
```

See `tests/data/coverage-valid/` for a complete working example used by the CLI test suite.

## JSON Schemas

IDE autocompletion and validation:

```yaml
# yaml-language-server: $schema=https://opentp.dev/schemas/2026-12/event.schema.json
opentp: 2026-12
event:
  key: auth::login_click
  taxonomy:
    action: User clicks the login button
  payload:
    schema:
      event_name:
        value: login_click
```

Available schemas:
- `https://opentp.dev/schemas/2026-12/opentp.schema.json`: the plan (`opentp.yaml`)
- `https://opentp.dev/schemas/2026-12/event.schema.json`: events
- `https://opentp.dev/schemas/2026-12/type.schema.json`: types
- `https://opentp.dev/schemas/cli/opentp.cli.schema.json`: CLI settings (`opentp.cli.yaml`; this repository's `schemas/opentp.cli.schema.json`)

## Enterprise Installation

To install from an internal mirror of the release assets, set `OPENTP_DOWNLOAD_BASE` to the mirror's `.../releases/download` URL. Set it on `bash` (the shell that runs the installer), not on `curl`:

```bash
curl -fsSL https://opentp.dev/install | \
  OPENTP_DOWNLOAD_BASE="https://github.mycompany.com/<org>/opentp-cli/releases/download" bash
```

```powershell
$env:OPENTP_DOWNLOAD_BASE = "https://github.mycompany.com/<org>/opentp-cli/releases/download"
irm https://opentp.dev/install.ps1 | iex
```

How the download URL is built:

| | URL |
|---|---|
| Pinned (`OPENTP_VERSION=0.7.4`) | `$OPENTP_DOWNLOAD_BASE/v0.7.4/<asset>` |
| Latest (default) | The tag is read once from the redirect of `$OPENTP_DOWNLOAD_BASE` without the trailing `/download`, then `/latest/download/<asset>`; the binary and `SHA256SUMS` are then downloaded as for that pinned version |

Assets are `opentp-mac`, `opentp-mac-intel`, `opentp-linux`, `opentp.exe` and `SHA256SUMS`. "Latest" works only for a base that ends with `/releases/download` and redirects `latest/download/<asset>` to `<tag>/<asset>` (GitHub and GitHub Enterprise); for any other mirror layout, set `OPENTP_VERSION` as well. Releases up to 0.7.4 have no `SHA256SUMS` and are installed with a warning; for any later release a missing `SHA256SUMS`, a missing entry or a checksum mismatch aborts the install, so mirror `SHA256SUMS` together with the binaries.

These variables are not persisted (set them again when needed).

## Roadmap

- [x] CLI validation
- [x] JSON Schemas
- [x] Auto-fix keys
- [x] Validation checks system
- [x] Portable checks and configurable transform pipelines
- [x] JSON, YAML, templates and offline HTML
- [x] MCP server for AI agents (`opentp mcp`)
- [x] Overlapping-event detection, tracker bindings, application repositories, `opentp migrate`
- [x] GitHub Action
- [ ] VS Code extension
- [x] TypeScript, Kotlin and Swift clients for typed analytics events
- [x] Event calls for GA4, GTM, Firebase, PostHog, Amplitude, Mixpanel and Segment

## Contributing

Contributions are welcome! See [CONTRIBUTING.md](./CONTRIBUTING.md) for guidelines.

## License

[Apache 2.0](./LICENSE)
