// Exercise draining and closing child-process pipes independently of file capture.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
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

// Use the same queue for a normal EOF and a client that stops reading.
// The replies exceed the pipe buffer, so the server is still writing at close.
const queued = Array.from({ length: 512 }, (_, id) =>
  JSON.stringify({ jsonrpc: "2.0", method: "tools/list", id }) + "\n",
);
async function queuedMcp(close) {
  const child = spawn(binary, ["mcp", "--root", valid], {
    cwd: root,
    env: { ...env, OPENTP_LOG_LEVEL: "error" },
    stdio: ["pipe", "pipe", "pipe"],
    timeout: 30000,
  });
  const errors = [];
  child.stderr.on("data", (chunk) => errors.push(chunk));
  const finished = once(child, "close");
  try {
    child.stdin.end(queued.join(""));
    if (close) {
      await Promise.race([once(child.stdout, "readable"), finished]);
      assert.ok(child.stdout.readableLength > 0);
      child.stdout.destroy();
    } else {
      const chunks = [];
      for await (const chunk of child.stdout) chunks.push(chunk);
      const replies = Buffer.concat(chunks).toString().split("\n");
      assert.equal(replies.pop(), "");
      assert.equal(replies.length, queued.length);
      for (const [id, line] of replies.entries()) {
        const reply = JSON.parse(line);
        assert.equal(reply.jsonrpc, "2.0");
        assert.equal(reply.id, id);
        assert.ok(reply.result.tools.length > 0);
      }
    }
    const [exit, signal] = await finished;
    assert.equal(signal, null);
    assert.equal(exit, 0, Buffer.concat(errors).toString());
    assert.equal(Buffer.concat(errors).toString(), "");
  } finally {
    if (child.exitCode === null && !child.signalCode) child.kill();
    await finished;
  }
}

// Do not consume the first byte until the writer has been interrupted.
// Node on Windows terminates a child for SIGINT instead of sending Ctrl+C.
async function interruptOutput(resume) {
  const child = spawn(binary, ["coverage", "-", "--root", root, "--json"], {
    cwd: root,
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  const errors = [];
  child.stderr.on("data", (chunk) => errors.push(chunk));
  const finished = once(child, "exit");
  const errorsDone = once(child.stderr, "end");
  const guard = setTimeout(() => child.kill("SIGKILL"), 30000);
  try {
    await Promise.race([once(child.stdout, "readable"), finished]);
    assert.ok(child.stdout.readableLength > 0, Buffer.concat(errors).toString());
    assert.ok(child.kill("SIGINT"));
    if (resume) {
      await delay(100);
      const data = [];
      for await (const chunk of child.stdout) data.push(chunk);
      const report = JSON.parse(Buffer.concat(data));
      assert.equal(report.traffic.records, 0);
      assert.equal(report.events.length, 320);
    }
    const [exit, signal] = await finished;
    await errorsDone;
    assert.equal(signal, null);
    assert.equal(exit, resume ? 130 : 2);
    if (!resume) assert.match(Buffer.concat(errors).toString(), /coverage report/);
  } finally {
    clearTimeout(guard);
    child.stdout.destroy();
    if (child.exitCode === null && !child.signalCode) child.kill("SIGKILL");
    await finished;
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
  if (bytes.length > 2 << 20) {
    for (let attempt = 0; attempt < 5; attempt++) {
      await streams(args, status, bytes, true);
    }
  }
  console.log(args[0], bytes.length, "bytes verified");
  return JSON.parse(bytes);
}

try {
  await queuedMcp(false);
  for (let attempt = 0; attempt < 10; attempt++) await queuedMcp(true);
  console.log("MCP drained 512 ordered replies and handled 10 early disconnects");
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
  // The executable must work even when no Node or Bun executable is on PATH.
  const standalone = sync(["generate", "json", "-r", valid], { PATH: "" });
  assert.equal(standalone.status, 0, standalone.stderr);
  assert.equal(JSON.parse(standalone.stdout).events.length, 4);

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
        // Long keys also make the coverage report exceed platform pipe buffers.
        `  key: auth::evt_${i}_${"a".repeat(8192)}`,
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
  const data = await check(["generate", "json", "--full", "--root", root], 0);
  assert.equal(data.events.length, 320);
  assert.ok(Buffer.byteLength(JSON.stringify(data)) > 2 << 20);
  if (process.platform !== "win32") {
    await interruptOutput(true);
    await interruptOutput(false);
    console.log("Coverage reports drain after interrupt or fail on a permanently blocked pipe");
  }
} finally {
  rmSync(root, { recursive: true, force: true });
}
