---
title: opentp diff
description: Compare two tracking plans and review changed payloads, generated APIs and new event overlaps.
---

# opentp diff

Review how a change affects the tracking plan before merging it. With no arguments the command compares the plan in the local `HEAD` commit with the current files, including staged, unstaged, untracked and deleted files.

```sh
opentp diff
opentp diff --base main --format markdown
opentp diff --base v1.2.0 --json
opentp diff --base-dir ../old-plan --root ./new-plan
```

## Choose a baseline

- `--root` names the working plan directory containing `opentp.yaml` or `opentp.yml`.
- `--base <ref>` selects the exact local commit, branch or tag. The report includes the resolved commit ID. There is no implicit merge base. For a nested plan the same relative directory must exist at that revision. Make the desired commit available in your CI checkout before running `diff`.
- `--base-dir <dir>` selects another local plan directory. This works without Git. Supply only one baseline option.
- Both sides use their own settings and their own `opentp` version. The command accepts plan repositories only and rejects a shared `--cli-config` override. The two sides can use different supported specification versions.

Git runs locally to read committed trees and blobs. No checkout, filters, hooks, remote fetches or generator runs are needed. Git input requires a regular UTF-8 tree without links or submodules under the selected root. The limits are 32 MiB for the tree listing, 8 MiB per YAML file and 128 MiB of YAML in total. Invalid or incomplete inputs, including incompatible CLI ranges, stop the comparison. Fix the indicated side first.

When upgrading from 0.17, review the [CLI range](/cli/compatibility) in a separate change. Use that commit as the baseline. A pin ending at `<0.18` excludes this binary.

## Source locations

Use `opentp diff --base "$base_sha" --json --locations` for [CI](/cli/ci). Existing `beforeSource` and `afterSource` declarations stay unchanged. Optional `beforeLocation` and `afterLocation` describe the corresponding side. A deletion can have only a base location. For each new overlap, `locations` follows `keys` order and refers to the related head-side event definitions. An entry can be null when unknown. Inspect the change itself to identify the cause. See [position conventions](/cli/validate#source-locations).

## Read the report

The CLI joins events by canonical key. For unmatched keys it can follow a unique alias on the new event. A replacement link alone never proves a rename. The comparison resolves common fields, selectors, references, version pointers, named types and legacy dictionaries before comparing each concrete target and actual payload version.

| Change | Interpretation |
|---|---|
| Add an unused field to the catalog | A declaration with zero affected payloads |
| Add an unused December type | A declaration change in CI, with no affected payloads |
| Add a required property to a shared object | A breaking change pointing to the type file with the affected targets and versions |
| Add one common required field | A breaking change grouped by the original declaration, with every affected version |
| Narrow the allowed set, remove a version or change a field type | A breaking change for the affected contracts |
| Widen an enum or a legacy dictionary | Review historical recognition and inspect new intersections |
| Change a pattern or a custom check | Review the new rule. General equivalence is undecided |
| Change a generated parameter name or an existing tracker path | An API or destination break can occur even if identical hits still match |
| Change a resolved taxonomy field | A documentation change, including values extracted from a new path |

Text and Markdown group related rows and show a sample for large changes. Use `--json` for the complete `changes[].affected` list and structured `beforeSource` and `afterSource` locations. The `segments` array preserves literal field names and version IDs. `effects` identifies what changed, such as producer constraints, historical recognition, destination or generated API. The report can contain plan values. Review it before sharing.

## Shared type changes

Changing a named type can affect several events, including uses through arrays and other types. Inspect `impactCount` and the affected target/version list. A newly required product property can break producers without changing event recognition. A smaller top-level currency domain can affect both. A different generated type name can change application code even with the same wire values.

For `items[].price` the member path uses `["items", {"each": true}, "price"]`. An actual [hit](/cli/match) has a numeric index instead. A property named `unit.price` is one segment. Automation should keep the array intact.

## CI policies

By default a completed comparison returns `0`. Choose which changes fail CI with `--fail-on`. Repeat the flag or separate the policies with commas.

```sh
opentp diff --base origin/main --fail-on breaking,new-overlap --json > plan-diff.json
```

- `breaking` fails for a confirmed incompatible change. A review item on its own does not fail this policy.
- `new-overlap` fails for a new combination of two keys, a concrete target and two actual versions. It also fails when a previously historical intersection becomes current on both sides. Suppression and warning summaries do not hide these relations.
- A wider or narrower intersection of the same version pair appears under `changedIntersections`. It does not by itself trigger `new-overlap`. An alias-preserving rename or a changed warning setting alone creates no new relation.

For example, widening an inherited `method` enum to allow `partner` in both `v1` and `v2` can introduce **one** new event pair and **two** new version pairs. Run [opentp overlap](/cli/overlap) on the working plan to see both examples. [opentp match](/cli/match) can replay the hit.

Exit `1` preserves the complete report with `failedPolicies`. Exit `2` indicates bad options or an unavailable comparison. Diagnostics and warnings go to stderr. `--format text` is the default, `--format json` is equivalent to `--json` and `--format markdown` produces a local report suitable for review. The command never posts it.
