---
title: opentp coverage
description: Measure current tracking coverage and explain unexpected traffic from processed JSONL, Kafka and ClickHouse records.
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

For the optional network sources, set up [named sources](#named-sources) and [local connections](#local-connections) first.

```sh
opentp coverage
opentp coverage --source kafka --since 2h
opentp coverage --source kafka --follow --window 15m
opentp coverage --source clickhouse --since 7d
opentp serve --coverage kafka --window 15m
```

## Reading a report

The CLI loads and validates the plan once. It uses the same identity rules, field checks, resolved dictionaries and version history as `match`. Each input record has exactly one outcome.

| Outcome | Meaning |
| --- | --- |
| `malformed` | No valid JSON hit, including an oversized record or Kafka tombstone |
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
opentp coverage --root tests/data/silver/plan --cli-config tests/data/silver/coverage.example.yaml --json
```

`observedOverlaps` counts unordered pairs of different keys recognized by the same hit on the same target. Use [overlap](/cli/overlap) for possible intersections, including ones with no observed traffic. Above 32 recognized keys on one hit the CLI omits that hit's pair details. At most 1,000 distinct pairs are retained in canonical order. Check `diagnostics.detailTruncated`, `largeCollisionHits` and `omittedPairObservations`. Traffic totals remain exact for the input read. An unconstrained version can recognize every hit on its target. The report flags that evidence separately.

## Named sources

Define optional source aliases and routing in [opentp.cli.yaml](/cli/config). Keep the `opentp` header aligned with the plan. A 0.14 installation rejects the new `coverage` setting. Update CLI pins before adding it. The specification stays unchanged.

```yaml
opentp: 2026-11
cli: ">=0.15 <0.16"
coverage:
  source: sample
  target:
    field: platform
    map:
      web: web
      browser: web
      android: android
      ios: ios
  sources:
    sample:
      type: jsonl
      file: ./silver.jsonl
    kafka:
      type: kafka
      connection: stream
      topic: silver.events
      since: 2h
      start: latest
    clickhouse:
      type: clickhouse
      connection: warehouse
      database: analytics
      table: silver_events
      timestamp: collector_tstamp
      columns: [platform, event_name, auth_method]
      since: 7d
```

`--source NAME` overrides `coverage.source`. A positional file or `-` overrides the default too. Choose one explicit input. In an application repository only the local settings can select a source. The plan must be available locally, including any pinned Git dependency. Coverage never runs a webhook.

Use `--target ID` for a stream already scoped to a concrete target. That option evaluates every hit against that target, even if a platform field says something else. Without it, `coverage.target` looks up one literal top-level field. Routing is case-sensitive and accepts string values. No casts, dot traversal or platform guessing occur. Unknown, missing, null and non-string values have separate reason counts. Targets in the map define the scope even when their record count is zero. Without a mapping, a single declared target is automatic.

### Files and stdin

An explicit file path is relative to the current directory. Configured files stay inside the settings directory and cannot traverse symlinks. Use `-` on the command line for a pipe. LF, CRLF and an unterminated final line work. Blank lines are excluded and counted separately. The maximum is 1 MiB per hit and 64 levels. Invalid UTF-8, nested duplicate keys and numbers that would lose precision each reject the affected record. A read failure stops the scan.

## Local connections

A named network source references an operator-managed profile. Keep the profile **outside the plan and application roots**. Pass `--connections FILE` or set `OPENTP_COVERAGE_CONNECTIONS`. Only the selected profile resolves credentials. No additional client installation is required.

```yaml
connections:
  stream:
    type: kafka
    brokers: ["broker.example.invalid:9093"]
    topics: [silver.events]
    security: sasl_tls
    mechanism: scram_sha_512
    usernameEnv: OPENTP_KAFKA_USER
    passwordEnv: OPENTP_KAFKA_PASSWORD
    caFile: ./broker-ca.pem
  warehouse:
    type: clickhouse
    url: https://warehouse.example.invalid:8443
    tables: [analytics.silver_events]
    usernameEnv: OPENTP_CH_USER
    passwordEnv: OPENTP_CH_PASSWORD
```

Use a read-only account with access limited to the required metadata and data. Populate the referenced variables outside the repository. Do not put credentials in the plan, URL or arguments. `caFile` supplies a trusted PEM certificate relative to the profile file. Omit it for normal public trust roots. Remote connections verify TLS and the hostname. Kafka supports `tls` without SASL or `sasl_tls` with `scram_sha_256` or `scram_sha_512`. For anonymous loopback tests only, use `security: plaintext` for Kafka or an `http://127.0.0.1:PORT` origin for ClickHouse. Omit all credential and TLS fields in those profiles.

## Kafka ranges

The CLI reads JSON message values using manual assignment and `read_committed` isolation. It checks topic read permission at startup and on metadata refresh when the broker reports authorized operations. Metadata visibility alone does not grant read permission. It never joins an application group, commits its offsets or requests topic creation. Null values count as malformed tombstones. Keys, headers and duplicate message identifiers do not determine recognition. The reader accepts uncompressed, gzip, LZ4, Snappy and Zstandard batches.

```sh
opentp coverage --source kafka --from earliest
opentp coverage --source kafka --partitions 0,1 --from 0=120,1=450 --until 0=220,1=600
opentp coverage --source kafka --since 2h --limit 50000 --json
opentp coverage --source kafka --follow --from latest --window 15m --workers 4
```

- A finite read needs a time lookback, `--from earliest` or an explicit offset map. Without `--until` each selected partition ends at its frozen committed boundary. An open transaction can hold back that boundary. Later appends are outside the cut.
- Offsets start **inclusive** and end **exclusive**. Maps must cover exactly the selected partitions. Missing `--partitions` selects all current partitions. Time and explicit start offsets cannot be combined. An expired start or an end beyond the committed boundary fails. When a leader is changing and the broker provides a stable topic ID, the CLI can retry an incomplete offset lookup up to three times. It accepts a fresh complete response only if the topic and partition set are unchanged.
- `--since 2h` uses the Kafka record timestamp. It seeks per partition and checks each timestamp again, including out-of-order values. Finite time eligibility is `[start, end)` in UTC. Check `filteredByTime` and the retention warning. An empty retained interval cannot establish earlier history.
- `--follow` defaults to the live end. Configure `start: earliest` or pass an explicit start to include backlog. A configured `since` is a finite default. Use `--since` explicitly for a live lookback. Changes to live partition membership require a new session.
- A rolling `--window` accepts 1-60 whole minutes. It reports the last closed ten-second buckets in **processing time** and separately retains lifetime totals. The window expires even when the stream is idle. Check `warmingUp` and `observationGap`. Shorten the window if its state would exceed 128 MiB.
- `--workers` accepts 1-32. The automatic setting uses up to four available CPU threads. The reader splits a poll into batches of up to 128 records or 1 MiB. Workers can share a busy partition. Counters and next positions advance only after all the results arrive in order. The worker queues and staging area share a 16 MiB payload budget. Client fetch and decompression buffers are separate. A compressed Kafka batch that expands beyond 32 MiB stops the read with an error. Reduce the producer batch size if needed. The 1 MiB per-record limit still applies.
- Live text reports show total offset lag, the age of the last progress update and any observation gap after resuming. In JSON, offsets and lag are decimal strings. `pollRetries` counts retries after a temporary poll error. A retry seeks back to the last applied positions and checks the topic again. Gaps and control batches mean lag in offsets may differ from the number of records. `pollToApplyMs` measures nonempty polls from delivery to aggregation, excluding the broker wait, rendering and checkpoint I/O. Percentiles use millisecond bins and report the maximum for the overflow bin.

### Resume a Kafka scan

```sh
opentp coverage --source kafka --since 2h --checkpoint ./run.json --limit 10000
opentp coverage --source kafka --checkpoint ./run.json
```

Choose a private local path and keep it out of Git. A new checkpoint saves the initial boundaries before reading, then the applied counts, window and next positions together roughly every five seconds and at a clean stop. A single-writer lock protects atomic replacement. Closed window buckets contain only aggregate counters and times. The file reuses compressed buckets across saves and never stores original records. A crash can replay a batch from the last saved cut. Its unsaved counts are discarded with it. The checkpoint contains aggregates and source positions. It does not contain hit samples or passwords.

Resume with the same plan, checks, dictionaries, target routing, cluster, topic, partitions, mode and window. Repeat `--follow` and `--window` if used. Omit `--since`, `--from` and `--until`. The saved cut fixes the interval. Any new limit applies to this invocation. Choose a new path for a different interval. An incompatible or corrupt file, insufficient broker identity, lost offsets or a changed topic stops the run. The checkpoint is local state and should only be supplied by a trusted operator.

## ClickHouse intervals

Use a table or view that exposes logical payload columns with the correct names and types. Project **every effective field** in the selected targets, including historical versions, and the routing column if used. The configured timestamp column defines a UTC interval with an inclusive start and exclusive end. The query binds identifiers and bounds as typed parameters and streams `JSONEachRow`. It sends a single `SELECT`. Custom SQL, aliases and transforms belong in a view.

```sh
opentp coverage --source clickhouse --since 7d --json
opentp coverage --source clickhouse --since 1h --limit 10000
```

Use a numeric column for numbers and a boolean column for booleans. Null values count as absent. The CLI requests numeric output for 64-bit integers. Values that cannot be represented exactly need a compatible projection. A missing column, invalid response row, server exception or truncated response fails the scan. No rows are replayed into partial counts. A limited query has unspecified ordering.

## Output and exit codes

Use `--json` for a single `reportVersion: 1` document. With `--follow --json` each line is a complete replacement snapshot. Use `run.sequence` and `run.asOf` to identify updates. A slow reader can miss intermediate snapshots. `run.coalesced` counts replacements and the terminal snapshot is retained. The nominal cadence is five seconds. Diagnostics go to stderr. Reports contain aggregate evidence, plan keys and positions. They omit hit values, database queries, endpoint addresses and credentials.

| Exit | Meaning |
| --- | --- |
| `0` | Exhausted the verified range, or reached the requested sample limit |
| `2` | Invalid options, plan or configuration, or a failure reading the source, saving progress or writing output |
| `130` | Interrupted by the operator |

Ctrl+C stops intake and requests a final snapshot. An ordinary slow output reader can take as long as it needs. Once interrupted, the CLI allows up to five seconds to finish writing after the reader stops. If the output pipe still blocks, the CLI exits with code 2. Discard any unfinished JSON line. A successful Kafka checkpoint remains resumable.

Only `run.complete: true` proves the requested range was exhausted. A sample sets `run.limited` and `stopReason: limit`. On a source failure, partial results carry `run.state: failed`. A failure before any progress can leave stdout empty. Counts are exact up to 9,007,199,254,740,991. Above this bound aggregation fails explicitly.

For the local dashboard use [serve](/cli/serve#observed-coverage). It reads the same reports. Ordinary `serve` stays offline.
