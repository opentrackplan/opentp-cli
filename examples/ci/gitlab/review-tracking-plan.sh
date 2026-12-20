#!/bin/sh
# Use a runner with a trusted, pinned OpenTP on PATH, Git and jq.
set -eu
umask 077
export LC_ALL=C
workspace=$(pwd -P)
mkdir opentp-review || exit 2
summary="$workspace/opentp-review/summary.md"
printf '# OpenTP review\n\n' >"$summary"
note() { printf '%s\n\n' "$1" | tee -a "$summary"; }
fail() { note "$1"; exit 2; }
tmp=$(mktemp -d /tmp/opentp-gitlab.XXXXXXXX) || fail 'Runner temp directory unavailable.'
trap 'rm -rf -- "$tmp"' EXIT
trap 'exit 2' HUP INT TERM
binary=$(command -v opentp) || fail 'Install the pinned OpenTP executable on the runner.'
case "$binary" in /*) ;; *) fail 'Use an absolute trusted OpenTP installation.' ;; esac
binary=$(realpath "$binary") || fail 'OpenTP is unavailable.'
case "$binary" in "$workspace"/*) fail 'Install OpenTP outside the checkout.' ;; esac
PATH=/usr/bin:/bin:/usr/local/bin
export PATH
version=0.18.0
[ "${OPENTP_VERSION:-}" = "$version" ] || fail 'Check the exact runner version.'
local_run() (
  ulimit -f 65536
  ulimit -t 90
  if command -v timeout >/dev/null 2>&1; then set -- timeout -k 5 90 "$@"; fi
  env -i PATH="$PATH" HOME="$tmp" TMPDIR="$tmp" OPENTP_CACHE_DIR="$tmp/cache" \
    GIT_ALLOW_PROTOCOL="" GIT_NO_LAZY_FETCH=1 GIT_CONFIG_NOSYSTEM=1 \
    GIT_OPTIONAL_LOCKS=0 GIT_TERMINAL_PROMPT=0 LC_ALL=C \
    "$@" 2>"$tmp/stderr"
)
local_git() { local_run git --no-replace-objects -c core.fsmonitor=false "$@"; }
oid() {
  case "$1" in ''|*[!0-9a-f]*) return 1 ;; esac
  [ "${#1}" = 40 ] || [ "${#1}" = 64 ]
}
local_run "$binary" --version >"$tmp/banner" || fail 'The CLI did not start.'
[ "$(head -n 1 "$tmp/banner")" = "opentp v$version (spec 2026-12)" ] || fail 'OpenTP version mismatch.'
root=${1:-.}
case "/$root/" in //*|*/../*|*/.git/*) fail 'Select one plan inside the checkout.' ;; esac
plan=$(realpath "$workspace/$root") || fail 'Plan root missing.'
[ -d "$plan" ] || fail 'Select an existing plan directory.'
case "$plan" in "$workspace"|"$workspace"/*) ;; *) fail 'Plan outside checkout.' ;; esac
[ "$root" = . ] || [ "$plan" = "$workspace/$root" ] || fail 'Plan paths must not use symbolic links.'
base=
case "${CI_PIPELINE_SOURCE:-}" in
  push) ;;
  merge_request_event)
    [ "${CI_MERGE_REQUEST_EVENT_TYPE:-}" = detached ] || fail 'Use a detached merge request pipeline.'
    base=${CI_MERGE_REQUEST_DIFF_BASE_SHA:-}
    head=${CI_COMMIT_SHA:-}
    oid "$base" && oid "$head" || fail 'Full head and diff base commits are required.'
    [ "$(local_git rev-parse --is-shallow-repository)" = false ] || fail 'Check out full Git history.'
    [ "$(local_git rev-parse --verify HEAD)" = "$head" ] || fail 'Check out the merge request head.'
    [ "$(local_git rev-parse --verify "$base^{commit}")" = "$base" ] || fail 'Diff base unavailable.'
    local_git merge-base --is-ancestor "$base" HEAD || fail 'Diff base is outside this history.'
    note "Base $base"
    ;;
  *) fail 'Use a push or detached merge request pipeline.' ;;
esac
summarize() {
  text=$(jq -er --arg stage "$1" '
    def qty($label): "\(.) \($label)\(if .==1 then "" else "s" end)";
    if $stage=="validation" then
      "Validation · " + ([
        (.events|qty("event")), (.errors|length|qty("error")),
        (.warnings|length|qty("warning")), (.skippedChecks|length|qty("skipped check"))
      ]|join(", "))
    else
      ([.newOverlaps[]|select(.reason=="newlyCurrent")]|length) as $promoted |
      ([.changes[]|select(.category=="declaration")]|length) as $declarations |
      .summary | "Comparison · " + ([
        (.breaking|qty("breaking change")), (.review|qty("review item")),
        (if $declarations>0 then $declarations|qty("declaration change") else empty end),
        (.newKeyPairs|qty("new key pair")), (.newVersionPairs|qty("new version pair"))
      ]|join(", ")) +
      (if $promoted==0 then ""
       elif $promoted==1 then ". 1 overlap now affects both current versions."
       else ". \($promoted) overlaps now affect both current versions." end)
    end
  ' "$tmp/report") || fail 'Could not summarize the report.'
  note "$text"
}
run_report() {
  rc=0
  local_run "$binary" "$@" >"$tmp/report" || rc=$?
  case "$rc" in 0|1) ;; *) fail 'Check unavailable. Verify both plan roots, CLI pins and local dependencies.' ;; esac
  [ "$(wc -c <"$tmp/report")" -le 33554432 ] || fail 'Report too large.'
}
run_report validate --root "$plan" --offline --json --locations
jq -es --argjson rc "$rc" '
  def count: type=="number" and .>=0 and .==floor;
  length==1 and (.[0] | (.events|count) and
    ([.errors,.warnings,.skippedChecks]|all(type=="array")) and
    (.complete==(.skippedChecks==[])) and (.localValid==(.errors==[])) and
    (.success==(.localValid and .complete)) and (.success==($rc==0)))
' "$tmp/report" >/dev/null 2>&1 || fail 'Invalid validation report.'
summarize validation
if [ "$rc" = 1 ]; then note 'Validation failed or incomplete. Comparison skipped.'; exit 1; fi
if [ -z "$base" ]; then note 'Validation passed. Push validation only.'; exit 0; fi
run_report diff --root "$plan" --base "$base" --json --locations --fail-on breaking,new-overlap
jq -es --arg sha "$base" --argjson rc "$rc" '
  def count: type=="number" and .>=0 and .==floor;
  length==1 and (.[0] | .base.commit==$sha and
    ([.changes,.newOverlaps,.failedPolicies]|all(type=="array")) and
    ([.summary.breaking,.summary.review,.summary.newKeyPairs,.summary.newVersionPairs]|all(count)) and
    .summary.changes==(.changes|length) and
    .summary.breaking==([.changes[]|select(.category=="breaking")]|length) and
    .summary.review==([.changes[]|select(.category=="review")]|length) and
    .summary.documentation==([.changes[]|select(.category=="documentation")]|length) and
    all(.changes[]; .category as $c | ["breaking","review","documentation","declaration","compatible"] | index($c)!=null) and
    .summary.newVersionPairs==(.newOverlaps|length) and
    .summary.newKeyPairs<=.summary.newVersionPairs and
    .failedPolicies==([if .summary.breaking>0 then "breaking" else empty end,
                        if .summary.newVersionPairs>0 then "new-overlap" else empty end]) and
    ((.failedPolicies==[])==($rc==0)))
' "$tmp/report" >/dev/null 2>&1 || fail 'Invalid comparison report.'
summarize comparison
if [ "$rc" = 1 ]; then note 'Changes requested.'; exit 1; fi
note 'Required checks passed.'
