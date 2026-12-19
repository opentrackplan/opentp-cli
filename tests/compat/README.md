# Tests of the Rust executable

Run from the root of a CLI checkout. A shallow clone works. The regular tests
and data tables run with Cargo. Node.js 24 supplies the standard library for
the extra process, pipe, installer and release checks. See below for the packaged UI tests.

```sh
cargo test --locked
cargo build --locked --release
bin=./target/release/opentp
node scripts/check-release.mjs - "$bin"
node scripts/smoke-release.mjs "$bin"
for test in compare structure numbers replace streams protocol reload install
do
  node "tests/compat/$test.mjs" "$bin" || exit 1
done
```

Tests use temporary directories, local Git repositories and loopback HTTP
listeners. The Windows job also runs `windows-path.ps1` without changing the
registry. Use only a trusted binary and test installers in disposable homes.

## What the tests check

- [Data tables](../behavior.rs) cover layers, field constraints, checks, key
  transforms, filters, tracker paths and validation. Each row has an operation,
  inputs and the expected value or error. [YAML tests](../yaml.rs) cover typed
  scalars, formatting, comments and lossless edits.
- [CLI cases](contracts.json) specify the command, input files, expected exit
  code, both streams and the exact file changes. [The runner](compare.mjs)
  replaces the CLI version from Cargo and normalizes temporary paths. Only
  the invalid plan permits reordering complete diagnostics. Duplicates count.
- [Structural mutations](structure.mjs) change one keyword at a time across
  1,638 documents. Each group checks its event and diagnostic counts plus all
  sorted diagnostics, including messages, paths and duplicates. [Numeric cases](numbers.mjs)
  check exact bytes across validation, filters and all four generators.
  For an intentional output change, inspect the affected diagnostics or bytes
  against the specification before changing an expected digest.
- [Pipes](streams.mjs), [replacement](replace.mjs), [MCP requests](protocol.mjs),
  [cache reloads](reload.mjs) and [installers](install.mjs) exercise real processes.
  The MCP checks cover both supported protocol revisions. The stream test sends
  512 queued requests, checks every reply in order after closing stdin and
  repeats the same workload with an early disconnect on stdout. Rust tests
  cover the macOS socket error separately so the regression check does not
  depend on the timing of a client disconnect.
- [Overlap tests](../overlap.rs) use an exhaustive hit comparison on 1,000
  events, including missing values and disjoint targets. They also check
  summary counts and the number of comparisons.

## Client generation

[Client tests](../clients/README.md) compile and execute generated calls, test all three tracker modes and compare the SDK records. Run `node tests/clients/snippets.mjs ./target/release/opentp` with the embedded UI to exercise the local example endpoint.

## Coverage

Run `node tests/services/native.mjs ./target/release/opentp` to verify startup, linkage,
and file and stdin results on the synthetic [silver fixture](../data/silver/).
See [live service tests](../services/README.md) for file following, pipes, the UI feed and Prometheus,
and [benchmarks](../bench/README.md) for the seeded matcher and load generator.

## Reference UI and inspection

The [analysis tests](../analysis.rs) and [shared cases](../data/analysis.json)
exercise recognition and validity independently, including file and stdin input, aliases,
privacy, typed arrays, warning suppression and both export formats. The [diff tests](../diff.rs)
use local Git histories and temporary plan roots. None of those tests needs frontend packages.

Run the additional checks on a standalone build. Use the same assets throughout the run.

```sh
(cd ui && npm ci --ignore-scripts && npm test && npm run build)
cargo build --locked --release --features embed-ui
bin=./target/release/opentp
node tests/compat/serve.mjs "$bin"
node ui/node_modules/playwright/cli.js install chromium --only-shell
node ui/browser.mjs "$bin"
node ui/coverage-browser.mjs "$bin"
node tests/compat/site.mjs "$bin"
node ui/site-browser.mjs "$bin"
node tests/ci/start.mjs "$bin"
node tests/ci/review.mjs "$bin"
```

The HTTP checks run the CLI with an empty PATH, compare all assets and the
manifest digest, test host and origin restrictions, and compare the hit API to
CLI results before and after reloads. The browser test opens the printed URL.
Set `OPENTP_BROWSER=firefox` or `OPENTP_BROWSER=webkit` after installing those
Playwright browsers to run the same interactions in another engine.

## Public examples and generated code

The release rehearsal needs a separate `opentp-spec` clone at the commit in
[CI](../../.github/workflows/ci.yml) with the January, September and November
specification tags. Only the specification checkout needs history.

```sh
spec=../opentp-spec
node scripts/smoke-release.mjs "$bin" "$spec/examples" "$(git -C "$spec" rev-parse HEAD)"
node tests/compat/generated.mjs "$bin" "$spec/examples"
```

[The generated module test](generated.mjs) calls the public TypeScript output
with generic and Snowplow test trackers. Pass the path to `tsc` as a third
argument for a strict type check. The CLI itself is a standalone Rust executable.

## Local agent workflows

`offline.mjs` exercises all MCP tools and resources, file reload, import and offline terminal commands against an isolated request counter. The trusted validation control must reach the loopback webhook exactly once. `reload.mjs` checks cached pins and recovery when a checkout disappears. See the [agent fixtures and checks](../agents/README.md) for guarded imports, skill installation and labelled lexical search.

## Portable reference

This optional check compares the Rust engine with the native HTTP reference. The library projection includes raw plan constraints and dictionary entries. Use only a reviewed synthetic plan. Never treat its output as a redacted export. Clients must verify their own manifest, source version and digest before loading it. Keep the module in a dedicated worker with a hard timeout and a maximum memory of 32 MiB.

```sh
rustup target add wasm32-unknown-unknown
cargo test --locked --lib --features wasm portable::
cargo build --locked --example portable --features wasm
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="--remap-path-prefix=$HOME/.cargo=/cargo --remap-path-prefix=$PWD=/src" \
  cargo rustc --locked --lib --features wasm --profile browser \
  --target wasm32-unknown-unknown --crate-type cdylib -- -C link-arg=--max-memory=33554432
node tests/compat/portable.mjs "$bin" target/debug/examples/portable target/wasm32-unknown-unknown/browser/opentp.wasm
```

Run on a trusted checkout. The editor test uses its own locked dependencies and exercises the YAML language server over stdio with a local catalog. The CI adapter test simulates downloads using the supplied binary, temporary repositories and a local GitLab runner environment. It never writes to the actual hosted review.

```sh
(cd tests/editor && npm ci --ignore-scripts && npm test)
```
