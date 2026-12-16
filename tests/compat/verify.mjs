// Run every check in a new directory. A test name or a pre-existing report
// alone is insufficient evidence of an executed Rust assertion.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  closeSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { version } from "./current.mjs";

process.chdir(fileURLToPath(new URL("../..", import.meta.url)));
const temp = realpathSync(mkdtempSync(join(tmpdir(), "opentp-tests-")));
const reference = join(temp, "reference");
const commit = "110538a4386f09e53f54f0766cef48042d8c869f";
const tree = "576ca27cc721d01b5c0d72b8ba8afb8fd52af28a";
const bundle = join(reference, "dist/index.cjs");
const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));
const read = (file) => readFileSync(file, "utf8");
const json = (file) => JSON.parse(read(file));
const testMap = json("tests/compat/test-map.json");
const rows = testMap.suites.flatMap(({ file, tests }) => tests.map((test) => ({ file, ...test })));
const ids = rows.map(({ file, id, title, occurrence, phase }) => [
  file,
  id,
  title,
  occurrence,
  phase,
]);
const identity = (file, title) => JSON.stringify([file, title]);
const digest = (value) => createHash("sha256").update(JSON.stringify(value)).digest("hex");

// Build the last TypeScript implementation in a disposable directory. Never
// import a branch head, the developer's node_modules or an old local bundle.
function prepareReference() {
  const cmd = (...args) => execFileSync("git", args, { maxBuffer: 32 << 20 });
  assert.equal(cmd("rev-parse", `${commit}^{tree}`).toString().trim(), tree);
  mkdirSync(reference);
  execFileSync("tar", ["-xf", "-", "-C", reference], {
    input: cmd("archive", "--format=tar", commit),
  });
  const npm = (...args) => run("npm", args, {}, undefined, reference);
  npm("ci", "--no-audit", "--no-fund");
  npm("run", "lint");
  npm("run", "typecheck");
  npm("run", "build");
}

function run(program, args, extra = {}, log, cwd = process.cwd()) {
  console.log("+", program, ...args);
  const out = log && openSync(log, "wx");
  try {
    const { error, status, signal } = spawnSync(program, args, {
      cwd,
      env: { ...clean, ...extra },
      stdio: log ? ["ignore", out, out] : "inherit",
    });
    if (error || status !== 0) {
      if (log) console.error(read(log));
      throw error ?? new Error(`${program} failed with ${signal ?? status}`);
    }
  } finally {
    if (log) closeSync(out);
  }
}

function vitest(name, args = [], env = {}) {
  const report = join(temp, `${name}.json`);
  try {
    run(
      process.execPath,
      [
        "node_modules/vitest/vitest.mjs",
        "run",
        ...args,
        "--reporter=json",
        `--outputFile=${report}`,
      ],
      env,
      undefined,
      reference,
    );
  } finally {
    // Surface the original assertion failures, including the first differing value.
    try {
      for (const suite of json(report).testResults) {
        if (suite.message) console.error(suite.message);
        for (const t of suite.assertionResults)
          if (t.failureMessages.length) {
            console.error(suite.name, t.fullName, ...t.failureMessages);
          }
      }
    } catch {
      /* the process may have failed before writing a report */
    }
  }
  const results = json(report);
  assert.ok(results.success && results.numPassedTests > 0);
  assert.equal(results.numPassedTests, results.numTotalTests);
  const seen = new Map();
  for (const suite of results.testResults) {
    const file = relative(reference, suite.name).replaceAll("\\", "/");
    for (const t of suite.assertionResults) {
      const key = identity(file, t.fullName);
      assert.equal(t.status, "passed", key);
      seen.set(key, (seen.get(key) ?? 0) + 1);
    }
  }
  console.log(name, results.numPassedTests, "passed");
  return seen;
}

