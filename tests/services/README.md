# Coverage service checks

Use a standalone release build with the embedded UI. Run the scripts from
the repository root. The command under test runs with an empty `PATH`.
Node, the test JDK, OpenSSL and the database are CI dependencies only.

```sh
bin=./target/release/opentp
node tests/services/native.mjs "$bin"
node tests/services/kafka.mjs "$bin" /path/to/kafka/libs
node tests/services/warehouse.mjs "$bin" /path/to/clickhouse
node ui/coverage-browser.mjs "$bin"
```

- `native.mjs` checks file and pipe results against the independent
  [example](../data/silver/expected.json), inspects load-time dependencies
  and reports seven cold process durations and bytes relative to 0.14.
  Supply a second argument to save the aggregate measurements as JSON.
- `kafka.mjs` uses a local Kafka 4.1.1 distribution, Java 21 and OpenSSL.
  It creates an isolated KRaft broker, ephemeral CA, SCRAM users and topics.
  The Java fixture owns all broker writes. It exercises uncompressed, gzip,
  Snappy, LZ4 and Zstandard batches, a decompression limit, open and
  aborted transactions, tail gaps, retention, time bounds, a disconnected
  reader, crash recovery and a live two-client session. The last check
  inspects existing group offsets and topic names.
  The authenticated reader has read access on one topic and metadata
  access only on another. Reading the second must fail before counting hits.
  Removing the first permission must also stop the live, idle subscription.
  Windows replaces a topic by starting a fresh store under the same cluster ID.
  Set `OPENTP_TEST_RESTART=1` to exercise that path on other platforms.
- `warehouse.mjs` starts a loopback ClickHouse server in a temporary directory.
  CI uses a dedicated WSL distribution on Windows. The loader accepts the
  distribution name there. Alternatively run `node tests/services/clickhouse.mjs
  "$bin" http://127.0.0.1:8123` against an isolated disposable instance.
  The fixture creates and drops its own database. An independent HTTPS
  responder injects redirects, authentication errors and interrupted bodies.
- `ui/coverage-browser.mjs` needs the browser setup described in
  [the executable guide](../compat/README.md). It exercises the real UI,
  stale report tokens, disabled routes, privacy and source isolation.

The [workflow](../../.github/workflows/ci.yml) pins service distributions
and runs the checks on the same binaries as the packaging rehearsal. Keep
connection profiles, private keys, service logs and payloads out of artifacts.
Use only disposable services for [load tests](../bench/README.md).
