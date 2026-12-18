# Release executable checks

Run from the CLI repository root with a release build containing the UI.
Node runs the checks. The executable itself needs no JavaScript runtime.

```sh
node tests/services/native.mjs ./target/release/opentp
node tests/services/live.mjs ./target/release/opentp
```

- `native.mjs` inspects linkage and starts the executable with an empty PATH.
  It alternates file and stdin runs against the hand-reviewed
  [silver records](../data/silver/). An optional second argument receives
  JSON containing size, timing samples and library names.
- `live.mjs` uses a temporary plan and ephemeral loopback ports. It verifies
  frame boundaries, appends, truncation, EOF, an idle partial line, snapshot
  publication, rolling attribution, port conflicts, a slow client, scrape
  format and counters, one reader shared with the reference, and invalidation
  after a settings edit. Unix also checks a graceful SIGINT. Node terminates
  a Windows child when asked to send SIGINT, so that assertion is Unix-only.

These tests run on the four release executables. They do not require a
database, broker, container service, credentials or a Prometheus installation.
For local profiling see the [benchmark drivers](../bench/README.md).
