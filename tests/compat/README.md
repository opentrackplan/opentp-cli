# Tests of the Rust executable

Run from the root of a CLI checkout. A shallow clone works. The regular tests
and data tables run with Cargo. Node.js 24 supplies the standard library for
the extra process, pipe, installer and release checks. No npm install is needed.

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
  The MCP checks cover both supported protocol revisions.
- [Overlap tests](../overlap.rs) use an exhaustive hit comparison on 1,000
  events, including missing values and disjoint targets. They also check
  summary counts and the number of comparisons.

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
