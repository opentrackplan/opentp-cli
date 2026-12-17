---
title: opentp overlap
description: Inspect event pairs, version intersections, warning suppression and replayable recognition examples.
---

# opentp overlap

Two events overlap when a single hit can be recognized by both on the same target. Use `overlap` to investigate the evidence. Use [validate](/cli/validate#overlapping-events) to enforce a warning policy or [diff](/cli/diff) to gate only new overlaps.

```sh
opentp overlap
opentp overlap --target web --current-only
opentp overlap --event auth::login_click --target web --json
```

## Scope

- `--event` accepts either side's key or an unambiguous alias. All other events remain candidates.
- `--target` selects one concrete target. By default every covered target participates.
- `--current-only` compares the resolved current versions on **both** sides. By default the command includes historical and deprecated versions. Versions of one key never form a pair with each other.

`--json` returns `keyPairs`, `versionPairs`, the number of candidate `comparisons` and `pairs`. Each key pair appears once. The relative paths in `files` follow the same order as `keys`. Its `relations` list includes every intersecting target and version combination. The positions in `versions`, `current`, `deprecated` and `validation` follow `keys` order. A `null` version is unversioned. `historicalOnly` on the pair means no relation in scope joins two current versions.

## Interpret an intersection

- `identical` means both predicates recognize exactly the same hits.
- `contains` names the `broader` key. It recognizes every hit that the narrower predicate recognizes.
- `overlaps` means both can recognize a shared hit and each can also recognize hits the other excludes.

For example, consider two events with the same fixed `event_name`. One lists `method` as an optional enum containing `email`, the other as an optional enum containing `partner`. A hit with only `event_name` belongs to both. Setting `method` to `null` has the same effect. Requiring `method` on both and keeping those allowed sets disjoint separates the events. Choosing a discriminator is a plan design decision. This command never edits files.

## Replay the example

The example uses a deterministic shared value for each necessary restriction. It omits a field whenever both sides permit absence. This proves recognition. Validation can still require free fields or additional checks. Review `validation`, `recognitionOnly` and `advice` before using it as a valid sample. The two `missingRequired` lists identify required fields omitted from the example in key order. Run `match` to see all issue codes and skipped checks.

For a pair on `web` with a replayable example, pipe the first example into [match](/cli/match). The command may exit `1` because the example deliberately triggers ambiguity.

```sh
opentp overlap --target web --json |
  jq -ce 'first(.pairs[].relations[] | select(.replayable) | .example)' |
  opentp match - --target web --json
```

If a necessary literal is marked as PII, the example is withheld. Redacted constraints omit their values. An oversized example is also unavailable for replay. Only share reports after reviewing plan metadata and literals.

## Warnings and exit codes

Explicit inspection includes pairs hidden by `ignore`, `checks.severity.overlap: off` or the September replacement rules. `suppressedBy`, `warningOwner` and `summarized` explain ordinary validation. November treats a replacement link as lifecycle metadata. It still compares the two event identities.

A completed investigation returns `0` even with many pairs or no pairs. Invalid input or a broken plan returns `2`. Use `opentp validate --fail-on overlap` for enforcement. The inspection never calls webhooks or fetches a Git dependency. As with `match`, a pinned application needs its local cache.
