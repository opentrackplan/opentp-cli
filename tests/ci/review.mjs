// Real CLI executions and disposable Git histories. Only release downloads
// are replaced, at the HTTP boundary and with the supplied candidate bytes.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import {
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
  chmodSync,
  realpathSync,
  symlinkSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve, delimiter } from "node:path";
import { pathToFileURL } from "node:url";
import { options, publish, review } from "../../action/index.mjs";
import { asset, acquire, digest, environment, execute } from "../../action/runtime.mjs";
import { render, comparison, validation } from "../../action/report.mjs";
import { within } from "../../action/repository.mjs";
import { write } from "../compat/service.mjs";

const binary = resolve(process.argv[2]);
const bytes = readFileSync(binary);
const file = asset();
const hash = createHash("sha256").update(bytes).digest("hex");
const download = async (url, options) => {
  assert.equal(options.redirect, "manual");
  assert.equal(url.origin, "https://github.com");
  assert.ok(url.pathname.startsWith("/opentrackplan/opentp-cli/releases/download/v0.18.0/"));
  return new Response(url.pathname.endsWith("/SHA256SUMS") ? hash + "  " + file + "\n" : bytes);
};
const temp = realpathSync(mkdtempSync(join(tmpdir(), "OpenTP CI ")));
const workspace = join(temp, "review checkout");
const runner = join(temp, "runner");
const event = join(temp, "request.json");
const tools = join(temp, "tools");
const wrapper = resolve("examples/ci/gitlab/review-tracking-plan.sh");
const plan = join(workspace, "tracking");
const gitEnv = {
  ...environment(temp).env,
  GIT_ALLOW_PROTOCOL: "file",
  GIT_AUTHOR_NAME: "Review",
  GIT_AUTHOR_EMAIL: "ci@example.org",
  GIT_COMMITTER_NAME: "Review",
  GIT_COMMITTER_EMAIL: "ci@example.org",
};
const git = (...args) =>
  execFileSync("git", args, {
    cwd: workspace,
    env: gitEnv,
    encoding: "utf8",
    stdio: ["pipe", "pipe", "pipe"],
    input: "",
  }).trim();
