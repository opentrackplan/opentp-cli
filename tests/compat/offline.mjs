// A real local webhook is both the positive control and the tripwire for
// unintended network access. Exercise startup, tools and reload in one process.
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";

const binary = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), "opentp offline "));
const received = [];
const http = createServer((req, res) => {
  received.push([req.method, req.url, req.headers["x-proof"]]);
  req.resume();
  res.end("{}");
});
const secret = "test-marker-only";
const env = {
  ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_|PROXY$/i.test(k))),
  HOME: root,
  USERPROFILE: root,
  OPENTP_CACHE_DIR: join(root, "no-cache"),
  OPENTP_WEBHOOK_ENV: "SYNTHETIC_PROOF",
  SYNTHETIC_PROOF: secret,
};
const options = { cwd: root, env, timeout: 20000, encoding: "utf8" };
async function run(status, ...args) {
  const result = await promisify(execFile)(binary, args, options).catch((e) => e);
  assert.equal(result.code ?? 0, status, result.stderr);
  assert.ok(!result.stderr.includes(secret) && !result.stdout.includes(secret));
  return args.includes("--json") ? JSON.parse(result.stdout) : result.stdout;
}
const file = (name) => join(root, name);
const tree = () =>
  readdirSync(root, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => [e.parentPath, e.name, readFileSync(join(e.parentPath, e.name), "utf8")])
    .sort();
const skipped = [{ id: "proof", reason: "webhook_offline" }];
try {
  http.listen(0, "127.0.0.1");
  await once(http, "listening");
  const url = `http://127.0.0.1:${http.address().port}/local-proof`;
  await run(0, "init", "--target", "web", "--event-field", "event_name");
  const plan = readFileSync(file("opentp.yaml"), "utf8").replace(
    "policy: fixed",
    "policy: fixed\n          checks: {proof: true}",
  );
  writeFileSync(file("opentp.yaml"), plan);
  const local = readFileSync(file("opentp.cli.yaml"), "utf8");
  writeFileSync(
    file("opentp.cli.yaml"),
    local +
      `
checks:
  bindings:
    proof:
      webhook:
        url: "${url}"
        method: POST
        headers:
          X-Proof: "\${SYNTHETIC_PROOF}"
generate:
  run:
    - {generator: json, output: generated.json}
`,
  );
  const yaml = `opentp: 2026-12
event:
  key: cart::add
  payload:
    schema:
      event_name: {value: add}
`;
  writeFileSync(file("batch.yaml"), yaml);
  const dry = await run(0, "import", "batch.yaml", "--dry-run", "--json");
  assert.deepEqual(dry.skippedChecks, skipped);
  const written = await run(0, "import", "batch.yaml", "--expect-preview", dry.previewId, "--json");
  assert.deepEqual(written.skippedChecks, skipped);
  const offline = await run(1, "validate", "--offline", "--json");
  assert.equal(offline.localValid, true);
  assert.equal(offline.success, false);
  assert.equal(offline.complete, false);
  assert.deepEqual(offline.skippedChecks, skipped);
  assert.equal(await run(0, "generate", "--offline", "json", "-o", "control.json"), "");
  await run(0, "generate", "json", "--offline", "--check", "-o", "control.json");

  const child = spawn(binary, ["mcp"], { ...options, stdio: ["pipe", "pipe", "pipe"] });
  let log = "";
  child.stderr.on("data", (chunk) => (log += chunk));
  const exited = once(child, "close");
  try {
    let n = 0;
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
    async function send(method, params) {
      child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++n, method, params }) + "\n");
      const row = await lines.next();
      assert.equal(row.done, false, log);
      assert.ok(!row.value.includes(secret) && !row.value.includes(url), method);
      const response = JSON.parse(row.value);
      assert.equal(response.id, n);
      assert.ok(response.result, JSON.stringify(response.error));
      return response.result;
    }
    const call = async (name, args = {}) => {
      const result = await send("tools/call", { name, arguments: args });
      assert.ok(!result.isError, result.content[0].text);
      return result.structuredContent;
    };
    await send("initialize", {
      protocolVersion: "2025-11-25",
      capabilities: {},
      clientInfo: { name: "local", version: "1" },
    });
    child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
    for (const title of ["Tracking plan", "Changed title"]) {
      writeFileSync(file("opentp.yaml"), plan.replace("Tracking plan", title));
      const before = tree();
      assert.equal((await call("describe_plan")).title, title);
      await send("resources/read", { uri: "opentp://plan/summary" });
      await send("resources/read", { uri: "opentp://events/cart%3A%3Aadd" });
      await call("search_events", { query: "cart" });
      await call("get_event", { key: "cart::add" });
      const { tools } = await send("tools/list", {});
      assert(tools.some(t => t.name === "get_type") && !tools.some(t => t.name === "get_dictionary"));
      assert.deepEqual((await call("list_types")).types, []);
      assert.equal(
        (await send("tools/call", { name: "get_type", arguments: { id: "missing" } }))
          .isError,
        true,
      );
      await call("suggest_event", { taxonomy: { area: "cart", event: "view" } });
      await call("generate", { run: 0 });
      for (const result of [
        await call("validate_plan"),
        await call("validate_event_draft", { path: "events/cart/add.yaml", yaml }),
        await call("preview_import", { yaml, allowReplacements: true }),
        await call("validate_plan"),
      ]) {
        assert.equal(result.valid, false);
        assert.equal(result.complete, false);
        assert.equal(result.localValid, true);
        assert.deepEqual(result.skippedChecks, skipped);
      }
      assert.deepEqual(tree(), before);
      assert.deepEqual(received, []);
    }
    child.stdin.end();
    assert.equal((await exited)[0], 0, log);
    assert.ok(!log.includes(secret));
  } finally {
    child.kill();
  }
  assert.equal(existsSync(file("generated.json")), false);
  assert.equal(existsSync(env.OPENTP_CACHE_DIR), false);
  assert.deepEqual(received, []);
  assert.equal((await run(0, "validate", "--json")).success, true);
  assert.deepEqual(received, [["POST", "/local-proof", secret]]);
  console.log("Offline tools and reload issued zero requests. Trusted validation issued one POST.");
} finally {
  http.close();
  rmSync(root, { recursive: true, force: true });
}
