---
title: Review tracking changes in CI
description: Validate one plan, compare a pull request with its merge base and fail on new overlaps or breaking changes.
sidebar:
  order: 4
---

# Review tracking changes in CI

One checkout hit can match two events after a seemingly small change. Try the [checkout example](https://opentp.dev/demo/) or run these checks inside a plan repository.

```sh
opentp validate --offline --json --locations
opentp diff --base "$base_sha" --fail-on breaking,new-overlap --json --locations
```

Choose a full, verified comparison commit for `base_sha`. Validation checks the complete working plan, including existing issues. The default severity for overlap is warning. The second command fails on confirmed breaking changes and newly intersecting payloads. An old pair can still acquire a new overlapping version. A review item on its own passes. A repository can require stricter [validation](/cli/validate).

## GitHub Actions

Copy this workflow into `.github/workflows/tracking.yml`. Replace `tracking` with the directory containing `opentp.yaml` or use `.`. The example runs validation on the default branch and both checks on pull requests. Give other plan roots their own jobs.

```yaml
name: Tracking plan
on:
  pull_request:
  push:
    branches: [main]
permissions:
  contents: read
jobs:
  plan:
    runs-on: ubuntu-26.04
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
        with:
          ref: ${{ github.event.pull_request.head.sha || github.sha }}
          fetch-depth: 0
          persist-credentials: false
      - uses: opentrackplan/opentp-cli@v0.18.0
        with:
          root: tracking
          version: '0.18.0'
```

The tag shows the matching release. In a protected workflow pin the action to the full reviewed CLI commit and keep the exact binary version. Use the upstream action from trusted workflow configuration. Avoid local actions from a proposed checkout, secrets and `pull_request_target`. Jobs only need read access. The action never posts a comment.

The action uses the [runner's Node.js 24 runtime](https://docs.github.com/en/actions/reference/workflows-and-actions/metadata-syntax) and its standard library. The standalone CLI runs as a native executable. Each job downloads one asset and `SHA256SUMS` from the matching GitHub release. The adapter verifies its checksum and version before using it. Checksums on the same release protect against a damaged transfer. Publisher trust still depends on the reviewed release. Supported runners are Linux x64, Windows x64, macOS arm64 and macOS x64.

| Input | Default | Behavior |
|---|---|---|
| `version` | `0.18.0` | Exact stable 0.18 patch, optionally prefixed by `v`. |
| `root` | `.` | One plan directory inside the checkout, without parent traversal or symbolic links. |
| `mode` | `auto` | Compare a pull request against its single merge base. A push or manual invocation only validates. `validate` explicitly validates only. `compare` requires `base`. `install` verifies the binary and adds its temporary directory to `GITHUB_PATH` for subsequent steps. |
| `base` | Empty | Full local commit ID for `compare` only. |
| `fail-on` | `breaking,new-overlap` | One or both comparison policies. |
| `report` | `summary` | Use `counts` to omit paths, identifiers and annotations. |

Outputs are `version`, `validation`, `comparison`, `base`, `warnings`, `breaking`, `review` and `new-pairs`. Read them with `if: always()` after assigning a step ID. Check states can be `passed`, `failed`, `skipped` or `unavailable`. Validation can also be `incomplete`. An absent count is unknown. A failing policy still sets the available counts. The new-pair count counts new event key pairs, while the policy also catches new intersections for existing keys.

The [job summary and annotations](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-commands) contain at most 20 detailed entries, 10 annotations and 32 KiB of Markdown. Only verified, tracked head files can receive line annotations. GitHub determines which lines appear in the pull request. Related event declarations identify the participants in an overlap. The changed constraint may be elsewhere. Run [diff](/cli/diff) and [overlap](/cli/overlap) locally to review actual values. Keep raw JSON, ordinary Markdown diffs and diagnostic logs private.

## GitLab CI

Use a trusted Linux x64 runner with Git, jq and OpenTP 0.18.0 on PATH outside the checkout. Provision the executable using the [pinned installer example](https://github.com/opentrackplan/opentp-cli/blob/v0.18.0/examples/ci/gitlab/install-linux.sh) with a new directory as its argument. It verifies the release checksum and banner. Keep the [review script](https://github.com/opentrackplan/opentp-cli/blob/v0.18.0/examples/ci/gitlab/review-tracking-plan.sh) at `ci/review-tracking-plan.sh`. Protect changes to CI scripts. A centrally managed, pinned template is another option.

```yaml
tracking-plan:
  stage: test
  variables:
    GIT_DEPTH: "0"
    OPENTP_VERSION: "0.18.0"
  rules:
    - if: '$CI_PIPELINE_SOURCE == "merge_request_event"'
    - if: '$CI_PIPELINE_SOURCE == "push" && $CI_COMMIT_BRANCH == $CI_DEFAULT_BRANCH'
  script:
    - sh ci/review-tracking-plan.sh tracking
  artifacts:
    when: always
    expire_in: 3 days
    paths: [opentp-review/summary.md]
```

The wrapper uses the [detached merge request's diff base](https://docs.gitlab.com/ci/variables/predefined_variables/) and checks the local head and ancestry. It rejects merged-result and merge-train pipelines because those check out synthetic commits. Use a detached pipeline for this recipe. The script keeps CLI output in a temporary directory, prints counts and saves only the short summary. Use a fresh checkout with no existing `opentp-review` directory.

## When a check cannot run

| Symptom | Next step |
|---|---|
| Shallow history, wrong head, missing or multiple merge bases | Fetch complete history and check out the exact proposed head. Confirm both commits and the result of `git merge-base --all`. |
| First plan or moved root | Review a temporary `mode: validate` change explicitly. Reinstate comparison once the base contains the plan at the same path. |
| Incompatible CLI range | Check both sides. Use a separate [compatibility change](/cli/compatibility) before switching the CI pin. |
| `plan:` dependency, missing offline cache or skipped checks | Check the actual plan repository. Run required remote checks only in a separate trusted environment. An incomplete validation fails. |
| Missing annotation | Inspect the summary. A deleted file, unknown line or unsafe path can only be reviewed locally. |
| Time or size limit | Review a smaller plan root or investigate locally. The action stops after 90 seconds per CLI operation or 32 MiB of JSON. |

Exit `0` means the selected checks passed, `1` means validation, completeness or a comparison policy failed, and `2` means a setup, acquisition or comparison error. No missing comparison becomes a successful review.
