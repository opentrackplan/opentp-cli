---
title: Getting Started
description: Install OpenTrackPlan and create your first tracking plan in minutes.
sidebar:
  order: 2
---

# Getting Started

[Try the checkout example](https://opentp.dev/demo/) without installing anything. For your own plan, [review one event](#first-event), [use the agent skill](/cli/agents) or [enable a pull request check](/cli/ci).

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

The installers download the latest GitHub release into `~/.opentp/bin` and verify it against the `SHA256SUMS` file of the same release. Releases up to 0.7.4 have no `SHA256SUMS` and are installed with a warning; for any later release a missing `SHA256SUMS` or a checksum mismatch aborts the install. Two optional environment variables change what is installed. Set them on the shell that runs the installer, not on `curl`:

- `OPENTP_VERSION` pins a release, e.g. `0.18.0` (`0.9.1` is the last release for `2026-01` plans).
- `OPENTP_DOWNLOAD_BASE` points at an internal mirror of the release assets (its `.../releases/download` URL). A pinned version is downloaded from `$OPENTP_DOWNLOAD_BASE/v<version>/`; the latest release is resolved only when the base ends with `/releases/download` and redirects `latest/download/<asset>` to `<tag>/<asset>` (GitHub and GitHub Enterprise), so set `OPENTP_VERSION` for any other mirror layout.

```bash
curl -fsSL https://opentp.dev/install | OPENTP_VERSION=0.18.0 bash

curl -fsSL https://opentp.dev/install | \
  OPENTP_DOWNLOAD_BASE="https://github.mycompany.com/<org>/opentp-cli/releases/download" bash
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

Node.js 24 and npm build both interfaces once. The executable includes the schemas and all checks, transforms and generators. A Rust-only build omits `serve` and `generate site`. It needs no JavaScript runtime. Fetching an uncached Git plan requires Git.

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

[Review HTML disclosure limits](/cli/generate#offline-reference) before sharing the file.

## Quick Start

CLI 0.18.0 reads `2026-12`, `2026-11` and `2026-09`. Use the same `opentp` header in
every file of your plan, including tool settings. For an existing `2026-01`,
`2026-09` or `2026-11` plan, [preview the December upgrade](/cli/migrate#december-upgrade)
on a copy with `opentp migrate --to 2026-12 --dry-run --json`. Plain
`opentp migrate` keeps the original January to September route.

Use a separate directory for the following manual example with a field catalog and a fuller taxonomy.

### 1. Create `opentp.yaml`

Create the plan file in your project root:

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

- `spec.events.payload.schema` is the **field catalog**: the fields an event may list. A catalog field is part of an event only when the event lists it.
- `spec.targets.all.schema` holds the **common fields**: they are part of every event (`spec.targets.<target>.schema` for one target). `policy: fixed` says that every event must set the field's `value`.
- An event may use only catalog fields and common fields: a typo such as `auth_methd` is an error, not a new field.

### 2. Create `opentp.cli.yaml` (optional)

Settings of the CLI live next to the plan in [`opentp.cli.yaml`](/cli/config). To have `opentp validate` check that every event key follows from its taxonomy, and `opentp fix` rewrite the ones that do not, add key generation:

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

`cli` pins the opentp versions that may run this plan, so a teammate or a CI job with another version gets a clear error instead of different results.

### 3. Create Your First Event

Create the folder structure and your first event file:

```bash
mkdir -p events/auth
```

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

Event fields take their `type` (and `enum`, `name`, `title`, `example`) from the catalog or the common fields, so an event writes only what it adds: a fixed `value`, `required: true`, or `{}` to list a field as it is. Use `name` when a payload field key is a transport or vendor slot, but the field has a clearer logical/code-facing name. `example` provides a representative value for documentation, mock data, and generators.

### 4. Validate

Run validation to check your tracking plan:

```bash
opentp validate
```

Expected output (on stderr):

```
✓ All events are valid count=1
```

### 5. Try one hit

```sh
printf '%s\n' '{"event_name":"login_click","auth_method":"email"}' |
  opentp match - --target web --expect auth::login_click --json
opentp overlap --event auth::login_click
opentp generate json --target web
opentp serve --port 0
```

[Match](/cli/match) reports one valid key. [Overlap](/cli/overlap) reports zero pairs in this one-event plan. The [JSON export](/cli/generate#json-and-yaml) includes the folder `area` and filename `event` in taxonomy and the current `web` fields under `payload.web.fields`. The [local reference](/cli/serve) prints a URL for the browser. Stop the service with Ctrl+C. Once the plan has a Git baseline, use [diff](/cli/diff) to review later edits.

## Project Structure

A typical OpenTrackPlan project looks like this:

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

## IDE Support

Add JSON schema references for autocompletion:

```yaml
# yaml-language-server: $schema=https://opentp.dev/schemas/2026-12/opentp.schema.json
opentp: 2026-12
```

Available schemas:

- `https://opentp.dev/schemas/2026-12/opentp.schema.json`: the plan (`opentp.yaml`)
- `https://opentp.dev/schemas/2026-12/event.schema.json`: events
- `https://opentp.dev/schemas/2026-12/type.schema.json`: types
- `https://opentp.dev/schemas/cli/opentp.cli.schema.json`: CLI settings (`opentp.cli.yaml`)

For [VS Code YAML](https://github.com/redhat-developer/vscode-yaml) or another compatible client, keep modelines on individual documents. An opt-in editor association for one known directory can also work.

```json
{
  "yaml.schemas": {
    "https://opentp.dev/schemas/2026-12/opentp.schema.json": "tracking/opentp.yaml",
    "https://opentp.dev/schemas/cli/opentp.cli.schema.json": "tracking/opentp.cli.yaml",
    "https://opentp.dev/schemas/2026-12/event.schema.json": "tracking/events/**/*.yaml",
    "https://opentp.dev/schemas/2026-12/type.schema.json": "tracking/types/**/*.yaml"
  }
}
```

Adjust the paths to the actual plan. Use the schema version matching the root. The September and November readers keep their own event and dictionary schemas. December plans can configure the event and type directories. The repository's editor tests use a local catalog proposal. Automatic discovery depends on the client and an upstream catalog update. Always run `opentp validate` for semantics.

## Next Steps

- [CLI Reference](/cli): learn all available commands
- [opentp.cli.yaml](/cli/config) for key generation, check bindings and generator runs
- [Configuration](/schema/opentp-yaml): detailed configuration options
- [Transforms](/transforms): string transformation pipelines
- [Checks](/rules): portable constraints and checks
