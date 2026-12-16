// Exercise draining and closing child-process pipes independently of file capture.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import {
  closeSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const binary = resolve(process.argv[2]);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));
const root = mkdtempSync(join(tmpdir(), "opentp stream tests "));
const valid = resolve("tests/data/coverage-valid");
const invalid = resolve("tests/data/coverage-invalid");

function sync(args, extra = {}, command = binary) {
  const result = spawnSync(command, args, {
    env: { ...env, ...extra },
    cwd: root,
    timeout: 60000,
    maxBuffer: 32 << 20,
    encoding: "utf8",
  });
  if (result.error) throw result.error;
  assert.equal(result.signal, null);
  return result;
}

async function streams(args, status, expected, close) {
  const child = spawn(binary, args, {
    cwd: root,
    env,
    stdio: ["ignore", "pipe", "pipe"],
    timeout: 60000,
  });
  const done = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code, signal) => resolve(signal ?? code));
  });
  const errors = [];
  child.stderr.on("data", (data) => errors.push(data));
  const chunks = [];
  for await (const chunk of child.stdout) {
    chunks.push(chunk);
    if (close) {
      child.stdout.destroy();
      break;
    }
    await delay(3);
  }
  assert.equal(await done, status, Buffer.concat(errors).toString());
  assert.equal(errors.length, 0);
  const output = Buffer.concat(chunks);
  if (close) assert.ok(output.length > 0 && output.length < expected.length);
  else {
    assert.equal(output.length, expected.length);
    assert.ok(output.equals(expected));
    JSON.parse(output);
  }
}

async function check(args, status) {
  const path = join(root, "output");
  const fd = openSync(path, "w");
  try {
    const file = spawnSync(binary, args, {
      cwd: root,
      env,
      stdio: ["ignore", fd, "pipe"],
      timeout: 60000,
    });
    assert.equal(file.status, status, file.stderr?.toString());
  } finally {
    closeSync(fd);
  }
  const bytes = readFileSync(path);
  const immediate = sync(args);
  assert.equal(immediate.status, status);
  assert.equal(immediate.stderr, "");
  assert.ok(Buffer.from(immediate.stdout).equals(bytes));
  if (process.platform !== "win32") {
    const shell = sync(["-c", 'set -o pipefail; "$@" | cat', "shell", binary, ...args], {}, "bash");
    assert.equal(shell.status, status, shell.stderr);
    assert.ok(Buffer.from(shell.stdout).equals(bytes));
  }
  await streams(args, status, bytes, false);
  if (bytes.length > 2 << 20) await streams(args, status, bytes, true);
  console.log(args[0], bytes.length, "bytes verified");
  return JSON.parse(bytes);
}

try {
  const normal = sync(["validate", "--json"], { OPENTP_ROOT: valid });
  assert.equal(normal.status, 0);
  assert.equal(JSON.parse(normal.stdout).events, 4);
  const explicit = sync(["-r", valid, "--json"], { OPENTP_ROOT: invalid });
  assert.equal(explicit.stdout, normal.stdout);
  const verbose = sync(["validate", "--json", "-v"], {
    OPENTP_ROOT: valid,
    OPENTP_LOG_LEVEL: "error",
  });
  assert.equal(verbose.stdout, normal.stdout);
  assert.match(verbose.stderr, /Starting validation/);
  const bad = sync(["validate"], { OPENTP_ROOT: valid, OPENTP_LOG_LEVEL: "invalid" });
  assert.equal(bad.status, 2);
  assert.equal(bad.stdout, "");
  assert.match(bad.stderr, /OPENTP_LOG_LEVEL/);
  assert.equal(sync(["--version"], { OPENTP_LOG_LEVEL: "invalid" }).status, 0);
  assert.equal(sync(["validate", "-r", valid], { OPENTP_LOG_LEVEL: "error" }).stderr, "");
  // Only the test driver needs Node. The executable must load plugins on its own.
  const path = join(root, "plugins", "sample");
  mkdirSync(path, { recursive: true });
  const body = "a🧭".repeat(540000);
  writeFileSync(
    join(path, "index.js"),
    'export default { name:"large", async generate() { console.log("loaded"); return {stdout:JSON.stringify("a🧭".repeat(540000))} } }',
  );
  const plugin = sync(
    ["generate", "large", "-r", valid, "--external-generators", join(root, "plugins")],
    { PATH: "" },
  );
  assert.equal(plugin.status, 0, plugin.stderr);
  assert.equal(JSON.parse(plugin.stdout), body);
  assert.match(plugin.stderr, /loaded/);

  const report = await check(["validate", "--json", "--root", invalid], 1);
  assert.ok(report.errors.length > 0 && !report.success);
  const inputs = JSON.parse(readFileSync(new URL("./contracts.json", import.meta.url))).inputs;
  writeFileSync(join(root, "opentp.yaml"), inputs["examples/simple/opentp.yaml"]);
  const events = join(root, "events/auth");
  mkdirSync(events, { recursive: true });
  for (let i = 0; i < 320; i++) {
    writeFileSync(
      join(events, `evt_${i}.yaml`),
      [
        "opentp: 2026-09",
        "event:",
        `  key: auth::evt_${i}`,
        "  taxonomy:",
        `    action: ${"Open 🧭 ".repeat(760).trimEnd()}`,
        "  payload:",
        "    schema:",
        "      event_name:",
        `        value: evt_${i}`,
        "",
      ].join("\n"),
    );
  }
  const data = await check(["generate", "json", "--root", root], 0);
  assert.equal(data.events.length, 320);
  assert.ok(Buffer.byteLength(JSON.stringify(data)) > 2 << 20);
} finally {
  rmSync(root, { recursive: true, force: true });
}
