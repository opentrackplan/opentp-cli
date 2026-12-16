# Native compatibility checks

The reference is the TypeScript working tree based on `9f4f55f` with the offline schema checks and duplicate import destination fix. The released `v0.11.0` predates both. The initial candidate keeps that logical version and reads spec `2026-09`. The archive digest in [the inventory](test-map.json) and [the executable corpus](contracts.json) identifies the working tree used for capture.

## Run locally

From the repository root with rustup, a C/C++ toolchain, Git and Node 22 installed, run

```sh
npm ci
cargo test --locked
node tests/compat/verify.mjs
```

Tests use temporary directories, local Git repositories and loopback HTTP listeners. The reference checks do not require a separate spec checkout, archived source tree, personal tracking plan or previous test run. A separate CI job compares the bundled schemas with the tagged spec.

For an individual standalone binary, run

```sh
node tests/compat/compare.mjs ./target/release/opentp
node tests/compat/replace.mjs ./target/release/opentp
node tests/compat/streams.mjs ./target/release/opentp
node tests/compat/protocol.mjs ./target/release/opentp
node tests/compat/reload.mjs ./target/release/opentp
node tests/compat/install.mjs ./target/release/opentp
```

Use only trusted binaries. The last check serves a disposable local release, redirects the installer to it, and exercises latest and pinned downloads, checksums and failures in a temporary home. On Windows, `windows-path.ps1` separately checks the actual PATH branch using in-memory functions. A Rosetta shell intentionally selects the arm64 asset. Pass that native executable as a second argument to `install.mjs` when testing from a translated Intel shell.

## What counts as evidence

[verify.mjs](verify.mjs) runs the original Vitest suite in full. Checksums cover the ordered test identities and reference vectors. The verifier checks the source, complete name, occurrence and phase of all 996 original cases. Duplicate parameterized names keep separate IDs. Each row has one or more references to successful assertions from this run.

| Evidence | How it is checked |
|---|---|
| `rust-test` | Match the module and test name to the Cargo test log. [Table tests](../reference.rs) replay calls captured from the TypeScript suites, with arguments, expected results or exceptions and source IDs. Other named tests cover file operations, error paths and invariants. |
| `native-cli` | Run the original Vitest assertions with the CLI entry redirected to a release binary. Check the execution trace for a real invocation from that test. |
| `native-bridge` | Run a named API operation through the test-only [Rust adapter](bridge.rs). It exposes internal results over stdin, including live MCP snapshots. The original TypeScript compiler tests and fake trackers still check the generated modules. |

The `reference` feature enables the differential overlap test and the `compat` example. Neither is included in the shipped binary. [The Vite adapter](native.config.mjs) redirects selected imports in memory. Running a suite with that adapter does not by itself earn coverage. Only individual cases with a recorded native call qualify. Tests of reference-specific internals, including mocked writes, also use independent Rust assertions. Evidence categories overlap. Their totals must never be added to count covered IDs.

The [additional regressions](regressions.json) start at `RS-0997` and have a separate count. Keep the 996 original IDs intact. New cases should identify an executable assertion and the behavior under test. Update the verifier and the reference digest only after reviewing a deliberate change. Never derive expected answers from the candidate.

## Executable comparisons

[compare.mjs](compare.mjs) verifies 38 cases on isolated copies, including failing commands. Every run compares exit status, stdout, stderr and the complete set of added, modified and deleted files by SHA-256. It captures regular files so the reference's intermittent pipe truncation cannot become an expected answer. Pass `P1` through `P9` as an optional second argument to stop after a phase.

Only `invalid` and `external-rule` allow diagnostics in a different order, with duplicate messages and formatting preserved. Windows normalizes OS-native paths in the `file` log field of `unsupported-plan-version`, `export-file` and `configured-run`. Output bytes and event identifiers are unchanged. The separate stream checks drain large JSON with synchronous, slow and shell readers and deliberately close a pipe early.

[protocol.mjs](protocol.mjs) checks both MCP revisions. Passing a second executable or `dist/index.cjs` compares complete responses with the reference. [reload.mjs](reload.mjs) changes Git pins in one session and verifies the cached files remain unchanged. [plugins.mjs](plugins.mjs) checks the optional Node and Bun adapters, explicit consent and disabled preload files. [yaml.mjs](yaml.mjs) compares scalar resolution, output and round trips with the pinned JS library.

[structure.mjs](structure.mjs) varies a single keyword across 1,638 event, payload, field and dictionary documents. It compares all diagnostics with the Node.js build, including paths, multiplicity and missing-directory behavior. JavaScript engines can phrase the cause of an invalid regular expression differently. These comparisons use the Node.js spelling.

[numbers.mjs](numbers.mjs) checks the bytes from all four built-in generators, typed filters and numeric validation against the reference. Comparing parsed JSON alone would hide differences around the JavaScript safe integer limit. Include signed zero, subnormal numbers, exponent boundaries and large decimal, octal and hexadecimal literals when changing numeric handling.

[replace.mjs](replace.mjs) exercises a successful forced replacement, a dry run and a hard-link collision on each OS. The Windows job also runs the Rust tests, including a real local Git checkout. In the POSIX plan-source vectors the Windows adapter checks the current drive before comparing the rooted path.

## Intentional differences to review before a release

- A non-finite YAML number fails when the file is read. The error points to the source line and column. Quoted values remain strings. The YAML emitter preserves whitespace-only multiline strings, long escapes and Unicode without splitting surrogate pairs.
- Output is drained before exit, including when a parent process uses a pipe. A disconnected reader is treated as an early consumer exit. Other write errors still propagate.
- Migration stages new settings before changing event files. On a recoverable failure it tries to restore earlier writes without overwriting concurrent edits. See [migration recovery](../../docs/migrate.md#how-files-are-written).
- The embedded engine implements a documented subset of host APIs. For plugins that require a full runtime, select an absolute Node.js or Bun executable using [the plugin runtime setting](../../docs/config.md#plugin-runtimes). A runtime selection never authorizes a plugin.

Keep the TypeScript source, unit tests and release path until the owner has approved the transition. A successful local run cannot replace the hosted platform jobs.

## Measurements

On macOS or Linux, compare two matching, trusted executables from the repository root using Python 3.9 or newer.

```sh
python3 scripts/bench.py /path/to/compiled-reference ./target/release/opentp \
  --samples 30 --output /tmp/opentp-bench.json
```

The script creates deterministic disposable plans and alternates the order after warm-up. It verifies results and status before recording elapsed time, peak RSS, median, p95 and the individual samples. Each MCP sample includes initialization, a first search to build the index and ten timed searches in the same process. Use a quiet machine and record the architecture, toolchains and executable hashes alongside the report.
