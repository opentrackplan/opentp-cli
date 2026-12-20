---
title: opentp coverage
description: Measure current tracking coverage and explain unexpected traffic from a JSONL file or stdin. Observe a live stream in the local UI or Prometheus.
sidebar:
  order: 10
---

# opentp coverage

Use `coverage` to find the events you observed, the ones that only matched an older payload and the ones that need investigation. Start with a file of **processed hits**. Each record must be one JSON object with the logical payload fields at the top level, just like [match](/cli/match).

```sh
opentp coverage ./silver.jsonl --target web
cat ./silver.jsonl | opentp coverage - --target web --json
```

An enriched Snowplow record can work directly when its names and JSON types match the plan. A collector timestamp or extra context field is fine. A string `"0"` remains a string. Flatten any tracker envelope upstream. The CLI uses the actual payload and never fills in the event name from the file path or translates tracker bindings.

Each line below is one hit. Repeated identifiers count again.

```jsonl
{"event_name":"login_click","auth_method":"email","platform":"web"}
{"event_name":"login_click","auth_method":"google","platform":"android"}
```

With piped stdin the `-` is optional. For an ongoing stream, `--follow` publishes a new snapshot about every five seconds. `--window` and `--metrics` each enable this mode automatically.

```sh
# The file is read from the beginning. Keep watching for appended lines.
opentp coverage silver.jsonl --target web --window 15m --metrics

# Open the reference with the same rolling interval and one shared reader.
opentp serve --coverage silver.jsonl --target web --window 15m --metrics
```

