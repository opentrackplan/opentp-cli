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

The plan path must be new. It holds 1,000 keys with two payload versions
and a 10,000-record cycle. Each cycle includes
7,000 current, 1,000 historical-only, 1,000 invalid and 1,000 unknown hits.
Passing a second argument to `fixture.mjs` repeats the cycle for a standalone
file measurement. Use a single cycle for the drivers below.

Pushes to `ci/*` repeat the release matcher benchmark on all four native
targets. Each job lists the medians in its summary. The `match-<asset>`
artifact retains all samples. The `coverage-<asset>` artifact includes
seven new processes each for `--version` and the small file/stdin fixture.
The `jsonl-<asset>` artifact compares one and four workers on the same
million-hit file, stdin and wide stdin workloads described below.
For a paired startup measurement, `startup-<asset>` also contains nine
fresh processes per binary for `--version`, one-shot `match`, offline validation and a 1,000-event comparison.
The rehearsal verifies the published 0.16.1 Rust executable against
its pinned SHA-256 before running it with an empty PATH. It alternates
the execution order and compares the full match report on every run.
This step only runs on `ci/*`, outside ordinary CI and release builds.
To reproduce it with a verified release binary already on disk, run
`node tests/bench/startup.mjs "$bin" "$previous" /tmp/startup.json`.

Use a controlled host for timing decisions. The rehearsal checks workload
completeness and candidate counts without comparing clocks.

## File and pipe

`interval.mjs` compares a million narrow rows from a temporary file and stdin
with a million wide rows piped from memory. It verifies all traffic counts,
every event, target and version, and the 16 MiB queue bound. An optional
comma-separated list selects worker counts. Each pass includes startup,
plan inspection and the final JSON report.

```sh
node tests/bench/interval.mjs "$bin" /tmp/new-synthetic-plan 1,2,4,8
```

Output includes elapsed time, rows per second, first report time and sampled
peak RSS on Unix where `ps` is available. Repeat with rotating order and compare
medians on the same host. The narrow projection retains the fields used by
the plan. Each wide record carries forty additional fields and occupies
2,049 bytes including LF.

## Live stream

`stream.mjs` paces synthetic input into the executable's stdin, enables a
15-minute rolling window and checks a live scrape on a temporary loopback
port. Supply the executable, the single-cycle plan, `auto` or a positive
worker count, then one or more `seconds@records_per_second` steps.

```sh
node tests/bench/stream.mjs "$bin" /tmp/new-synthetic-plan auto 10@25000 10@100000 10@50000
node tests/bench/stream.mjs "$bin" /tmp/new-synthetic-plan 4 900@50000 60@100000 840@50000
```

The long profile offers 93 million records over 30 minutes. The driver
waits for backpressure, prints actual producer rates, and checks each
reported lifetime prefix and completed window against the deterministic
ten-hit cycle. It verifies per-key outcomes for whole cycles and prints
sampled CPU and RSS on Unix. Discard any result lacking the final
`"exact":true` row. This measures the JSONL pipeline. To include a separate
reader, measure that process and its input system independently.

## Agent workflows and snapshot cost

Use a verified 0.16.1 executable for the same host and architecture. Run the two binaries locally with the same CPU, filesystem and build profile. The workload uses only synthetic data in temporary directories. No agent or model is involved.

```sh
cargo build --locked --release --features embed-ui
python3 tests/bench/agents.py ./target/release/opentp "$previous" > agents.jsonl
cargo test --release --locked --lib revision::tests::benchmark_signatures -- --ignored --nocapture
python3 tests/agents/search.py "$previous" ./target/release/opentp
```

Use `--quick` on `agents.py` for one qualification pass. The full matrix includes sparse plans at 100, 1,000 and 10,000 events, broad predicates, a September reader, a cached application pin and 24,000 dictionary entries. Separate cold first access, warm inspection, post-edit reload, CLI validation and export, and 1, 10 and 100-document batches. Both versions apply the exact preview ID. The repeat workload deliberately expects existing destinations to be rejected.

After three warmups, retain 30 samples per short operation or five per large operation. JSON lines include median elapsed time, p95 for sufficiently large samples, response bytes and the executable identity. A sampled working set from `ps`, where available, is a lower bound on peak memory. Signature results separately record per-pass digest reads and elapsed microseconds with and without content reads. Metadata checks alone cannot identify every same-size edit with a restored timestamp. Keep machine-specific timings out of CI assertions.

