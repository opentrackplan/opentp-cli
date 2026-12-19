// Read the actual adapter manifests with a strict YAML parser.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { parse } from "yaml";
import { options } from "../../action/index.mjs";
const read = (file) => readFileSync(new URL("../../" + file, import.meta.url), "utf8");
const doc = (file) => parse(read(file), { maxAliasCount: 0, uniqueKeys: true });
const { version } = JSON.parse(read("ui/package.json"));
const action = doc("action.yml");
assert.deepEqual(action.runs, { using: "node24", main: "action/index.mjs" });
const inputs = Object.entries(action.inputs);
assert.deepEqual(
  inputs.map(([key]) => key),
  ["version", "root", "mode", "base", "fail-on", "report"],
);
for (const field of [...Object.values(action.outputs), ...Object.values(action.inputs)])
  assert.equal(typeof field.description, "string");
const defaults = Object.fromEntries(inputs.map(([key, v]) => ["INPUT_" + key.toUpperCase(), v.default]));
assert.equal(defaults.INPUT_VERSION, version);
assert.deepEqual(
  options({ ...defaults, GITHUB_EVENT_NAME: "pull_request" }),
  options({ GITHUB_EVENT_NAME: "pull_request" }),
);
assert.deepEqual(Object.keys(action.outputs), [
  "version",
  "validation",
  "comparison",
  "base",
  "warnings",
  "breaking",
  "review",
  "new-pairs",
]);
const consumer = doc("examples/ci/github.yml");
assert.deepEqual(consumer.permissions, { contents: "read" });
assert.deepEqual(Object.keys(consumer.on), ["pull_request", "push"]);
const [checkout, use] = consumer.jobs.plan.steps;
assert.match(checkout.uses, /^actions\/checkout@[a-f0-9]{40}$/);
assert.deepEqual(checkout.with, {
  "fetch-depth": 0,
  "persist-credentials": false,
  ref: "${{ github.event.pull_request.head.sha || github.sha }}",
});
assert.deepEqual(use, { uses: "opentrackplan/opentp-cli@v" + version, with: { root: "tracking", version } });
const job = doc("examples/ci/gitlab/job.yml")["tracking-plan"];
assert.deepEqual(job.variables, { GIT_DEPTH: "0", OPENTP_VERSION: version });
assert.deepEqual(job.artifacts, { when: "always", expire_in: "3 days", paths: ["opentp-review/summary.md"] });
assert.deepEqual(job.script, ["sh ci/review-tracking-plan.sh tracking"]);
assert.deepEqual(
  job.rules.map((x) => x.if),
  [
    '$CI_PIPELINE_SOURCE == "merge_request_event"',
    '$CI_PIPELINE_SOURCE == "push" && $CI_COMMIT_BRANCH == $CI_DEFAULT_BRANCH',
  ],
);
console.log("Checked the action manifest and both consumer workflows.");
