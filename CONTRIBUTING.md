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

- Rustup installs the toolchain pinned in `rust-toolchain.toml`, including rustfmt and Clippy. The C dependencies need a native compiler and build tools. Use the platform setup in [native.yml](.github/workflows/native.yml) for distribution builds.
- Git is used for application plans and local repository tests. The test process must be able to bind a loopback port.
- Use Node.js `^20.19.0 || >=22.12.0` and npm for the TypeScript reference, schema generation, compiler tests and compatibility harness. The dev dependencies pin Bun for those checks. Ordinary native builds and built-in commands do not run it.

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
npm ci
npm run lint
npm run typecheck
npm run schema
git diff --exit-code -- schemas/opentp.cli.schema.json
node tests/compat/verify.mjs
node scripts/check-release.mjs - ./target/release/opentp
```

The [compatibility suite](tests/compat/README.md) runs the original Vitest tests, a Rust build with the test-only `reference` feature, the TypeScript bundle and the native executable. For quicker iterations, run `cargo test --locked --test import` or `npm test -- src/import/import.spec.ts`. Keep saved inputs and expected answers independent of the candidate. Exercise commands that write files on disposable copies.

### Project structure

One Cargo package contains the binary and the library used by the CLI and its tests. There is no separate public library release.

| Paths | Responsibility |
|---|---|
| `src/main.rs`, `src/lib.rs`, `src/cli/`, `src/diagnostics/` | Process entry, command dispatch, reports and exit status |
| `src/config/`, `src/model/`, `src/parser/` | Local and pinned plans, settings, tracker paths, source documents and checked writes |
| `src/resolver/`, `src/validation/` | Layers, references, structural checks, semantics, drafts and overlap |
| `src/transforms/`, `src/checks/` | Key generation, rules, plugins and webhooks |
| `src/generators/`, `src/import/`, `src/migrate/` | Exports, safe imports and version-specific edits |
| `src/mcp/`, `src/search/` | Stdio protocol, read-only tools, plan snapshots and search index |
| `tests/`, `tests/data/`, `tests/compat/` | Rust integration tests, shared fixtures, reference evidence and executable comparisons |
| `schemas/`, `docs/`, `install/` | Public schemas, source documentation and binary installers |

The original TypeScript files stay beside Rust during the transition. `src/cli.ts` builds to `dist/index.cjs` with `npm run build`. `schemas/opentp.cli.schema.json` is generated from `src/cliconfig/schema.ts` with `npm run schema`. Keep the five files in `schemas/spec/` identical to the supported spec tag.

### Code style and extensions

Run `cargo fmt --all` for Rust and use Biome for JS and TS. Put unit tests near the implementation, or exercise the public behavior in `tests/*.rs`.

- Register a key generation step in `src/transforms/mod.rs`. Cover parameters, text handling and template use.
- Register a built-in check in `src/checks/rules.rs`. Test its binding, validation, messages and interaction with the portable checks.
- Register a generator in `src/generators/mod.rs`. Test the file and stdout paths, filters, invalid input and MCP output. Compile and execute generated TypeScript when its behavior changes.
- Keep the TypeScript reference and its own tests runnable during the transition. Changes to the supported surface must be reflected in the compatibility tests and docs. Document any deliberate divergence.

### Continuous Integration

[CI](.github/workflows/ci.yml) runs the TypeScript tests on Node 20 and 22, checks the generated bundle and exercises the Bun binary. It compares the five schemas with the exact spec commit before running the examples. [Native CI](.github/workflows/native.yml) checks formatting, Clippy, tests and the compatibility suite. It builds and exercises each target on its own OS, including both MCP revisions, installers and large pipes.

## Releasing (maintainers)

1. Decide on a new version. Breaking changes in `0.x` require a new minor. Set `package.version` in `Cargo.toml`, run `cargo check` to refresh the root package in `Cargo.lock` and run `npm version X.Y.Z --no-git-tag-version` for both npm metadata files.
2. Start a dated changelog section for that version. Update the migration range, expected fixtures, examples, compatibility expectations and user guidance when the minor changes. Review version-dependent differences separately from the frozen baseline.
3. Build and verify the candidate with the checks above. Run `node scripts/check-release.mjs vX.Y.Z ./target/release/opentp` before tagging. Keep `schemas/opentp.cli.schema.json` at its current path.
4. The repository variable `OPENTP_RELEASE_ENGINE` selects the release implementation. Its default and `bun` keep the reference path. Only after explicit approval and a successful platform matrix, set it to `rust` to reuse the verified native binaries. Unknown values fail the release.
5. A maintainer pushes the approved commit and a new `vX.Y.Z` tag. [Release CI](.github/workflows/release.yml) checks metadata and runs the full verification workflow. It smoke-tests each selected executable again, computes `SHA256SUMS` and publishes the four binaries and checksums. A tag with a prerelease suffix becomes a GitHub prerelease.
6. Verify all five assets, the installer paths and the intended latest release. Coordinate the corresponding website schema redirect and documentation update from released refs. Published tags are immutable. Resolve regressions with a new patch.

### Distribution

The CLI ships only as release binaries. Keep `publish = false` and `package.json` private. The old npm package is obsolete.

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