## Review and offline HTML

```sh
node tests/bench/review.mjs "$bin" /tmp/review.json
node ui/site-bench.mjs "$bin" /tmp/site.json
```

The first command compares validation with and without source locations on clean and noisy plans. It times the action report separately and samples RSS where `ps` is available. The file generator runs five measured times for 100, 1,000 and 10,000 events after a reference build. The second command opens the output in Chromium three times, warms up the filter and reports p95 over 30 searches. Set `OPENTP_BROWSER` to `firefox` or `webkit` for another Playwright engine. CI compares byte hashes across the four native jobs.

## December workloads

Run `python3 tests/bench/december.py ./target/release/opentp` for the bounded
CI check. On Windows use `python`. Add `--full` to include 10,000 events,
1,000 named types, all client thresholds and 200-item orders. Use
`--only reading`, `--only generation`, `--only migration`, `--only diff`,
`--only composites`, `--only templates` or `--only wide` to isolate suites.
The templates workload cycles through 256 events and varies the number of
distinct templates across the former cache boundary. One and four workers
must produce the same per-event counts from identical input bytes.
The full set defaults
to five observations per read-only operation. Override with `--repeat N`.
Use a release build, idle hardware and a fresh output file for comparisons.

Each JSON Lines report identifies the executable and deterministic input.
Times include process creation, reading the plan and writing to local storage.
On Unix `wait4` gives the child's peak RSS. Unavailable counters are null.
A timing is valid only if the final row has `"exact":true`. Assertions compare
both representations, literal member counts and hashes, a separately counted
traffic manifest, the affected key set, file bytes after rejected changes
and the post-migration check. Over-budget projections must fail explicitly.
These figures do not include compiling the generated source.

For the ten-product interval, pass `1 products` or `1 inline` after the new
directory in `fixture.mjs`. The two forms use identical JSONL. Both run
100,000 rows, one million products and the same mixed outcome checks.
The ignored `matching::tests::benchmark_december` Rust test separates parsing
from classification and varies list length, failure position and frequency.

## December reader and clients

Use a verified v0.17.0 executable for the first two comparisons. Run the
following commands from the CLI root with the embedded UI release build.
The size delta is a signed observation in bytes. No size threshold applies.

```sh
bin=./target/release/opentp
node tests/bench/startup.mjs "$bin" "$control" startup.json
python3 tests/bench/agents.py "$bin" "$control" > agents.jsonl
python3 tests/bench/december.py "$bin" > smoke.jsonl
python3 tests/bench/december.py "$bin" --full > december.jsonl
cargo test --locked --release --lib benchmark_december -- --ignored --nocapture
```

The full matrix includes graph width, depth and fan-out, a 24,000 member
shared domain, explicit expansion errors, editable histories, migration,
nested streams and strings with typed captures. Use `--only generation`,
`--only migration` or `--only composites` for an individual suite. The
rollback measurement injects an error after publication on synthetic files.
The MCP benchmark never invokes a model. It includes a type-only reload
with restored timestamps and full pagination of a large enum.

Compile generated code separately with the pinned TypeScript dependency,
Swift and Kotlin/JVM on their supported hosts. Use the `KOTLINC` environment
variable for a non-default Kotlin compiler. Java is needed for compiled
Kotlin calls.

```sh
npm ci --prefix tests/clients/web --ignore-scripts
python3 -B tests/bench/clients.py "$bin" --sizes 256 257 --uses 1 --languages ts
python3 -B tests/bench/clients.py "$bin" > clients.jsonl
```

The second command for Python covers 1, 2, 256, 257, 4,096, 4,097 and
24,000 choices across 1, 100 and 1,000 methods. Each row has distinct
generation, compilation and replay times. Each language gets two clean
compiler processes with the same working directory. The warm run can reuse
module caches. No system cache is flushed. `peakKiB` is the OS high-water
mark reported by `wait4` or null where unavailable. Each client exercises
the final enum member, an object containing it, an array and the last
method. The regular CI consumers separately compile snippets copied from
the local reference and check private data, SDK calls and invalid code.