const commit = (message) => {
  git("add", "--", "tracking");
  git("commit", "-qm", message);
  return git("rev-parse", "HEAD");
};
const input = {
  GITHUB_WORKSPACE: workspace,
  RUNNER_TEMP: runner,
  GITHUB_EVENT_NAME: "pull_request",
  GITHUB_EVENT_PATH: event,
  GITHUB_PATH: join(temp, "path"),
  GITHUB_STEP_SUMMARY: join(temp, "summary"),
  GITHUB_OUTPUT: join(temp, "outputs"),
  INPUT_ROOT: "tracking",
  INPUT_MODE: "auto",
  "INPUT_FAIL-ON": "breaking,new-overlap",
  INPUT_REPORT: "summary",
  INPUT_VERSION: "0.18.0",
};
const secret = "PRIVATE_HIT_Z304";
const payment = (values) => ({
  opentp: "2026-11",
  event: {
    key: "cart::pay",
    payload: {
      schema: {
        action: { value: secret },
        kind: values ? { enum: values, required: true } : { required: true },
      },
    },
  },
});
function pr(head, base) {
  writeFileSync(
    event,
    JSON.stringify({ pull_request: { head: { sha: head, repo: { fork: true } }, base: { sha: base } } }),
  );
}
async function check(expected, overrides = {}, request = download) {
  const env = { ...input, ...overrides };
  const result = await review(env, request);
  assert.equal(result.code, expected, JSON.stringify(result));
  assert.ok(!JSON.stringify(result).includes(secret));
  assert.ok(!JSON.stringify(result).includes("PRIVATE_"));
  return result;
}
const linux = process.platform === "linux";
function lab(expected, head, base, extra = {}) {
  if (process.platform === "win32") return;
  const env = {
    PATH: tools + delimiter + process.env.PATH,
    OPENTP_VERSION: "0.18.0",
    CI_COMMIT_SHA: head,
    CI_MERGE_REQUEST_DIFF_BASE_SHA: base,
    CI_MERGE_REQUEST_EVENT_TYPE: "detached",
    CI_PIPELINE_SOURCE: "merge_request_event",
    ...extra,
  };
  rmSync(join(workspace, "opentp-review"), { recursive: true, force: true });
  const result = spawnSync("sh", [wrapper, "tracking"], {
    cwd: workspace,
    env,
    encoding: "utf8",
    timeout: 30000,
  });
  assert.equal(result.status, expected, JSON.stringify(result));
  const summary = readFileSync(join(workspace, "opentp-review/summary.md"), "utf8");
  assert.ok(![summary, result.stdout, result.stderr].join("").includes(secret));
  assert.equal(result.stdout, summary.replace("# OpenTP review\n\n", ""));
  assert.deepEqual(readdirSync(join(workspace, "opentp-review")), ["summary.md"]);
  return summary;
}
try {
  for (const path of [workspace, runner, tools]) mkdirSync(path);
  const local = join(tools, process.platform === "win32" ? "opentp.exe" : "opentp");
  copyFileSync(binary, local);
  chmodSync(local, 0o700);
  for (const [os, cpu, name] of [
    ["darwin", "x64", "opentp-mac-intel"],
    ["darwin", "arm64", "opentp-mac"],
    ["linux", "x64", "opentp-linux"],
    ["win32", "x64", "opentp.exe"],
  ]) {
    assert.equal(asset(os, cpu), name);
    assert.equal(digest(hash + "  " + name + "\r\n", name), hash);
  }
  assert.throws(() => asset("linux", "arm64"));
  for (const invalid of [
    "",
    "bad",
    hash + "  " + file + "\n" + hash + "  " + file,
    hash + "  other",
    hash + "  ../" + file,
    hash + " *" + file + ".other",
  ])
    assert.throws(() => digest(invalid, file));
  for (const value of ["", "latest", "v0.16.1", "0.18", "0.18.0-dev", "0.18.99/foo", "0.18.01", "*"])
    assert.throws(() => options({ ...input, INPUT_VERSION: value }));
  for (const override of [
    { INPUT_MODE: "compare" },
    { INPUT_MODE: "untrusted" },
    { INPUT_BASE: "HEAD" },
    { INPUT_REPORT: "raw" },
    { "INPUT_FAIL-ON": "" },
    { "INPUT_FAIL-ON": "breaking," },
    { "INPUT_FAIL-ON": "breaking,unknown" },
    { GITHUB_EVENT_NAME: "pull_request_target" },
  ])
    assert.throws(() => options({ ...input, ...override }));
  for (const path of ["../", "/absolute", "C:\\bad", "missing", "..", ".git", "a\nb"])
    assert.equal(within(workspace, path, true), undefined);
  if (process.platform !== "win32") {
    symlinkSync(runner, join(workspace, "link"));
    assert.equal(within(workspace, "link", true), undefined);
  }
  const checkDir = join(temp, "bytes");
  mkdirSync(checkDir);
  for (const request of [
    async () => new Response(null, { status: 404 }),
    async () => new Response(null, { status: 302, headers: { location: "https://example.org/file" } }),
    async () => new Response(Buffer.alloc(16385)),
    async () => new Response(hash + "  " + file + "\n"),
    async () => {
      throw new Error(secret);
    },
  ]) {
    await assert.rejects(acquire("0.18.0", checkDir, request));
    assert.deepEqual(readdirSync(checkDir), []);
    await check(2, {}, request);
  }
  writeFileSync(join(checkDir, process.platform === "win32" ? "opentp.exe" : "opentp"), "stale");
  await assert.rejects(acquire("0.18.0", checkDir, download));
  const isolated = environment(temp).env;
  assert.equal(isolated.GITHUB_OUTPUT, undefined);
  assert.equal(isolated.OPENTP_WEBHOOK_ENV, undefined);
  await assert.rejects(
    execute(process.execPath, ["-e", "setTimeout(()=>{},5000)"], { cwd: temp, env: isolated, timeout: 10 }),
    /timed out/,
  );
  await assert.rejects(
    execute(process.execPath, ["-e", "console.log('too large')"], { cwd: temp, env: isolated, limit: 2 }),
    /size limit/,
  );
  for (const result of [
    { code: 0, stdout: "{" },
    { code: 1, stdout: "{}" },
    {
      code: 0,
      stdout: JSON.stringify({
        events: 0,
        success: false,
        errors: [],
        warnings: [],
        skippedChecks: [],
        localValid: true,
        complete: true,
      }),
    },
    { code: 2, stdout: "{}" },
  ]) {
    assert.throws(() => validation(result));
    assert.throws(() => comparison(result, "a", []));
  }
  const declarationOnly = {
    base: {commit: "a"},
    changes: [{category: "declaration"}],
    summary: {changes: 1, breaking: 0, review: 0, documentation: 0, changedIntersections: 0,
      newKeyPairs: 0, newVersionPairs: 0},
    newOverlaps: [], failedPolicies: [], changedIntersections: [],
  };
  const parseChange = () => comparison({code: 0, stdout: JSON.stringify(declarationOnly)}, "a", ["breaking"]);
  assert.deepEqual(parseChange(), declarationOnly);
  for (const category of ["other", "breaking", "review", null, 2]) {
    declarationOnly.changes[0].category = category;
    assert.throws(parseChange);
  }
  const fake = {
    errors: [],
    events: 1,
    skippedChecks: [],
    complete: true,
    warnings: Array.from({ length: 123 }, (_, i) => ({
      severity: "warning",
      message: secret,
      code: "::error",
      location: { file: "bad", line: i + 1 },
    })),
  };
  const rendered = await render(
    { outputs: { validation: "passed", comparison: "skipped", warnings: 123 }, validation: fake, code: 0 },
    { checked: async (loc) => ({ path: "x%:,<html>```@all\r\n", line: loc.line }) },
  );
  assert.equal(rendered.annotations.length, 10);
  assert.ok(
    rendered.annotations.every((s) => s.includes("%25%3A%2C") && s.includes("%0D%0A") && !/[\r\n]/.test(s)),
  );
  assert.match(rendered.summary, /103 further/);
  assert.match(rendered.summary, /1 event · 0 errors · 123 warnings · 0 skipped checks/);
  const related = {
    keys: ["checkout::express", "checkout::pay"],
    locations: [
      { file: "express.yaml", line: 4 },
      { file: "pay.yaml", line: 7 },
    ],
  };
  const shared = await render(
    {
      code: 1,
      outputs: {
        validation: "passed",
        comparison: "failed",
        warnings: 123,
        breaking: 0,
        review: 1,
        "new-pairs": 1,
      },
      validation: fake,
      diff: { newOverlaps: [related, related], changes: [{ category: "review" }] },
    },
    { checked: async (loc) => ({ path: loc.file, line: loc.line }) },
  );
  // A pair can be new in two versions. It belongs on one line even when
  // unrelated warnings would otherwise crowd it out of the report.
  assert.match(shared.summary, /1 review item · 1 new key pair · 2 new version pairs/);
  assert.match(shared.summary, /checkout::express.*checkout::pay.*express\.yaml#L4.*pay\.yaml#L7/);
  assert.equal(shared.summary.match(/checkout::pay/g).length, 1);
  assert.equal(shared.annotations.length, 10);
  assert.ok(shared.annotations[0].includes("file=express.yaml,line=4"));
  assert.ok(shared.annotations[1].includes("file=pay.yaml,line=7"));
  assert.match(shared.summary, /105 further/);
  assert.ok(!rendered.summary.includes(secret) && !rendered.summary.includes("@all"));
  git("init", "-q");
  git("config", "core.autocrlf", "false");
  write(plan, "opentp.yaml", {
    opentp: "2026-11",
    info: { title: "Review", version: "1" },
    spec: {
      paths: { events: { root: "/events", template: "{area}/{action}.yaml" } },
      events: {
        taxonomy: { area: { type: "string", title: "Area" }, action: { type: "string", title: "Action" } },
        payload: {
          targets: { all: ["web"] },
          schema: { action: { type: "string" }, kind: { type: "string" } },
        },
      },
    },
  });
  const path = "events/cart/pay.yaml";
  write(plan, path, payment(["normal"]));
  write(plan, "events/cart/express.yaml", {
    opentp: "2026-11",
    event: {
      key: "cart::express",
      payload: { schema: { action: { value: secret }, kind: { value: "express" } } },
    },
  });
  const base = commit("Base");
  const noPlan = git("commit-tree", git("mktree"), "-m", "Before tracking");
  const tree = git("rev-parse", "HEAD^{tree}");
  const first = git("commit-tree", tree, "-p", noPlan, "-m", "Add plan");
  const moved = git("commit-tree", git("rev-parse", "HEAD:tracking"), "-p", noPlan, "-m", "Previous root");
  write(plan, "opentp.cli.yaml", "opentp: 2026-11\n");
  const target = commit("Advance target");
  git("checkout", "-q", "--detach", base);
  write(plan, path, payment());
  const proposed = commit("Widen");
  pr(proposed, target);
  await check(2, { INPUT_MODE: "compare", INPUT_BASE: noPlan });
  await check(2, { INPUT_MODE: "compare", INPUT_BASE: moved });
  const left = git("commit-tree", tree, "-p", base, "-m", "Left");
  const right = git("commit-tree", tree, "-p", base, "-m", "Right");
  const one = git("commit-tree", tree, "-p", left, "-p", right, "-m", "First merge");
  const two = git("commit-tree", tree, "-p", right, "-p", left, "-m", "Second merge");
  git("checkout", "-q", "--detach", one);
  pr(one, two);
  await check(2);
  git("checkout", "-q", "--detach", first);
  pr(first, noPlan);
  await check(2);
  await check(0, { INPUT_MODE: "validate" });
  git("checkout", "-q", "--detach", proposed);
  pr(proposed, target);
  const bad = await check(1);
  assert.equal(bad.outputs.base, base);
  assert.equal(bad.outputs.validation, "passed");
  assert.equal(bad.outputs.comparison, "failed");
  assert.equal(bad.outputs["new-pairs"], 1);
  assert.ok(bad.annotations.some((s) => s.includes("file=tracking/events/cart/pay.yaml,line=1")));
  assert.ok(bad.summary.includes("cart::express") && bad.summary.includes("cart::pay"));
  assert.match(bad.summary, /1 warning · 0 skipped checks/);
  assert.match(bad.summary, /1 new key pair · 1 new version pair\b/);
  assert.equal(bad.summary.match(/cart::pay/g).length, 1);
  assert.ok(bad.annotations.some((s) => s.includes("file=tracking/events/cart/express.yaml,line=1")));
  const logs = [];
  publish(bad, input, (s) => logs.push(s));
  assert.ok(readFileSync(input.GITHUB_OUTPUT, "utf8").includes("new-pairs=1"));
  assert.equal(readFileSync(input.GITHUB_STEP_SUMMARY, "utf8"), bad.summary);
  assert.equal(logs.length, bad.annotations.length + 1);
  const counts = await check(1, { INPUT_REPORT: "counts" });
  assert.equal(counts.annotations.length, 0);
  assert.doesNotMatch(counts.summary, /cart|\.yaml|tracking\//);
  assert.ok(!existsSync(input.GITHUB_PATH));
  await check(0, { "INPUT_FAIL-ON": "breaking" });
  await check(0, { INPUT_MODE: "validate" });
  await check(0, { GITHUB_EVENT_NAME: "push" });
  await check(0, { INPUT_MODE: "compare", INPUT_BASE: proposed });
  await check(2, { INPUT_MODE: "compare", INPUT_BASE: "HEAD" });
  await check(2, { INPUT_ROOT: "../tracking" });
  const labProposed = lab(1, proposed, base);
  if (process.platform !== "win32") {
    assert.match(labProposed, /2 events, 0 errors, 1 warning, 0 skipped checks/);
    assert.match(labProposed, /1 new key pair, 1 new version pair\b/);
  }
  lab(0, proposed, base, { CI_PIPELINE_SOURCE: "push" });
  lab(2, proposed, base, { CI_MERGE_REQUEST_EVENT_TYPE: "merged_result" });
  lab(2, proposed, "");
  lab(2, proposed, target);
  pr(base, target);
  await check(2);
  pr(proposed, "f".repeat(40));
  await check(2);
  // A pair that already overlaps in history can still break the current plan.
  const history = payment();
  history.event.payload = {
    current: "v2",
    v1: payment().event.payload,
    v2: { ...payment(["normal"]).event.payload, meta: { changes: "Narrow the current kind" } },
  };
  write(plan, path, history);
  const old = commit("Keep an old overlap");
  pr(old, old);
  const unchanged = await check(0);
  assert.equal(unchanged.outputs["new-pairs"], 0);
  lab(0, old, old);
  history.event.payload.current = "v1";
  write(plan, path, history);
  const now = commit("Reactivate the old overlap");
  pr(now, old);
  const promoted = await check(1, { "INPUT_FAIL-ON": "new-overlap" });
  assert.equal(promoted.outputs["new-pairs"], 0);
  assert.equal(promoted.outputs.comparison, "failed");
  assert.match(promoted.summary, /0 new key pairs · 1 new version pair\b/);
  assert.match(promoted.summary, /Overlap now affects both current versions/);
  const labCurrent = lab(1, now, old);
  if (process.platform !== "win32") assert.match(labCurrent, /1 overlap now affects both current versions/);
  git("checkout", "-q", "--detach", proposed);
  const shallow = join(temp, "shallow");
  git("clone", "-q", "--depth=1", pathToFileURL(workspace).href, shallow);
  pr(proposed, base);
  assert.match((await check(2, { GITHUB_WORKSPACE: shallow })).summary, /shallow/);
  assert.match((await check(2, { GITHUB_WORKSPACE: plan, INPUT_ROOT: "." })).summary, /workspace root/);
  write(plan, path, payment(["normal", "gift"]));
  const fixed = commit("Fix");
  pr(fixed, target);
  const pass = await check(0);
  assert.equal(pass.outputs.review, 1);
  assert.equal(pass.outputs["new-pairs"], 0);
  assert.equal(pass.outputs.base, base);
  lab(0, fixed, base);
  const breaking = await check(1, { INPUT_MODE: "compare", INPUT_BASE: proposed });
  assert.ok(breaking.outputs.breaking >= 1);
  lab(1, fixed, proposed);
  write(plan, "opentp.cli.yaml", "opentp: 2026-11\ncli: '<0.17'\n");
  await check(2);
  lab(2, fixed, base);
  write(plan, "opentp.cli.yaml", "opentp: 2026-11\n");
  write(plan, path, "invalid: true");
  const invalid = await check(1);
  assert.equal(invalid.outputs.validation, "failed");
  assert.equal(invalid.outputs.comparison, "skipped");
  assert.ok(!Object.hasOwn(invalid.outputs, "breaking"));
  lab(1, fixed, base);
  write(plan, path, payment());
  write(plan, "opentp.cli.yaml", "opentp: 2026-11\nchecks: {severity: {overlap: error}}\n");
  const strict = await check(1, { INPUT_MODE: "validate" });
  assert.equal(strict.outputs.validation, "failed");
  write(
    plan,
    "opentp.cli.yaml",
    "opentp: 2026-11\nchecks: {bindings: {proof: {webhook: {url: 'https://example.invalid/PRIVATE_proof'}}}}\n",
  );
  const hook = payment();
  hook.event.payload.schema.action.checks = { proof: true };
  write(plan, path, hook);
  const skipped = await check(1);
  assert.equal(skipped.outputs.validation, "incomplete");
  assert.equal(skipped.outputs.comparison, "skipped");
  lab(1, fixed, base);
  write(plan, "opentp.cli.yaml", "opentp: 2026-11\n");
  write(plan, path, payment(["normal"]));
  rmSync(join(plan, "events/cart/express.yaml"));
  const deletion = commit("Remove an event");
  pr(deletion, base);
  const removed = await check(1);
  assert.ok(removed.outputs.breaking > 0);
  assert.doesNotMatch(removed.annotations.join(""), /express\.yaml/);
  lab(1, deletion, base);
  rmSync(join(plan, path));
  const empty = await check(0, { GITHUB_EVENT_NAME: "push" });
  assert.match(empty.summary, /0 events/);
  assert.deepEqual(readdirSync(runner), []);

  // Use real Git blobs for nested types. An unused declaration does not
  // affect existing callers, while a new required child must reach the PR.
  rmSync(plan, { recursive: true, force: true });
  cpSync(resolve("tests/data/december/orchard"), plan, { recursive: true });
  const orchard = commit("Typed shopping plan");
  write(plan, "types/Extra.yaml", { opentp: "2026-12", type: "string", enum: [secret] });
  const unused = commit("Add an unused type");
  pr(unused, orchard);
  const declaration = await check(0);
  assert.equal(declaration.outputs.comparison, "passed");
  assert.equal(declaration.outputs.breaking, 0);
  assert.match(declaration.summary, /1 declaration change\b/);
  if (process.platform !== "win32") assert.match(lab(0, unused, orchard), /1 declaration change\b/);
  const product = join(plan, "types/Product.yaml");
  writeFileSync(product, readFileSync(product, "utf8") + "  sku: {type: string, required: true}\n");
  const requiresSku = commit("Require the stock code on every purchased item");
  pr(requiresSku, unused);
  const typed = await check(1);
  assert.equal(typed.outputs.validation, "passed");
  assert.equal(typed.outputs.comparison, "failed");
  assert.equal(typed.outputs.breaking, 1);
  assert.ok(typed.annotations.some(s => s.includes("file=tracking/types/Product.yaml,line=8")), typed.annotations);
  lab(1, requiresSku, unused);
  const mismatch = await check(2, { INPUT_MODE: "install", INPUT_VERSION: "0.18.1" }, async (url, params) =>
    download(new URL(url.href.replace("v0.18.1", "v0.18.0")), params),
  );
  assert.match(mismatch.summary, /version mismatch/);
  assert.equal(existsSync(input.GITHUB_PATH), false);
  const installed = await check(0, { INPUT_MODE: "install" });
  assert.equal(installed.outputs.validation, "skipped");
  assert.ok(readFileSync(input.GITHUB_PATH, "utf8").includes("opentp-"));
  console.log(
    `Action acquisition, report guards, real CLI and local histories passed on ${process.platform}. GitLab shell: ${linux ? "Linux" : process.platform === "win32" ? "tested on Linux" : "POSIX"}`,
  );
} finally {
  rmSync(temp, { recursive: true, force: true, maxRetries: 3 });
}