Choose one command per stream. The [reference](/cli/serve#observed-coverage) can publish metrics while serving the UI.

## Reading a report

The CLI loads and validates the plan once. It uses the same identity rules, field checks, resolved types and legacy dictionaries and version history as `match`. A nested product or composite string is one part of its containing hit. A bad child counts once toward `invalid` after recognition. Each input record has exactly one outcome.

| Outcome | Meaning |
| --- | --- |
| `malformed` | No valid JSON hit, including an oversized record |
| `unrouted` | The selected mapping could not choose a target |
| `unmatched` | No event version recognizes this hit |
| `ambiguous` | Two or more distinct keys recognize it, even if only one passes validation |
| `matched` | One key recognizes it and at least one version validates fully |
| `invalid` | One key recognizes it and every recognized version has a known error |
| `incomplete` | One key recognizes it and no version validates fully, but at least one version has only skipped checks |

`evaluated` is the sum of the last five outcomes. The **match rate** is `matched / evaluated`. A valid current version takes precedence over a historical match for the same key. `matchedHistoricalOnly` counts hits compatible only with older versions. A hit can pass several versions. Compatibility alone cannot identify the version a client used.

A **deployment** is one actual event and target combination in scope. For instance, an event sent to web and iOS has two deployments. Aliases, selector names and historical versions do not create more deployments.

- An active deployment is **covered** once a hit uniquely identifies its key and passes the current version. An event is covered once any of its active deployments is covered. Target coverage counts each deployment separately.
- A deployment is **unseen** when no hit has identified it at all. Invalid, ambiguous and historical hits count as recognition. They can explain why a deployment is still uncovered.
- The active denominator includes events with an omitted lifecycle. Draft, deprecated and other inactive deployments remain visible and can participate in ambiguity. A version's own deprecation flag is reported separately.
- `eligibleCurrent` counts credited current hits on active deployments. The source yield is `eligibleCurrent / records`. Rates with a zero denominator are `null` in JSON. Empty input sets `run.noData`.
- `lastSeenAt` and `lastCoveredAt` use observation time in UTC. The report describes this interval and this target selection. Missing traffic alone cannot prove missing instrumentation.

For example, the [public sample](https://github.com/opentrackplan/opentp-cli/tree/main/tests/data/silver) has 16 records, including one malformed object and two unknown routes. Eight of the 13 evaluated hits match, two only through history. Five hits earn current coverage. Two are repetitions of the same deployment. The result is 3 of 6 active events and 4 of 9 deployments covered. Only one of the five uncovered deployments is unseen.

```sh
# From a checkout of the CLI
opentp coverage tests/data/silver/silver.jsonl --root tests/data/silver/plan --cli-config tests/data/silver/coverage.example.yaml --json
```

`observedOverlaps` counts unordered pairs of different keys recognized by the same hit on the same target. Use [overlap](/cli/overlap) for possible intersections, including ones with no observed traffic. Above 32 recognized keys on one hit the CLI omits that hit's pair details. At most 1,000 distinct pairs are retained in canonical order. Check `diagnostics.detailTruncated`, `largeCollisionHits` and `omittedPairObservations`. Traffic totals remain exact for the input read. An unconstrained version can recognize every hit on its target. The report flags that evidence separately.

## Target routing

A plan with one target needs no extra routing. Use `--target web` for a stream already scoped to one concrete target. This overrides the route for every hit, even if a field says otherwise. For mixed traffic, configure [opentp.cli.yaml](/cli/config#coverage) with a map. Keep its header aligned with the plan. The `coverage` setting requires CLI 0.15 or newer.

```yaml
opentp: 2026-12
coverage:
  target:
    field: platform
    map: {browser: web, android: android, ios: ios}
```

The CLI looks up the literal top-level field and matches string values case-sensitively. A field named `app.platform` is one key. No casts, dot traversal or platform guessing occur. Unknown, missing, null and non-string values have separate reason counts. Targets in the map define the scope even when their record count is zero. Routing leaves the original payload intact. Use the same target when investigating one of these hits with [match](/cli/match).

## Files and stdin

An explicit file path is relative to the current working directory. LF, CRLF and an unterminated final line at EOF work. Blank lines count in `source.linesRead` and `diagnostics.blankLines` and stay outside traffic totals. Each hit can occupy up to 1 MiB and 64 levels. Oversized lines are drained to the next LF. Invalid UTF-8, nested duplicate keys and numbers that would lose precision each reject the affected record.

| Task | Command |
| --- | --- |
| Read an export once | `opentp coverage ./silver.jsonl --target web` |
| Take a sample | `opentp coverage ./silver.jsonl --target web --limit 10000` |
| Produce machine-readable output | `opentp coverage --target web --json < silver.jsonl` |
| Report while a file grows | `opentp coverage ./silver.jsonl --target web --follow` |
| Inspect the last 15 minutes | `opentp coverage - --target web --window 15m` |
| Share one input between the UI and Prometheus | `opentp serve --coverage - --target web --window 15m --metrics` |

- `--limit N` counts nonblank records, including malformed and unrouted ones. Reaching N ends a sample immediately, even when N happens to be the size of the file. The pipe reader can already have buffered subsequent bytes. Use an upstream selection for exact source boundaries.
- `--follow` on stdin publishes while reading and exits at EOF. Ctrl+C drains complete admitted records and discards a partial line. On a regular file, `--follow` starts at byte zero, waits for appends and accepts a line only once its LF arrives. Use an append-only file. The CLI stops on detected replacement, removal or truncation. For log rotation use a reader that understands that format.
- `--workers N` selects 1-32 matching workers. The default uses available parallelism up to four. One worker classifies inline. With multiple workers the plan is shared and counters merge in input order. Reading, output and serving metrics can use additional threads. A worker count never reserves CPU cores or creates more upstream consumers.
- Classification uses batches up to 128 records or 1 MiB. Staged and queued payloads share a 16 MiB limit. Reader buffers, plan data, counters and output are separate. A full input queue slows the reader. A slow output pipe can skip intermediate snapshots while preserving the totals.

## Rolling windows

Use `--window 15m` for both lifetime counts and a second `window` object with the same coverage and traffic fields. Choose 1-60 whole minutes, for example `60s`, `15m` or `1h`. The clock uses local processing time in UTC. Replaying a historical export measures the rate at which it is read. Filter on the actual event timestamp upstream if that is the desired time range.

The window covers `[start, end)` in completed ten-second buckets. At 12:00:25 UTC a one-minute view ends at 12:00:20 and begins at 11:59:20. The open bucket is already part of the lifetime totals. It can still be absent from the last window at EOF. The clock keeps advancing during silence, even in the middle of a line. `window.warmingUp` remains true until a full interval has been observed. Old counts and last-seen evidence expire together. If the estimated bucket storage exceeds 128 MiB the CLI stops with a diagnostic. Try a shorter interval.

## External readers

Use a reader that emits one **compact JSON object per line** on stdout and diagnostics on stderr. Let it select projections, time ranges, consumer groups, partitions, offsets, credentials and retries. The settings file cannot run shell commands. These examples use a shell with `pipefail` so an upstream failure also fails the pipeline. Inspect the producer's exit status before accepting an export.

### Kafka with kcat

This example uses [kcat](https://github.com/edenhill/kcat) and a dedicated monitoring group. Set `KCAT_CONFIG` to a local kcat configuration file containing broker and authentication settings. Choose a group name and [offset policy](https://github.com/confluentinc/librdkafka/blob/master/CONFIGURATION.md) for your environment. The payload must already be a single-line JSON object.

```sh
set -o pipefail
kcat -F "$KCAT_CONFIG" -q -X isolation.level=read_committed \
  -X auto.offset.reset=latest -X allow.auto.create.topics=false \
  -f '%s\n' -G opentp-coverage-live silver.events |
  opentp coverage - --target web --window 15m --metrics
```

The reader owns group membership and commits. A group offset can advance before the CLI has counted a record. `latest` applies when the group has no usable starting offset. The pipe carries only values. It cannot distinguish an empty value from a blank line or preserve broker metadata. Decode tombstones, multi-line records and binary envelopes upstream. Monitor broker lag separately.

A restart begins with empty counters and a new window. For a reproducible audit, retain an immutable JSONL export and its selection criteria, pin the plan revision and replay the whole file. For a single live dashboard, use one reader feeding one process. Summing distinct event counts across consumers can double count a key seen by several of them.

### ClickHouse and other warehouses

Project the logical columns consumed by matching, validation and routing, including fields required by historical versions. A missing required column changes the verdict. Preserve JSON types, in particular booleans and numeric fields. The [JSONEachRow format](https://clickhouse.com/docs/interfaces/formats/JSONEachRow) gives one object per line.

```sh
set -o pipefail
clickhouse client --query "
  SELECT event_name, amount, session_id
  FROM analytics.silver
  WHERE collector_tstamp >= now() - INTERVAL 1 DAY
  SETTINGS output_format_json_quote_64bit_integers = 0
  FORMAT JSONEachRow" |
  opentp coverage - --target web --json
```

The column names above are illustrative. Check numeric precision against the plan. Keep one row per hit. `GROUP BY` changes multiplicities and a column named `count` has no special meaning. The same contract works with an export from any other system.

## Prometheus

Add `--metrics` to start a separate read-only HTTP listener for the life of the observer. The default is `http://127.0.0.1:9108/metrics`. Use `--metrics=127.0.0.1:9200` for another port or `--metrics 127.0.0.1:0` to pick an available one. The address is printed on stderr. Binding fails before any records are consumed if the port is occupied. No listener for metrics opens without this option.

The endpoint serves aggregate snapshots without authentication or TLS. Keep it on loopback or use a trusted network and a secured proxy. Only an explicit numeric address can change the bind interface. Scrapes do not read input, evaluate matches or affect the reporting clock. Plan target names and fixed outcome and state labels are the only label values. The response omits event keys, payloads, field values and input paths.

Add a job under `scrape_configs` in the [Prometheus configuration](https://prometheus.io/docs/prometheus/latest/configuration/configuration/). Point [Grafana](https://grafana.com/docs/grafana/latest/datasources/prometheus/) at Prometheus.

```yaml
scrape_configs:
  - job_name: opentp
    scrape_interval: 5s
    static_configs:
      - targets: ["127.0.0.1:9108"]
```

| Metric | Meaning |
| --- | --- |
| `opentp_coverage_records_total{outcome}` | Lifetime counter split into `matched_current`, `matched_historical_only`, `invalid`, `incomplete`, `ambiguous`, `unmatched`, `unrouted` and `malformed` |
| `opentp_coverage_events{state}` | Distinct `eligible` or `covered` keys in the active scope |
| `opentp_coverage_deployments{target,state}` | `eligible` or `covered` event and target pairs per configured target |
| `opentp_coverage_window_seconds` | Configured width in seconds, zero for lifetime |
| `opentp_coverage_window_records` | Nonblank records in the active scope |
| `opentp_coverage_window_ready` | Zero during warm-up, one once ready or in lifetime mode |
| `opentp_coverage_last_record_timestamp_seconds` | Unix time of the last processed nonblank record, absent until the first |
| `opentp_coverage_snapshot_timestamp_seconds` | Unix time of the latest published snapshot |

All metrics except `records_total` are gauges. With `--window`, coverage gauges use the closed interval. Otherwise they cover the process lifetime. Counters always grow until the process exits. All eight outcomes appear even at zero.

For records per second, grouped by outcome, use the following PromQL.

```promql
sum by (job, instance, outcome) (rate(opentp_coverage_records_total[5m]))
```

For the percentage of eligible events with current coverage, omit results during warm-up, when no records arrived or when no events are eligible.

```promql
100 * opentp_coverage_events{state="covered"}
  / ignoring(state) (opentp_coverage_events{state="eligible"} > 0)
  and ignoring(state) (opentp_coverage_window_ready == 1)
  and ignoring(state) (opentp_coverage_window_records > 0)
```

Check `up{job="opentp"}` for a failed scrape. Compare `time() - opentp_coverage_snapshot_timestamp_seconds` with `time() - opentp_coverage_last_record_timestamp_seconds` to distinguish a stalled reporter from an idle input. For exact errors, version evidence and intersections open the local UI.

## Output and exit codes

Use `--json` for a single `reportVersion: 1` document. With `--follow --json` each line is a complete replacement snapshot. Use `run.sequence` and `run.asOf` to identify updates. `run.coalesced` counts intermediate snapshots replaced while stdout was busy. The terminal report takes priority. Diagnostics go to stderr. Reports contain aggregate evidence, plan keys and input counts. They omit hit values and file paths.

| Exit | Meaning |
| --- | --- |
| `0` | Reached EOF or the requested sample limit |
| `2` | Invalid options, plan or configuration, unreadable input, unavailable metrics address or output failure |
| `130` | Interrupted by the operator |

Ctrl+C requests a final snapshot. Once interrupted, the CLI allows up to five seconds to finish writing after intake stops. If stdout still blocks, the CLI exits with code 2. Discard any unfinished JSON line.

`run.complete: true` means EOF was reached. It cannot establish whether an upstream reader succeeded. A sample sets `run.limited` and `stopReason: limit`. A read failure after progress produces a partial report with `run.state: failed`. A failure before progress can leave stdout empty. Counts are exact up to 9,007,199,254,740,991. Above this bound aggregation fails explicitly.

For the local dashboard use [serve](/cli/serve#observed-coverage). Ordinary `serve` stays offline.
