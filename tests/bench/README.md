# Reproducing the coverage measurements

Run from the CLI repository root with the release build and the pinned Rust
toolchain. The ordinary Rust suite checks exact candidate and verdict parity
without timing thresholds. The ignored release benchmark prints one
`OPENTP_MATCH` JSON object per workload with nine samples for each path.

```sh
cargo test --locked --release --lib matching::tests::benchmark_match -- --ignored --nocapture
bin=./target/release/opentp
node tests/bench/fixture.mjs /tmp/new-synthetic-plan
node tests/bench/interval.mjs "$bin" /tmp/new-synthetic-plan
```

The plan path must be new. It holds 1,000 keys with two payload versions,
a local-only source alias and a 10,000-record cycle. Each cycle includes
7,000 current, 1,000 historical-only, 1,000 invalid and 1,000 unknown hits.
Passing a second argument to `fixture.mjs` repeats the cycle for a standalone
file measurement. Use a single cycle for the drivers below.

Pushes to `ci/*` repeat the release matcher benchmark on all four native
targets. Each job lists the medians in its summary. The `match-<asset>`
artifact retains all samples. The `coverage-<asset>` artifact includes
seven new processes each for `--version` and the small file/stdin fixture.
For a paired startup measurement, `startup-<asset>` also contains nine
fresh processes per binary for both `--version` and one-shot `match`.
The rehearsal verifies the published 0.14.0 Rust executable against
its pinned SHA-256 before running it with an empty PATH. It alternates
the execution order and compares the full match report on every run.
This step only runs on `ci/*`, outside ordinary CI and release builds.
To reproduce it with a verified release binary already on disk, run
`node tests/bench/startup.mjs "$bin" "$previous" /tmp/startup.json`.

Use a controlled host for timing decisions. The rehearsal checks workload
completeness and candidate counts without comparing clocks.

## File, pipe and ClickHouse

`interval.mjs` compares a million narrow rows from a temporary file and
stdin with a million wide rows piped from memory. It verifies all traffic
counts and every event, target and version. Include a third argument to
run the same checks against a disposable local ClickHouse server.

```sh
node tests/bench/interval.mjs "$bin" /tmp/new-synthetic-plan http://127.0.0.1:8123
```

This creates one temporary database with a narrow MergeTree table and a
wide view, then drops it. The CLI and the independent JSONEachRow export
read the same million logical rows. The last output line includes the
digest of the measurements, query log counters when available, time to
first export chunk and a sampled client RSS peak on Unix.

## Kafka

Use a dedicated **local test broker** with no other writers or readers
and a pre-created `silver.perf` topic with 12 partitions. This test writes
to that topic. Plan retention for the workload, including compression
and headroom for the largest expected backlog. At 25,000 records/s the
uncompressed input rate is about 51 MB/s. A local JDK 21 and Kafka 4.1.1
libraries are required for the producer.

```sh
node tests/bench/stream.mjs "$bin" /tmp/new-synthetic-plan /path/to/kafka/libs \
  127.0.0.1:9092 4 12 base 60@10000 300@10000 300@25000 300@50000 300@100000
node tests/bench/stream.mjs "$bin" /tmp/new-synthetic-plan /path/to/kafka/libs \
  127.0.0.1:9092 4 12 checkpoint 900@25000 60@50000 840@25000
```

The last arguments specify workers, active producer partitions, mode
(`base`, `window` or `checkpoint`) and one or more `seconds@records_per_second`
steps. Use one active partition for skew. The last mode includes a 15-minute
window and a temporary checkpoint. Set `OPENTP_TEST_CODEC` to `none`, `gzip`,
`snappy`, `lz4` or `zstd` (default). The producer uses 192 KiB batches or
16 KiB for a single active partition. Repeated synthetic padding can expand
one compressed batch past the reader's 32 MiB safety limit. To vary the
producer setting, set `OPENTP_TEST_BATCH_BYTES` to 1024-1048576. Report
such failures separately. The total must comprise complete cycles.
Start with a short smoke test such as `10@10000`.

The producer starts only after the CLI confirms its initial cursor. The
driver records producer acknowledgements, partition lag, queue high water,
poll-to-apply latency, checkpoint bytes, RSS and CPU where available. It
asserts exact offsets and per-key totals. Lag over 500,000 on one partition
or 2,000,000 overall stops the test. Report any such run as saturated.
Keep load and timing results separate from correctness gates on shared CI.
