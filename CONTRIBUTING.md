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
- Use Node.js 24, npm and tar for the full compatibility suite. CI also runs the pinned original tests with Node.js 22 and 26. Native builds and ordinary Rust tests need none of these tools.

### Getting Started

```bash
git clone https://github.com/opentrackplan/opentp-cli.git
cd opentp-cli
cargo build --locked --release
./target/release/opentp validate --root tests/data/coverage-valid
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
```

### Compatibility checks

```bash
node tests/compat/verify.mjs
node scripts/check-release.mjs - ./target/release/opentp
```

The [compatibility suite](tests/compat/README.md) checks out the original TypeScript source from the pinned Git object in a temporary directory, installs its locked dependencies there, then runs the original tests and compares them with Rust. Use a full clone. For quicker iterations, run `cargo test --locked --test import`. Keep saved inputs and expected answers independent of the candidate. Exercise commands that write files on disposable copies.

### Project structure

One Cargo package contains the binary and the library used by the CLI and its tests. There is no separate public library release.

| Paths | Responsibility |
|---|---|
| `src/main.rs`, `src/lib.rs`, `src/cli/`, `src/diagnostics/` | Process entry, command dispatch, reports and exit status |
| `src/config/`, `src/model/`, `src/parser/` | Local and pinned plans, settings, tracker paths, source documents and checked writes |
| `src/resolver/`, `src/validation/` | Layers, references, structural checks, semantics, drafts and overlap |
| `src/transforms/`, `src/checks/` | Key generation, rules, patterns and webhooks |
| `src/generators/`, `src/import/`, `src/migrate/` | Exports, safe imports and version-specific edits |
| `src/mcp/`, `src/search/` | Stdio protocol, read-only tools, plan snapshots and search index |
| `tests/`, `tests/data/`, `tests/compat/` | Rust integration tests, shared fixtures, reference evidence and executable comparisons |
| `schemas/`, `docs/`, `install/` | Public schemas, source documentation and binary installers |

`schemas/opentp.cli.schema.json` is the source for CLI settings. Keep the schema, `src/validation/schema/settings.rs`, tests and docs aligned. The five files in `schemas/spec/` must match the supported spec tag exactly.

### Code style and extensions

Run `cargo fmt --all` and Clippy on Rust code. Use Biome for JavaScript test scripts. Put unit tests near the implementation or test public behavior in `tests/*.rs`. Add a handler directly to the Rust code, then rebuild with `cargo build --release --locked`.

- Add key generation steps to `STEPS`, `check_step` and `apply` in `src/transforms/mod.rs`. Cover parameters, text handling and template use.
- Add checks to `NAMES` and `builtin` in `src/checks/rules.rs`. Test bindings, failure messages and interaction with portable checks.
- Add generators to `BUILTINS` and `Context::generate` in `src/generators/mod.rs`. Update command help and review `src/mcp/generate.rs`. Test output paths, stdout, filters, invalid input and MCP output. Compile and execute generated TypeScript when its behavior changes.
- Keep the reference commit in history. Document deliberate changes to the supported behavior and cover them in the [compatibility tests](tests/compat/README.md).

### Continuous Integration

[CI](.github/workflows/ci.yml) checks formatting, Clippy, Rust tests, both MCP revisions, installers and large pipes. It tests all four binaries on their own operating systems. Each binary checks the September schemas, the pinned November spec and the shared corpus. It verifies all four November examples and rehearses both migration paths using the immutable January and September examples. Separate jobs run the pinned reference and compatibility checks. Pushes to `ci/**` and manual runs exercise packaging without publishing.

The native runners are Ubuntu 26.04 x64, Windows Server 2025 x64 and macOS 26 on both Apple Silicon and Intel. CI verifies the runner architecture before compiling. Update each pinned action to the full commit behind a reviewed release and keep its version comment current.

New commits supersede earlier runs for the same branch or pull request. Let main finish before tagging so two matrices for the same revision do not compete for runners. If GitHub cannot assign an Apple Silicon runner, retry the failed job. For a separate capacity check, run **CI** manually on the same ref and select `macos-15`. The alternate image still runs all tests and packaging. It never publishes or replaces a required release check.

## Releasing (maintainers)

1. Choose a version. Breaking changes in `0.x` require a new minor. Set `package.version` in `Cargo.toml` and run `cargo check` to update `Cargo.lock`.
2. Start a dated changelog section for that version. Update the pinned version in `README.md`, `docs/getting-started.md` and the examples in both installer scripts. Update the migration range, expected fixtures, examples, compatibility expectations and user guidance when the minor changes. Review version-dependent differences separately from the frozen baseline.
3. Build and verify the candidate with the checks above. Run `node --test scripts/release-guards.test.mjs`. The CI variable `SPEC_COMMIT` pins the reviewed OpenTrackPlan commit. Before a CLI release, verify the annotated specification tag points to that commit. With the full spec checkout at that revision, pass `../opentp-spec <full-spec-commit>` after the binary path to test the tag requirement locally. Run `node scripts/check-release.mjs vX.Y.Z ./target/release/opentp` before tagging. Keep `schemas/opentp.cli.schema.json` at its current path.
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
