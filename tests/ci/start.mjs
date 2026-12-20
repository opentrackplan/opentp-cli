// Execute the getting-started examples as published, including the review prompt.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { cliEnv, serve } from "../compat/service.mjs";

const binary = resolve(process.argv[2]);
const windows = process.platform === "win32";
function blocks(file) {
  const part = readFileSync(file, "utf8")
    .replaceAll("\r\n", "\n")
    .split("\n## First event\n")[1]
    .split("\n## ")[0];
  return Array.from(part.matchAll(/^\x60{3}(\w+)\n([\s\S]*?)^\x60{3}/gm), (m) => [m[1], m[2]]);
}
const guide = blocks("docs/getting-started.md");
assert.deepEqual(guide, blocks("README.md"));
assert.deepEqual(
  guide.map(([kind]) => kind),
  ["sh", "yaml", "sh", "bash", "powershell", "sh"],
);
const [init, batch, preview, bash, powershell, finish] = guide.map(([, text]) => text);
const [generate, start] = finish.trim().split("\n");
assert.equal(start, "opentp serve --root tracking --port 0");

async function exercise(usePowerShell) {
  const cwd = mkdtempSync(join(tmpdir(), "OpenTP first event "));
  const executable = join(cwd, windows ? "opentp.exe" : "opentp");
  const env = { ...cliEnv, PATH: cwd + delimiter + process.env.PATH, HOME: cwd };
  const source = join(cwd, "batch.yaml");
  const destination = join(cwd, "tracking/events/auth/logout.yaml");
  const script = join(cwd, usePowerShell ? "guide.ps1" : "guide.sh");
  function run(cmd, input = "", expected = 0) {
    // pwsh -File reports success on normal script completion, even if the
    // last native command failed. Preserve the exit the reader sees in $LASTEXITCODE.
    writeFileSync(script, cmd + (usePowerShell ? "\nexit $LASTEXITCODE\n" : "\n"));
    const result = spawnSync(
      usePowerShell ? "pwsh" : "bash",
      usePowerShell ? ["-NoLogo", "-NoProfile", "-File", script] : ["--noprofile", "--norc", script],
      { cwd, env, input, encoding: "utf8", timeout: 25000 },
    );
    assert.equal(
      result.status,
      expected,
      cmd + " " + [result.error, result.stderr, result.stdout].join(" ").slice(0, 800),
    );
    return result.stdout;
  }
  try {
    copyFileSync(binary, executable);
    chmodSync(executable, 0o700);
    assert.match(run(init), /opentp v0\.18\./);
    writeFileSync(source, batch);
    const proposed = JSON.parse(run(preview));
    assert.match(proposed.previewId, /^v1-[a-f0-9]{64}$/);
    assert.deepEqual(proposed.errors, []);
    assert.equal(proposed.events[0].file, "events/auth/logout.yaml");
    assert.equal(proposed.written, false);
    assert.equal(existsSync(destination), false);
    const apply = usePowerShell ? powershell : bash;
    writeFileSync(source, batch.replace("value: logout", "value: other"));
    const stale = run(apply, proposed.previewId + "\n", 1);
    assert.doesNotMatch(stale, /"complete": true|"outcome":/);
    assert.equal(existsSync(destination), false);
    writeFileSync(source, batch);
    const output = run(apply, JSON.parse(run(preview)).previewId + "\n");
    assert.match(output, /"written": true/);
    assert.match(output, /"complete": true/);
    assert.match(output, /"events": 1/);
    assert.match(output, /"outcome": "matched"/);
    assert.match(output, /"validKeys": 1/);
    assert.equal(readFileSync(destination, "utf8").replaceAll("\r\n", "\n"), batch);
    const negative = spawnSync(
      executable,
      [
        "match",
        "-",
        "--root",
        "tracking",
        "--target",
        "web",
        "--current-only",
        "--expect",
        "auth::logout",
        "--json",
      ],
      { cwd, env, encoding: "utf8", input: '{"event_name":"login"}' },
    );
    assert.equal(negative.status, 1);
    assert.equal(JSON.parse(negative.stdout).outcome, "unmatched");
    assert.ok(JSON.parse(run(preview, "", 1)).errors.length);
    run(generate);
    assert.ok(existsSync(join(cwd, "tracking/dist/index.html")));
    const service = await serve(executable, join(cwd, "tracking"));
    try {
      const plan = await (await fetch(service.address + "/api/plan")).json();
      assert.equal(plan.events.length, 1);
    } finally {
      await service.stop();
    }
    console.log(
      "First event, stale preview, duplicate, negative hit, offline file and live URL passed via " +
        (usePowerShell ? "PowerShell" : "Bash"),
    );
  } finally {
    rmSync(cwd, { recursive: true, force: true, maxRetries: 3 });
  }
}
await exercise(false);
if (windows) await exercise(true);
