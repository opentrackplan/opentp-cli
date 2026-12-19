// On Windows even a read handle kept open by a preflight check can prevent
// the final rename. Exercise the shipped program on a real existing file.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  linkSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const binary = resolve(process.argv[2]);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));
const { inputs, cases } = JSON.parse(readFileSync(new URL("./contracts.json", import.meta.url)));
const batch = cases.find(({ id }) => id === "import-two").files["batch.yaml"];
const [first] = batch.split("---\n");
const old = first.replaceAll("login", "previous");
const root = mkdtempSync(join(tmpdir(), "opentp replace "));
const events = join(root, "events/auth");
const file = join(events, "login.yaml");

function run(status, ...args) {
  const result = spawnSync(binary, ["import", "input.yaml", "--json", ...args], {
    cwd: root,
    env,
    encoding: "utf8",
    timeout: 30000,
  });
  if (result.error) throw result.error;
  assert.equal(result.status, status, result.stderr || result.stdout);
  assert.equal(result.stderr, "");
  return JSON.parse(result.stdout);
}

try {
  mkdirSync(events, { recursive: true });
  writeFileSync(join(root, "opentp.yaml"), inputs["examples/simple/opentp.yaml"]);
  writeFileSync(join(root, "input.yaml"), first);
  writeFileSync(file, old);
  assert.equal(run(1).written, false);
  assert.equal(readFileSync(file, "utf8"), old);
  const preview = run(0, "--force", "--dry-run");
  assert.equal(preview.written, false);
  assert.equal(preview.events[0].replaces, true);
  assert.equal(readFileSync(file, "utf8"), old);
  assert.deepEqual(run(0, "--force", "--expect-preview", preview.previewId), {
    ...preview, written: true, writtenFiles: ["events/auth/login.yaml"],
  });
  assert.equal(readFileSync(file, "utf8"), first);
  assert.deepEqual(readdirSync(events), ["login.yaml"]);

  // Two distinct names for one file must still fail before changing either.
  writeFileSync(file, old);
  const alias = join(events, "logout.yaml");
  linkSync(file, alias);
  writeFileSync(join(root, "input.yaml"), batch);
  const collision = run(1, "--force");
  assert.equal(collision.written, false);
  assert.deepEqual(collision.events, []);
  assert.match(collision.errors[0].message, /destination of document 1/);
  for (const path of [file, alias]) assert.equal(readFileSync(path, "utf8"), old);
  console.log("Forced replacement and hard-link collision verified");
} finally {
  rmSync(root, { recursive: true, force: true });
}
