# Contributing to OpenTrackPlan

Thank you for your interest in contributing to OpenTrackPlan! This document provides guidelines and instructions for contributing.

## Code of Conduct

By participating in this project, you agree to maintain a respectful and inclusive environment for everyone.

## How to Contribute

### Reporting Bugs

1. Check if the bug has already been reported in [Issues](https://github.com/opentrackplan/opentp-cli/issues)
2. If not, create a new issue using the bug report template
3. Include:
   - Clear description of the problem
   - Steps to reproduce
   - Expected vs actual behavior
   - Your environment (OS, `opentp --version`, and how you installed it: installer, GitHub Release binary or from source)

### Suggesting Features

1. Check existing [Issues](https://github.com/opentrackplan/opentp-cli/issues) for similar suggestions
2. Create a new issue using the feature request template
3. Describe the use case and expected behavior

### Pull Requests

1. Fork the repository
2. Create a feature branch: `git checkout -b feature/my-feature`
3. Make your changes
4. Add regression tests and run the relevant checks below.
5. Update the source docs and changelog for user-visible changes.
6. Commit with a clear message.
7. Push and create a pull request.

## Development Setup

### Prerequisites

- Rustup installs the toolchain pinned in `rust-toolchain.toml`, including rustfmt and Clippy. The TLS dependency needs a native C/C++ toolchain and CMake. See the [CI matrix](.github/workflows/ci.yml) for platform setup.
- Git is used for application plans and local repository tests. The test process must be able to bind a loopback port.
- Cargo builds and tests the CLI from a shallow checkout. Build the private UI in `ui/` with Node.js 24 and npm for `serve` or a distributable executable. The extra command and release scripts use Node.js 24 with its standard library. The release rehearsal also uses tar and a separate specification checkout with the published tags.

### Getting Started

```bash
git clone https://github.com/opentrackplan/opentp-cli.git
cd opentp-cli
(cd ui && npm ci --ignore-scripts && npm test && npm run build)
cargo build --locked --release --features embed-ui
./target/release/opentp validate --root tests/data/coverage-valid
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
```

### Iterate on the browser UI

For fast React updates, keep a packaged development binary running on the default port with a disposable plan. In one terminal run `./target/release/opentp serve --root tests/data/coverage-valid`. In another run `cd ui` followed by `npm run dev`. Open `http://127.0.0.1:5173/`. Vite reloads frontend changes and forwards only local API requests to Rust at `127.0.0.1:8080`. Restart the binary to test Rust changes. Run `npm run format:check` and rebuild the assets before testing the packaged executable.

### Test the built executable

```bash
node tests/compat/compare.mjs ./target/release/opentp
node scripts/check-release.mjs - ./target/release/opentp
node scripts/smoke-release.mjs ./target/release/opentp
```

The [executable checks](tests/compat/README.md) run the Rust binary on disposable copies. The core checks need no CLI history or UI dependencies. For Rust-only work, use `cargo test --locked` or `cargo build --locked`. The resulting development executable omits UI assets. For focused development, run `cargo test --locked --test import`. Keep expected output independent of the code under test.

### Project structure

One Cargo package contains the binary and the library used by the CLI and its tests. There is no separate public library release.

| Paths | Responsibility |
|---|---|
| `src/main.rs`, `src/lib.rs`, `src/cli/`, `src/diagnostics/` | Process entry, command dispatch, reports and exit status |
| `src/config/`, `src/model/`, `src/parser/` | Local and pinned plans, settings, tracker paths, source documents and checked writes |
| `src/resolver/`, `src/validation/` | Layers, references, structural checks, semantics, drafts and overlap |
| `src/transforms/`, `src/checks/` | Key generation, rules, patterns and webhooks |
| `src/generators/`, `src/import/`, `src/migrate/` | Exports, safe imports and version-specific edits |
| `src/mcp/`, `src/search/`, `src/snapshot.rs` | Stdio protocol, read-only tools, plan snapshots and text search |
| `src/matching/`, `src/inspection.rs`, `src/diff/` | Logical hits, overlap evidence, local Git input and semantic comparison |
| `src/serve/`, `ui/`, `build.rs` | Loopback service, React source, browser tests and verified asset embedding |
| `tests/`, `tests/data/`, `tests/compat/` | Rust integration tests, shared fixtures and executable checks |
| `schemas/`, `docs/`, `install/` | Public schemas, source documentation and binary installers |

`schemas/opentp.cli.schema.json` is the source for CLI settings. Keep the schema, `src/validation/schema/settings.rs`, tests and docs aligned. The files in `schemas/spec/` and `schemas/spec-2026-11/` must match the September and November tags respectively. Compare `schemas/spec-2026-12/` and `tests/data/spec-2026-12.json` with the December revision pinned by CI. See [December benchmarks](tests/bench/README.md#december-reader-and-clients) for named domains and nested data.

### Code style and extensions

Run `cargo fmt --all` and Clippy on Rust code. Use Biome for JavaScript test scripts. Put unit tests near the implementation or test public behavior in `tests/*.rs`. Add a handler directly to the Rust code, then rebuild with `cargo build --release --locked`.

- Add key generation steps to `STEPS`, `check_step` and `apply` in `src/transforms/mod.rs`. Cover parameters, text handling and template use.
- Add checks to `NAMES` and `builtin` in `src/checks/rules.rs`. Test bindings, failure messages and interaction with portable checks.
- Add generators to `BUILTINS` and `Context::generate` in `src/generators/mod.rs`. Update command help and review `src/mcp/generate.rs`. Test output paths, stdout, filters, invalid input and MCP output. Compile and execute the [client consumers](tests/clients/README.md) when their behavior changes.
- Document deliberate changes to supported behavior and cover them in Rust tests or [executable checks](tests/compat/README.md).

### Continuous Integration

A single frontend job installs locked dependencies, tests the components, checks TypeScript and builds the assets. The release builds verify the same manifest digest, source hashes and asset hashes. Each OS then runs HTTP and Chromium checks against the packaged executable. The Apple Silicon job also exercises Firefox and WebKit.

[CI](.github/workflows/ci.yml) checks formatting, Clippy, Rust tests, both MCP revisions, installers and large pipes. It tests all four binaries on their own operating systems. Each binary checks all three schema bundles, the shared conformance cases and all six December examples. It rehearses direct upgrades to December from the January, September and November tags and tests the earlier routes. Linux compiles the TypeScript and Android consumers. Apple Silicon compiles the Swift package and runs it on an iOS simulator. Each client exercises actual SDK types, compares hand-written payloads and rejects invalid calls. Packaging checks that all three recordings agree. Pushes to `ci/**` and manual runs exercise packaging without publishing.

The native runners are Ubuntu 26.04 x64, Windows Server 2025 x64 and macOS 26 on both Apple Silicon and Intel. CI verifies the runner architecture before compiling. Update each pinned action to the full commit behind a reviewed release and keep its version comment current.

New commits supersede earlier runs for the same branch or pull request. Let main finish before tagging so two matrices for the same revision do not compete for runners. If GitHub cannot assign an Apple Silicon runner, retry the failed job. For a separate capacity check, run **CI** manually on the same ref and select `macos-15`. The alternate image still runs all tests and packaging. It never publishes or replaces a required release check.

## Releasing (maintainers)

1. Choose a version. Breaking changes in `0.x` require a new minor. Set `package.version` in `Cargo.toml` and run `cargo check` to update `Cargo.lock`. Match the private UI version with `(cd ui && npm version X.Y.Z --no-git-tag-version)` and rebuild its assets.
2. Start a dated changelog section for that version. Update the pinned version in `README.md`, `docs/getting-started.md` and the examples in both installer scripts. Update the migration range, expected fixtures, examples, compatibility expectations and user guidance when the minor changes. Review version-dependent differences separately from the frozen baseline.
3. Build and verify the candidate with the checks above. Run `node --test scripts/release-guards.test.mjs`. The CI variable `SPEC_COMMIT` pins the reviewed OpenTrackPlan commit. Before a CLI release, verify the annotated specification tag points to that commit. With the full spec checkout at that revision, pass `../opentp-spec <full-spec-commit>` after the binary path to test the tag requirement locally. Run `node scripts/check-release.mjs vX.Y.Z ./target/release/opentp` before tagging. Keep `schemas/opentp.cli.schema.json` at its current path.
   On `ci/X.Y.Z`, keep `Candidate X.Y.Z reviewed on YYYY-MM-DD.` as the first line of the unreleased section during rehearsal. Replace it with the dated version heading when finalizing the release notes. The tag workflow accepts only the dated release section.
4. Push an approved commit and a new `vX.Y.Z` tag. [Release CI](.github/workflows/release.yml) checks metadata and runs the full matrix. It verifies `SHA256SUMS` and uploads the exact four binaries that passed CI. A tag with a prerelease suffix becomes a GitHub prerelease.
5. Verify all five assets, the installer paths and the intended latest release. Coordinate the corresponding website schema redirect and documentation update from released refs. Published tags are immutable. Resolve regressions with a new patch.

### Distribution

The CLI ships only as release binaries. Keep `publish = false`. The old npm package is obsolete.

## Commit Messages

Use clear, descriptive commit messages:

- `feat: add new transform step`
- `fix: resolve validation error for empty fields`
- `docs: update README with examples`
- `test: add tests for webhook rule`
- `refactor: simplify pattern matching logic`

## Questions?

Feel free to open an issue for any questions about contributing.

## License

By contributing, you agree that your contributions will be licensed under the Apache License 2.0.
