---
title: CLI Reference
description: Complete reference for all OpenTrackPlan CLI commands.
sidebar:
  order: 3
  label: CLI
---

# CLI Reference

The `opentp` command-line interface validates, repairs, exports and compares tracking plans. You can also test hits, open a local reference or use MCP. [Generate typed clients](/cli/generate#kotlin-and-swift) for TypeScript, Kotlin and Swift and run `opentp generate --check` to check for stale files in CI.

opentp 0.18.0 reads **2026-12**, **2026-11** and **2026-09**. Every included document
declares the same `opentp` version as the root. To upgrade January, September or
November files, [preview the December upgrade](/cli/migrate#december-upgrade)
on a copy. For a plan that stays on `2026-01`, keep `OPENTP_VERSION=0.9.1`.

[Create one event](/cli/getting-started#first-event), [review changes in CI](/cli/ci), [export an offline reference](/cli/generate#offline-reference) or [upgrade a pinned repository](/cli/compatibility).

## Files

| File | What it holds |
|------|---------------|
| `opentp.yaml` | The tracking plan: taxonomy, targets, the field catalog, common fields, checks. Event files and named types (dictionaries in earlier formats) live under the roots it names |
| [`opentp.cli.yaml`](/cli/config) | Optional settings of this CLI next to `opentp.yaml`: key generation (`keygen`), check bindings, the tracker binding, `opentp generate` runs, MCP tools, and `plan:` in an application repository |

## Global Options

The following options are global. `init` creates its own settings. Each side of `diff` uses its own settings too. Both commands reject `--cli-config`.

| Option | Description |
|--------|-------------|
| `--root <path>`, `-r <path>` | Project root directory (default: `$OPENTP_ROOT`, otherwise the current directory) |
| `--cli-config <path>` | The `opentp.cli.yaml` to use, relative to the current directory (default: `opentp.cli.yaml` or `opentp.cli.yml` in the project root, if there is one) |
| `--verbose`, `-v` | Debug logs (on stderr) |
| `--help`, `-h` | Show help |
| `--version`, `-V` | Show version |

Options that take a value accept both `--root ./plan` and `--root=./plan`. Command-specific options are listed on each command's page.

Arguments are checked strictly: an unknown command, an unknown option, an option that the command does not accept (for example `--output` with `validate`), a missing option value or an unexpected extra argument prints a short usage message to stderr and exits with code `2`. For example, `opentp valdiate` fails instead of running `validate`, and so does `opentp help validate`: the `help` and `version` commands take no arguments. The `--help` and `--version` flags win over everything else on the command line except an unknown command or option, so `opentp generate json --help` prints the help.

## Commands

| Command | Description |
|---------|-------------|
| [`init`](/cli/init) | Preview or create an empty plan for concrete targets |
| [`validate`](/cli/validate) | Validate the plan (the default command) |
| [`fix`](/cli/fix) | Rewrite event keys from `keygen` in `opentp.cli.yaml`, then validate (plan repositories only) |
| [`match`](/cli/match) | Identify a hit and validate all recognized versions |
| [`coverage`](/cli/coverage) | Measure coverage from a JSONL file or stdin, with optional live windows and Prometheus |
| [`overlap`](/cli/overlap) | Explain shared hits across event pairs and show examples |
| [`diff`](/cli/diff) | Compare the plan with a Git revision or directory and optionally enforce policies |
| [`serve`](/cli/serve) | Browse the local reference, search and try a hit |
| [`generate`](/cli/generate) | Check file structure, then export the plan or run the `generate.run` entries of `opentp.cli.yaml` |
| [`migrate`](/cli/migrate) | Upgrade January to September by default. Use `--to 2026-12` from January, September or November. The explicit November route remains available. |
| [`mcp`](/cli/mcp) | Serve the plan to AI agents over MCP (stdio, read-only tools) |
| [`import`](/cli/import) | Validate a YAML batch and write each event to a distinct path (plan repositories only) |

See [Tracking plans with coding agents](/cli/agents) for the optional project skill and a review that includes both a matching and a failing hit. MCP is read-only and offline. For local checks in a terminal use `validate --offline --json` and `generate --offline --check`.

## Quick Examples

```bash
# Validate all events
opentp validate

# Validate with custom root
opentp validate --root ./my-project

# Fail on overlapping events too (CI)
opentp validate --fail-on overlap

# Rewrite event keys
opentp fix

# Review the plan
opentp match hit.json --target web --json
opentp coverage silver.jsonl --target web --json
opentp overlap --target web --current-only
opentp diff --fail-on breaking,new-overlap
opentp serve --port 0

# Export the resolved plan or include the full history
opentp generate json --full
opentp generate json
opentp generate yaml -o events.yaml
opentp generate ts --target web -o src/events.gen.ts
opentp generate kotlin --target android -o src/Analytics.kt
opentp generate swift --target ios -o Sources/Analytics.swift

# Run the generate.run entries of opentp.cli.yaml
opentp generate
opentp generate --check

# Preview the December upgrade on a copy
opentp migrate --to 2026-12 --root ./copy --dry-run --json

# Serve the plan to an AI agent (normally started by the agent)
opentp mcp

# Show version
opentp --version
```

## Output

Logs (the `✓ All events are valid` and `✗ Validation failed` summaries, `--verbose` debug lines, warnings and errors) go to **stderr**. **stdout** carries only the command output: the validation report, the `--json` document, the generator output, the list of migrated files, or the MCP protocol (`opentp mcp`). So `opentp validate --json > report.json` and `opentp generate json | jq` always get clean, complete output, also with `--verbose`.

## Application repositories

A repository that uses a plan without holding it (an app that generates code from it, for example) has an `opentp.cli.yaml` with `plan:` and no `opentp.yaml`. `plan:` is a directory, or a git URL pinned to a tag or a commit SHA:

```yaml
# opentp.cli.yaml
opentp: 2026-12
plan: git+ssh://git@example.com/acme/tracking-plan.git#v1.4.0
```

`validate`, `generate` and `mcp` work there on the pinned plan (without key checks); `fix` and `migrate` refuse to run, because they edit the plan repository. See [Application repositories](/cli/config#application-repositories).

## Environment Variables

| Variable | Description |
|----------|-------------|
| `OPENTP_ROOT` | Default for `--root` |
| `OPENTP_LOG_LEVEL` | `trace`, `debug`, `info` (default), `warn`, `error` or `fatal`. Any other value is a usage error (exit code `2`) |
| `OPENTP_WEBHOOK_ENV` | Environment variables that webhook bindings may use in `${VAR}` (names separated by commas or spaces). Unset or empty: none |
| `OPENTP_CACHE_DIR` | Where git plans of application repositories are cached (default: `$XDG_CACHE_HOME/opentp` or `~/.cache/opentp`; `~/Library/Caches/opentp` on macOS; `%LOCALAPPDATA%\opentp\Cache` on Windows). Keep it outside checkouts of untrusted changes |

## Exit Codes

| Code | Description |
|------|-------------|
| `0` | Success (also for `--help` and `--version`). Warnings do not change the exit code |
| `1` | An unsuccessful hit or expectation, a failed diff policy, or plan errors including validation errors, files that cannot be loaded, problems in `opentp.yaml` or in the `keygen` and `tracker` settings of `opentp.cli.yaml` (reported as validation errors), tool rules raised to errors (`--fail-on`, `checks.severity`), `generate` refusing a plan that cannot be loaded completely, a generator that fails, or an `import` file with errors (nothing is written). `migrate`: `--check` found files to migrate, or the plan cannot be migrated |
| `2` | An unavailable comparison, invalid hit input, unusable plan for inspection or usage error including an unknown command or option, a missing value, an invalid `OPENTP_LOG_LEVEL`, a missing or unknown generator name, `opentp.yaml` not found or not loadable (YAML syntax error, an `opentp` version other than `2026-09`, `2026-11` or `2026-12`, missing required fields), an `opentp.cli.yaml` that cannot be used (see [Errors and exit codes](/cli/config#errors-and-exit-codes)), a `plan:` that cannot be found or fetched, `fix` without `keygen` in `opentp.cli.yaml`, or `fix`, `migrate` or `import` in an application repository, an `import` file that cannot be read |
