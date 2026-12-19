// Verify CLI output, exit codes and file changes on isolated copies.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  closeSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { version } from "./current.mjs";

const [binary, ...extra] = process.argv.slice(2);
if (!binary || extra.length) {
  console.error("Usage: node tests/compat/compare.mjs <executable>");
  process.exit(2);
}
const hash = (data) => createHash("sha256").update(data).digest("hex");
const suite = JSON.parse(readFileSync(new URL("./contracts.json", import.meta.url), "utf8"));
for (const { expected } of suite.cases) {
  expected.stdout = expected.stdout.replaceAll("<VERSION>", version);
  expected.stderr = expected.stderr.replaceAll("<VERSION>", version);
}
const exe = realpathSync(binary);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));

function initialFiles(test) {
  const inputs = { ...suite.inputs, ...test.files };
  for (const { path, before, after } of test.replace ?? []) {
    const parts = inputs[path].split(before);
    if (parts.length !== 2) throw Error(`Ambiguous fixture edit in ${path}`);
    inputs[path] = parts.join(after);
  }
  return inputs;
}

function snapshot(root, dir = root, files = new Map()) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) snapshot(root, path, files);
    else if (entry.isFile())
      files.set(relative(root, path).replaceAll("\\", "/"), hash(readFileSync(path)));
    else throw Error(`Unexpected filesystem entry ${entry.name}`);
  }
  return files;
}

function stdoutMatches(test, actual) {
  const expected = test.expected.stdout;
  // The identifier binds the physical root, which differs on every run.
  if (test.id === "import-two" || test.id === "import-dry")
    actual = actual.replace(/"previewId": "v1-[0-9a-f]{64}"/, '"previewId": "<PREVIEW>"');
  if (expected === actual) return true;
  if (test.id !== "invalid") return false;
  // Only reorder whole diagnostic entries. Preserve duplicates and JSON formatting.
  const normalize = (text) => {
    const doc = JSON.parse(text);
    if (`${JSON.stringify(doc, null, 2)}\n` !== text) throw Error("JSON presentation changed");
    for (const key of ["errors", "warnings"])
      doc[key] = doc[key].map((x) => JSON.stringify(x)).sort();
    return JSON.stringify(doc);
  };
  return normalize(expected) === normalize(actual);
}

function difference(stream, expected, actual) {
  const left = expected.split("\n");
  const right = actual.split("\n");
  let i = 0;
  while (left[i] === right[i] && i < left.length) ++i;
  const snippet = (value) => JSON.stringify(value?.slice(0, 180));
  return `${stream} line ${i + 1} expected ${snippet(left[i])}, got ${snippet(right[i])}`;
}

function run(test, temp) {
  const root = join(temp, "project");
  mkdirSync(root);
  const inputs = initialFiles(test);
  for (const [name, data] of Object.entries(inputs)) {
    const path = resolve(root, name);
    const rel = relative(root, path);
    if (!rel || rel.startsWith("..") || isAbsolute(rel)) throw Error("Invalid input path");
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, data, { flag: "wx" });
  }
  const old = snapshot(root);
  const mcp = test.id === "mcp-smoke";
  const args = mcp ? [resolve("tests/mcp-smoke.mjs"), exe, ...test.args] : test.args;
  // Capture regular files outside the fixture tree. Streams have separate slow-reader tests.
  const stdout = join(temp, "stdout");
  const stderr = join(temp, "stderr");
  const out = openSync(stdout, "wx");
  const err = openSync(stderr, "wx");
  let result;
  try {
    result = spawnSync(mcp ? process.execPath : exe, args, {
      cwd: root,
      env,
      timeout: 30000,
      stdio: ["ignore", out, err],
    });
  } finally {
    closeSync(out);
    closeSync(err);
  }
  if (result.error) throw result.error;
  if (result.signal) throw Error(`Terminated by ${result.signal}`);
  const now = snapshot(root);
  const changes = {};
  for (const path of new Set([...old.keys(), ...now.keys()])) {
    if (old.get(path) !== now.get(path)) changes[path] = now.get(path) ?? null;
  }
  const clean = (text) => text.replaceAll(root, "<ROOT>").replaceAll(exe, "<BIN>");
  const differences = [];
  if (result.status !== test.expected.exit)
    differences.push(`exit ${result.status} expected ${test.expected.exit}`);
  const output = clean(readFileSync(stdout, "utf8"));
  let diagnostic = readFileSync(stderr, "utf8");
  // Only these log fields contain OS-native paths. Preserve the bytes of
  // generated files, event identifiers, relative paths and all other streams.
  if (
    (process.platform === "win32" || process.env.OPENTP_TEST_WINDOWS_DRIVE === "Z:") &&
    ["unsupported-plan-version", "export-file", "configured-run"].includes(test.id)
  ) {
    const mapped = process.platform === "win32" ? root.replaceAll("\\", "/") : `Z:${root}`;
    diagnostic = diagnostic.replace(
      / file=("(?:[^"\\]|\\.)*")/g,
      (_, file) =>
        ` file=${JSON.stringify(JSON.parse(file).replaceAll("\\", "/").replace(mapped, "<ROOT>"))}`,
    );
  }
  diagnostic = clean(diagnostic);
  if (diagnostic !== test.expected.stderr)
    differences.push(difference("stderr", test.expected.stderr, diagnostic));
  if (!stdoutMatches(test, output))
    differences.push(difference("stdout", test.expected.stdout, output));
  if (!isDeepStrictEqual(changes, test.expected.fileChanges)) {
    const expected = test.expected.fileChanges;
    const first = [...new Set([...Object.keys(expected), ...Object.keys(changes)])].find(
      (k) => expected[k] !== changes[k],
    );
    differences.push(`file changes at ${first} expected ${expected[first]}, got ${changes[first]}`);
  }
  if (differences.length) throw Error(differences.join(", "));
}

let failed = 0;
for (const test of suite.cases) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "opentp-compare-")));
  try {
    run(test, root);
  } catch (error) {
    console.error(test.id, error.message);
    failed++;
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}
console.log(`${suite.cases.length - failed}/${suite.cases.length} CLI contracts passed`);
if (failed || !suite.cases.length) process.exitCode = 1;
