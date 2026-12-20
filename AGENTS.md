# opentp-cli contributor guide

OpenTrackPlan's reference CLI is a single Rust package with the command in
`src/main.rs` and its internal library in `src/lib.rs`. The distribution is one standalone binary
per platform. Keep `publish = false`. The obsolete npm package is unrelated to this distribution.
The [contributor guide](CONTRIBUTING.md) contains the module map and release checklist.

## Rules

1. Write code, comments, documentation, tests and commit messages in English.
2. Keep behavior, `src/cli/help.txt`, README, source docs in `docs/`, fixtures, settings schema
   and smoke tests aligned. Add user-visible changes to the changelog and identify breaking changes.
3. Follow the published [specification](https://github.com/opentrackplan/opentp-spec) and its
   normative `docs/semantics.md` and `docs/schema/`. Coordinate format changes in that repository.
   Tool settings belong in `opentp.cli.yaml`. They can add checks and produce artifacts without
   changing what data matches an event.
4. Commit, push, tag or publish only when the owner asks. Stage specific paths. Never move,
   delete or republish a published tag. A `v*` tag triggers binary publication. Fix a broken
   release in a new patch.
5. Keep generated binaries and private plan files out of the repository. Treat `build/` as
   local-only. Edit CLI docs here and sync the site's generated copy from released refs.
6. Run commands from the repository root. Several tests depend on repo-relative fixtures.
7. Preserve behavior covered by fixtures, including ignores, migration output and diagnostics.
   Document intentional changes in the relevant tests and release notes.
8. Keep webhooks out of plans and drafts. Allow only environment variables named in the
   process's `OPENTP_WEBHOOK_ENV`. Never read an allowlist from the repository. Never execute
   code or call webhooks supplied by a pinned plan in an application repository.

## Build and verification

Rustup reads `rust-toolchain.toml`. The TLS provider needs a native C/C++ toolchain and CMake.
See [CI](.github/workflows/ci.yml) for Linux musl and Windows NASM setup. Git and a loopback
listener are needed for tests. Native development and `cargo test --locked` work without
Node. For `serve` and all distribution builds, build the private React frontend with Node 24
and npm in `ui/`. The Rust executable serves these assets without a JavaScript runtime.
Never commit `ui/dist` or `ui/node_modules`.

```sh
cargo fmt --all --check
(cd ui && npm ci --ignore-scripts && npm test && npm run build)
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
cargo build --release --locked --features embed-ui
./target/release/opentp --version
./target/release/opentp validate --root tests/data/coverage-valid
```

The [executable checks](tests/compat/README.md) run the current Rust binary on isolated
copies. A shallow CLI clone is sufficient. Node 24 runs the executable checks.
The private UI package also supplies Playwright for browser tests.

```sh
node tests/compat/compare.mjs ./target/release/opentp
node tests/compat/serve.mjs ./target/release/opentp
node tests/compat/offline.mjs ./target/release/opentp
node tests/agents/skill.mjs ./target/release/opentp
python3 tests/agents/check.py ./target/release/opentp
python3 tests/agents/search.py ./target/release/opentp
node ui/node_modules/playwright/cli.js install chromium --only-shell
node ui/browser.mjs ./target/release/opentp
node ui/coverage-browser.mjs ./target/release/opentp
node ui/site-browser.mjs ./target/release/opentp
node ui/types-browser.mjs ./target/release/opentp
node tests/compat/december.mjs ./target/release/opentp
python3 tests/bench/december.py ./target/release/opentp
node tests/compat/site.mjs ./target/release/opentp
node tests/ci/start.mjs ./target/release/opentp
node tests/ci/review.mjs ./target/release/opentp
(cd tests/editor && npm ci --ignore-scripts && npm test)
node tests/services/native.mjs ./target/release/opentp
node tests/services/live.mjs ./target/release/opentp
node --test scripts/release-guards.test.mjs
node scripts/check-release.mjs - ./target/release/opentp
node scripts/smoke-release.mjs ./target/release/opentp
```

Pass `../opentp-spec/examples` to exercise the checked-out examples. For the full release
rehearsal, use a specification clone with the published tags at the reviewed `SPEC_COMMIT`
and pass that SHA after the examples directory. The smoke script checks three schema
bundles, the shared cases, six December examples and direct upgrades from the
January, September and November tags. Historical input formats are covered by specification examples.

Keep expected results independent of the code under test. Add new cases to Rust tests
or the executable checks. Exercise all mutating commands on copies. Check status,
both streams and the file tree after success and failure.

The [portable engine checks](tests/compat/README.md#portable-reference) are separate.
The optional `wasm` feature exposes a build-time fixture projection. No WebAssembly
or example archive ships inside the native executable. The reusable views use the
source interface in `ui/src/api.ts`. Keep local HTTP transport in `ui/src/live.ts`.

## Supported plan versions

Keep the published September and November readers separate from December.
Use `cargo test --locked --test spec_2026_11 --test spec_2026_12` for the shared structural cases,
portable behavior, projections, example hits and migration routes. Run the
following checks from this repository against the reviewed specification before a release.

```sh
diff -r -x .DS_Store ../opentp-spec/schemas schemas/spec-2026-12
cmp ../opentp-spec/conformance/cases.json tests/data/spec-2026-12.json
for example in simple full extensions path-only orchard labels
do
  target/release/opentp validate --root "../opentp-spec/examples/$example" || exit 1
done
```

Keep `2026-09` readable. Plain `migrate` upgrades January to September.
The `--to 2026-11` route requires 0.12.2 or newer. The explicit `--to 2026-12`
route requires 0.18.0 or newer. Test all direct routes, preview IDs, source
permissions, rollback and pin conflicts. Retain all three reader profiles. A branch may rehearse
the exact reviewed spec commit before an annotated tag exists. Release
jobs require the annotated tag to point to that same commit.

## Entry points and contracts

- `src/cli/args.rs` parses arguments. Keep help and version usable outside a plan. Success is
  exit 0. Validation, generation or import failures and pending `migrate --check` changes
  use 1. Usage and startup configuration failures use 2. Logs go to stderr. Keep JSON,
  generator output and MCP protocol frames on stdout. Test large output and broken pipes.
- `src/config/` handles local plans, settings, application repositories, Git pins, tracker
  bindings and file discovery. `Plan` in `src/config/plan.rs` loads types, legacy dictionaries and events.
  Sort siblings by name and preserve depth-first order across parallel loading. Dictionary
  path conflicts, CLI settings discovery and target resolution have separate tests.
- `src/parser/` reads YAML 1.2, retains locations and applies source-preserving edits.
  A plain `<<` merge key is invalid. File replacements must preflight errors and concurrent
  edits. Check permissions, hard links and symlinks, including Windows behavior.
- `src/validation/schema.rs` implements the schema vocabulary used by the bundled spec.
  Keep `schemas/spec/` and `schemas/spec-2026-11/` identical to the September and November tags.
  Compare `schemas/spec-2026-12/` and the December corpus with the reviewed spec SHA.
  Resolve named fields with `src/resolver/types.rs`. Use the same effective field model in matching,
  generation, MCP and the portable engine. Global IDs are distinct from structural equality.
  `schemas/opentp.cli.schema.json` is the source for CLI configuration. Keep it aligned
  with `src/validation/schema/settings.rs`, `tests/settings.rs` and `docs/config.md`.
- `src/resolver/` merges catalog, common, target and event fields. A catalog lists allowed
  fields. Only common fields and fields listed by the event participate in its payload.
  Resolve version references before narrowing layers. Keep taxonomy independent from
  payload and never infer mappings between them.
- `src/validation/` handles document shape, values, fields, taxonomy, policy, ignores, drafts
  and overlaps. Cover relaxed and narrowed values, inherited types, fixed values, array
  items, examples, retired versions and interactions with the tracker when changing a
  field keyword. Check both validators and generators. `overlap`, `unknownCheck` and `unmatchedEventPath`
  are warnings by default. `--fail-on` overrides settings.
- `src/checks/` handles portable checks, built-ins and webhook bindings. Patterns and the
  `keep` and `trim` transforms use a Rust matcher with ECMAScript syntax. Test Unicode,
  flags and UTF-16 behavior. Avoid locale-specific defaults. Language-specific maps come
  from settings. Add handlers directly to Rust as described in
  [Contributing](CONTRIBUTING.md#code-style-and-extensions). Legacy JS plugin settings
  and flags must fail with guidance before writes.
- `src/cli/fix.rs` repairs event keys before validation. Avoid rewriting keys with invalid
  plan, tracker or keygen settings. `src/import/` preflights a YAML batch before any write.
  A destination collision is invalid even with `--force` or `--dry-run`. Recheck destination
  identity immediately before writing. Run `cargo test --locked --test import` for both
  APIs and the end-to-end import, fix and validate workflow.
- `src/migrate/` defaults to upgrading `2026-01` plans to `2026-09`. It separates scanning,
  analysis, edits, verification and writes. Preserve aliases, comments and line endings,
  verify the proposed plan, stage new settings first and test recovery from partial writes.
  Exclude unmatched event paths before parsing or inferring the catalog. Review every
  optional constant across targets and versions before allowing a change in presence.
  Validate the migrated tree and check that another run changes nothing.
- `src/generators/` contains `json`, `yaml`, `template` and `ts`. The `*.ts.txt` files
  are templates for standalone customer output. Test generated TypeScript with the compiler
  and the test trackers in `tests/compat/generated.mjs`. Keep configured inputs and outputs within the settings
  directory and check the whole plan before exporting a filtered subset.
- `src/snapshot.rs`, `src/resolver/shape.rs` and `src/resolver/origin.rs` provide the shared
  resolved view. Keep `match`, `overlap`, `diff` and `serve` offline. Compare every relevant
  version independently of warning suppression. Keep hit values out of diagnostics and logs.
- `src/coverage/` consumes processed JSONL from a file or stdin. Use one immutable
  plan and ordered worker results. Keep input queues bounded. The UI and opt-in
  Prometheus listener must share aggregate snapshots and never expose individual
  hits. Run the [live checks](tests/services/README.md) and
  [benchmarks](tests/bench/README.md) after changes to intake, aggregation or matching.
- `src/matching/` validates hits, `src/inspection.rs` replays intersections, `src/diff/` reads
  local Git objects and compares contracts, and `src/serve/` exposes the loopback API.
  Keep UI interactions in `ui/src/` and semantic decisions in Rust. Rebuild the UI after
  source changes. `build.rs` verifies sources and asset digests when embedding.
- Keep the default JSON and YAML projection in `src/generators/resolved.rs` aligned
  with configured runs and MCP. Preserve `--full` and template authoring views.
- `src/cli/init.rs` and `src/import/` stage files before publication. Keep preview and apply
  decisions in sync with MCP. Reports must identify partial writes. See `tests/agents/README.md`.
- `skills/opentp-tracking-plan/` is the release-tagged source for project-local skills.
  Maintain the version, references, `docs/agents.md` recipes and release guards together.
  Public CI exercises the files and CLI locally. Never launch paid agents in CI.
- `src/mcp/` and `src/search/` expose read-only tools. Preserve the protocol versions,
  startup tool groups, resource limits, index invalidation and clean shutdown. Test reloads
  after timestamp, size, creation, deletion and Git pin changes. Never serve stale successes.

## Releases and docs

- `Cargo.toml` owns the version. Keep `ui/package.json` and both lockfiles in sync. `src/lib.rs` contains the
  January migration input and the September, November and December reader versions. For a spec bump, update schemas, tag and commit in CI,
  examples, fixtures, issue templates, migration logic, help and docs together.
- Follow [the release checklist](CONTRIBUTING.md#releasing-maintainers). A breaking change
  in `0.x` advances the minor. Update migration ranges, fixtures and dated release notes.
  Use `node scripts/check-release.mjs vX.Y.Z ./target/release/opentp` before tagging.
- The CI workflow tests Linux x64, Windows x64, macOS arm64 and macOS x64. Pushes under
  `ci/` exercise packaging. Only the tag workflow publishes the four verified binaries
  and `SHA256SUMS`. Preserve asset names and the `install/` checksum contract.
- CLI docs need Starlight frontmatter (`title`, `description`, `sidebar.order`). Write
  cross-page links as `/cli/<page>` or `/cli/<page>#<anchor>`. Use words and spaces for
  linked headings. Run examples on a disposable plan and check sample output. Coordinate
  new sidebar entries, documentation sync and the CLI schema redirect in the website repo
  after publication. Never edit generated site copies here.
