// Pin changes must invalidate the plan and all derived indexes in one live process.
// The local URL has no repository. Both refs must be served from the disposable cache.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

const dir = mkdtempSync(join(tmpdir(), "opentp-refs-"));
const url = "file:///opentp-test-only/unavailable";
const cache = join(dir, "cache");
const app = join(dir, "app");
const sha = (data) => createHash("sha256").update(data).digest("hex");
const tree = (path) =>
  readdirSync(path, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => [e.parentPath, e.name, sha(readFileSync(join(e.parentPath, e.name)))])
    .sort();
const pin = (tag) =>
  writeFileSync(join(app, "opentp.cli.yaml"), `opentp: 2026-09\nplan: git+${url}#${tag}\n`);
try {
  mkdirSync(app);
  for (const [tag, fixture] of [
    ["one", "coverage-valid"],
    ["second", "tracker"],
  ]) {
    const target = join(cache, "plans", sha(`${url}#${tag}`).slice(0, 16));
    cpSync(resolve("tests/data", fixture), target, { recursive: true });
    mkdirSync(join(target, ".git", "objects"), { recursive: true });
    writeFileSync(join(target, ".git", "HEAD"), sha(tag).slice(0, 40) + "\n");
  }
  pin("one");
  const baseline = tree(cache);
  const env = Object.fromEntries(
    Object.entries(process.env).filter(([k]) => !/^OPENTP_|^PATH$/i.test(k)),
  );
  const child = spawn(resolve(process.argv[2]), ["mcp", "--root", app], {
    stdio: ["pipe", "pipe", "inherit"],
    env: { ...env, OPENTP_CACHE_DIR: cache, PATH: "" },
  });
  const timer = setTimeout(() => child.kill(), 30000);
  const done = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code, signal) => resolve(signal ?? code));
  });
  try {
    let count = 0;
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
    async function request(method, params, failure = false) {
      const id = ++count;
      child.stdin.write(`${JSON.stringify({ id, method, jsonrpc: "2.0", params })}\n`);
      const row = await lines.next();
      assert.equal(row.done, false, method);
      const msg = JSON.parse(row.value);
      assert.equal(msg.id, id);
      if (failure) {
        assert.equal(msg.result?.isError, true, JSON.stringify(msg).slice(0, 400));
        assert.match(msg.result.content[0].text, /No verified local copy/);
        return;
      }
      assert.ok(msg.result && !msg.result.isError, JSON.stringify(msg).slice(0, 400));
      return msg.result.structuredContent;
    }
    const call = (name, args = {}) => request("tools/call", { name, arguments: args });
    await request("initialize", {
      protocolVersion: "2025-06-18",
      capabilities: {},
      clientInfo: { name: "cache", version: "1" },
    });
    child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
    for (const [tag, size] of [
      ["one", 4],
      ["second", 2],
      ["one", 4],
    ]) {
      pin(tag);
      const plan = await call("describe_plan");
      assert.equal(plan.counts.events, size);
      assert.ok(plan.pinnedPlan.endsWith(`#${tag}`));
      const results = await call("search_events", { query: "login_button_click" });
      assert.equal(results.eventCount, size);
      assert.equal(
        results.results.some((hit) => hit.key?.startsWith("auth::login_button_click")),
        size === 4,
      );
      const check = await call("validate_plan");
      assert.equal(check.valid, true);
    }
    const invalidPin = () => request("tools/call", { name: "describe_plan", arguments: {} }, true);
    const head = join(cache, "plans", sha(`${url}#one`).slice(0, 16), ".git", "HEAD");
    const original = readFileSync(head);
    rmSync(head);
    await invalidPin();
    writeFileSync(head, "ref: refs/heads/main\n");
    await invalidPin();
    writeFileSync(head, original);
    assert.equal((await call("describe_plan")).counts.events, 4);
    pin("uncached");
    await invalidPin();
    pin("one");
    assert.equal((await call("describe_plan")).counts.events, 4);
    child.stdin.end();
    assert.equal(await done, 0);
    assert.deepEqual(tree(cache), baseline);
    // A check consumes the same cached pin as generation. It must not repair a stale
    // output, rewrite a checkout, or silently reuse the last available revision.
    const generate = (code, ...args) => {
      const result = spawnSync(
        resolve(process.argv[2]),
        ["generate", "json", "-o", "events.json", ...args],
        {
          cwd: app,
          env: { ...env, OPENTP_CACHE_DIR: cache, PATH: "" },
          timeout: 30000,
          encoding: "utf8",
        },
      );
      if (result.error) throw result.error;
      assert.equal(result.status, code, result.stderr);
      assert.equal(result.stdout, "");
      return result.stderr;
    };
    generate(0);
    for (const [tag, code] of [
      ["one", 0],
      ["second", 1],
      ["uncached", 2],
      ["one", 0],
    ]) {
      pin(tag);
      const before = tree(app);
      const offline = generate(code, "--check", "--offline");
      assert.match(offline, [/OK/, /OUTDATED/, /No verified local copy/][code]);
      const validation = spawnSync(resolve(process.argv[2]), ["validate", "--offline", "--json"], {
        cwd: app,
        env: { ...env, OPENTP_CACHE_DIR: cache, PATH: "" },
        timeout: 30000,
        encoding: "utf8",
      });
      assert.equal(validation.status, code === 2 ? 2 : 0, validation.stderr);
      if (code === 2) assert.match(validation.stderr, /No verified local copy/);
      else assert.equal(JSON.parse(validation.stdout).complete, true);
      const log = generate(code, "--check");
      assert.match(log, [/OK/, /OUTDATED/, /git is needed/][code]);
      assert.deepEqual(tree(app), before);
      assert.deepEqual(tree(cache), baseline);
    }
    // An uncached pin needs Git. A file in the application checkout must not
    // be considered an executable when the process has no search path.
    pin("uncached");
    for (const name of ["git", "git.exe"]) writeFileSync(join(app, name), "fixture");
    const missing = spawnSync(resolve(process.argv[2]), ["validate"], {
      cwd: app,
      env: { ...env, OPENTP_CACHE_DIR: cache, PATH: "" },
      timeout: 30000,
      encoding: "utf8",
    });
    if (missing.error) throw missing.error;
    assert.equal(missing.status, 2, missing.stderr);
    assert.match(missing.stderr, /git is needed .*not found on PATH/);
    assert.deepEqual(tree(cache), baseline);
    console.log("MCP ref, index, validation reload and pinned generate --check verified");
  } finally {
    clearTimeout(timer);
    child.kill();
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}