function rust() {
  const log = join(temp, "rust.log");
  run(
    "cargo",
    [
      "test",
      "--locked",
      "--color",
      "never",
      "--features",
      "reference",
      "--",
      "--format",
      "pretty",
      "--color",
      "never",
    ],
    { OPENTP_REFERENCE_DIR: reference },
    log,
  );
  const seen = new Set();
  let file;
  for (const line of read(log).split(/\r?\n/)) {
    const suite = /^\s*Running (?:unittests )?(.+?\.rs) \(/.exec(line);
    if (suite) file = suite[1].replaceAll("\\", "/");
    const test = /^test (\S+) \.\.\. ok$/.exec(line);
    if (test) seen.add(identity(file, test[1]));
    if (line.startsWith("test result:"))
      assert.match(line, /0 failed; 0 ignored; 0 measured; 0 filtered out;/);
  }
  console.log("Rust", seen.size, "passed");
  return seen;
}

// A shared table-driven test must not pass after losing a row of reference data.
function checkVectors() {
  const names = readdirSync("tests/compat")
    .filter(
      (name) =>
        name.endsWith(".json") &&
        !["contracts.json", "test-map.json", "regressions.json"].includes(name),
    )
    .sort();
  const vectors = Object.fromEntries(names.map((name) => [name, json(`tests/compat/${name}`)]));
  assert.equal(digest(vectors), "dc0f006fca3e89e86a867d0f44f2ea2c9c92e44e657666da9deeb07f47b8277b");
  const original = new Set(rows.map((r) => r.id));
  for (const [file, entries] of Object.entries(vectors)) {
    assert.ok(entries.length > 0, file);
    for (const input of entries) if (!Array.isArray(input)) assert.ok(original.has(input.id), file);
  }
}

function assertRustTest(item, passed, label) {
  const suite = item.file.startsWith("src/") ? "src/lib.rs" : item.file;
  assert.ok(read(item.file).includes(`fn ${item.case.split("::").at(-1)}(`), label);
  assert.ok(passed.has(identity(suite, item.case)), `${label} did not pass`);
}

function regressions(passed, binary, bridge) {
  const drivers = new Map([
    ["yaml", [bridge]],
    ["reload", [binary]],
    ["streams", [binary]],
    ["protocol", [binary, bundle]],
    ["structure", [binary, bundle]],
    ["numbers", [binary, bundle]],
    ["replace", [binary]],
    ["install", [binary]],
  ]);
  const additions = json("tests/compat/regressions.json");
  assert.ok(additions.length >= 24);
  for (const [i, item] of additions.entries()) {
    assert.equal(item.id, `RS-${String(rows.length + i + 1).padStart(4, "0")}`);
    assert.ok(item.asserts.trim(), item.id);
    if (item.file.endsWith(".rs")) {
      assertRustTest(item, passed, item.id);
    } else {
      assert.equal(item.file, `tests/compat/${item.case}.mjs`);
      assert.ok(drivers.has(item.case), item.id);
      const script = item.case === "yaml" ? join(reference, item.file) : item.file;
      run(process.execPath, [script, ...drivers.get(item.case)]);
      drivers.delete(item.case);
    }
  }
  assert.equal(drivers.size, 0);
  console.log(additions.length, "additional regressions verified");
}

function verify() {
  checkVectors();
  assert.equal(testMap.reference, json("tests/compat/contracts.json").reference);
  assert.equal(testMap.testFiles, testMap.suites.length);
  assert.equal(testMap.tests, rows.length);
  assert.equal(new Set(rows.map((r) => r.id)).size, rows.length);
  // Freeze the ordered reference IDs, sources, titles, occurrences and phase assignments.
  assert.equal(digest(ids), "ba0ebcda08bfad42d50f61f9355b15c7681748d126a17c570859fefe97abad6e");
  prepareReference();
  const baseline = vitest("original");
  assert.equal(
    [...baseline.values()].reduce((a, b) => a + b, 0),
    rows.length,
  );
  for (const { file, title, occurrence, id } of rows)
    assert.ok(baseline.get(identity(file, title)) >= occurrence, id);
  if (process.argv.includes("--reference-only")) return;

  // Stage only the harness and the new CLI version range after the clean pass.
  const compat = join(reference, "tests/compat");
  mkdirSync(compat, { recursive: true });
  for (const name of readdirSync("tests/compat")) {
    if (name.endsWith(".mjs")) cpSync(join("tests/compat", name), join(compat, name));
  }
  const settings = "tests/data/migrate-2026-01.expected/opentp.cli.yaml";
  assert.equal(
    read(join(reference, settings)).replace(">=0.11 <0.12", ">=0.12 <0.13"),
    read(settings),
  );
  cpSync(settings, join(reference, settings));
  run(join(reference, "node_modules/.bin/biome"), ["check", "tests/compat", "scripts"]);

  const passed = rust();
  run("cargo", ["build", "--locked", "--features", "reference", "--example", "compat"]);
  run("cargo", ["build", "--locked", "--release", "--bin", "opentp"]);
  const dir = resolve(process.env.CARGO_TARGET_DIR ?? "target");
  const ext = process.platform === "win32" ? ".exe" : "";
  const trace = join(temp, "executions.jsonl");
  const binary = join(dir, "release", `opentp${ext}`);
  const native = vitest("redirected", ["--config", "tests/compat/native.config.mjs"], {
    OPENTP_TEST_VERSION: version,
    OPENTP_TEST_BINARY: binary,
    OPENTP_TEST_BRIDGE: join(dir, "debug", "examples", `compat${ext}`),
    OPENTP_TEST_TRACE: trace,
  });
  assert.equal(
    [...native.values()].reduce((a, b) => a + b, 0),
    477,
  );
  const executed = new Map();
  for (const line of read(trace).trim().split("\n")) {
    const { file, name, operation, status } = JSON.parse(line);
    const key = identity(file, name.replaceAll(" > ", " "));
    assert.ok(native.has(key) && operation && Number.isInteger(status), key);
    if (!executed.has(key)) executed.set(key, new Set());
    executed.get(key).add(operation);
  }
  const counts = {};
  for (const { file, id, title, occurrence, evidence } of rows) {
    const key = identity(file, title);
    assert.ok(evidence?.length, `${id} missing Rust evidence`);
    for (const item of evidence) {
      const label = `${id} ${item.file} ${item.case}`;
      assert.ok(item.asserts.trim(), label);
      counts[item.kind] = (counts[item.kind] ?? 0) + 1;
      if (item.kind === "rust-test") {
        assertRustTest(item, passed, label);
      } else {
        assert.equal(identity(item.file, item.case), key, label);
        assert.equal(occurrence, 1, label);
        const calls = [...(executed.get(key) ?? [])];
        if (item.kind === "native-cli") assert.ok(calls.includes("cli"), label);
        else {
          assert.equal(item.kind, "native-bridge", label);
          assert.ok(
            calls.some((op) => op !== "cli"),
            label,
          );
        }
      }
    }
  }
  console.log(`${rows.length}/${testMap.tests}`, "original IDs verified", counts);
  console.log(rows.filter((item) => item.superseded).length, "IDs cover changed plugin behavior");
  run(process.execPath, ["tests/compat/compare.mjs", binary]);
  regressions(passed, binary, join(dir, "debug", "examples", `compat${ext}`));
}

try {
  verify();
} finally {
  rmSync(temp, { recursive: true, force: true });
}
