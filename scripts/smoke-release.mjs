// Exercise a release binary against the checked-out fixtures on its target OS.
// The separate contract runner also verifies the frozen inputs byte for byte.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  cpSync,
  existsSync,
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
const examples = process.argv[3];
const tmp = mkdtempSync(join(tmpdir(), "opentp smoke "));
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));

function run(status, args, cwd = process.cwd()) {
  const result = spawnSync(binary, args, { cwd, env, encoding: "utf8", timeout: 30000 });
  if (result.error) throw result.error;
  const output = result.stderr.replaceAll("\r\n", "\n");
  assert.equal(result.status, status, [args.join(" "), output, result.stdout].join("\n"));
  return { output, stdout: result.stdout };
}

function snapshot(root) {
  return Object.fromEntries(
    readdirSync(root, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isFile())
      .map((entry) => {
        const file = join(entry.parentPath, entry.name);
        return [file.slice(root.length), readFileSync(file, "utf8")];
      }),
  );
}

function report(root, expectedEvents, warnings = 0) {
  const { stdout } = run(0, ["validate", "--json", "-v", "--root", root]);
  const data = JSON.parse(stdout);
  assert.equal(data.success, true);
  assert.equal(data.events, expectedEvents);
  assert.deepEqual(data.errors, []);
  assert.equal(data.warnings.length, warnings);
  return data.warnings;
}
// Run the published examples as one workflow. A batch that is valid for a
// different plan would make the instructions fail on a fresh checkout.
function documentedCommands() {
  const blocks = (file) =>
    Array.from(
      readFileSync(file, "utf8")
        .replaceAll("\r\n", "\n")
        .matchAll(/^\x60{3}yaml\n([\s\S]*?)^\x60{3}/gm),
      (match) => match[1],
    );
  const snippets = blocks("docs/getting-started.md").slice(0, 3);
  assert.deepEqual(blocks("README.md").slice(1, 4), snippets);
  const [plan, settings, event] = snippets;
  const root = join(tmp, "documented commands");
  const config = join(root, "opentp.cli.yaml");
  const login = join(root, "events/auth/login_click.yaml");
  mkdirSync(join(root, "events/auth"), { recursive: true });
  writeFileSync(join(root, "opentp.yaml"), plan);
  writeFileSync(config, settings);
  writeFileSync(login, event);
  report(root, 1);

  const [keygen, wrong, fixed] = blocks("docs/fix.md");
  writeFileSync(config, keygen);
  writeFileSync(login, wrong);
  run(0, ["fix"], root);
  assert.equal(readFileSync(login, "utf8"), fixed);

  const misplaced = join(root, "events/old.yml");
  writeFileSync(misplaced, "event: [");
  const [warning] = report(root, 1, 1);
  assert.equal(warning.rule, "unmatchedEventPath");
  assert.equal(warning.event, "old.yml");
  const unchanged = snapshot(root);
  const strict = run(1, ["fix", "--fail-on", "unmatchedEventPath", "--json"], root);
  const result = JSON.parse(strict.stdout);
  assert.deepEqual(result.errors, [{ ...warning, severity: "error" }]);
  assert.deepEqual(result.warnings, []);
  assert.deepEqual(snapshot(root), unchanged);
  rmSync(misplaced);

  writeFileSync(config, settings);
  writeFileSync(join(root, "task.yaml"), blocks("docs/import.md")[0]);
  const before = snapshot(root);
  run(0, ["import", "task.yaml", "--dry-run"], root);
  assert.deepEqual(snapshot(root), before);
  run(0, ["import", "task.yaml"], root);
  report(root, 3);
  writeFileSync(config, blocks("docs/config.md")[0]);
  run(0, ["generate"], root);
  const exported = (name) => JSON.parse(readFileSync(join(root, "build", name), "utf8")).events;
  assert.equal(exported("tracking-plan.json").length, 3);
  assert.equal(exported("auth-web.json").length, 1);
}

try {
  documentedCommands();
  const valid = "tests/data/coverage-valid";
  report(valid, 4);
  assert.match(run(0, ["validate", "--root", valid]).output, /All events are valid count=4\s*$/);
  assert.match(
    run(1, ["validate", "--root", "tests/data/coverage-invalid"]).output,
    /Validation failed errorCount=/,
  );
  run(2, ["valdiate", "--root", valid]);
  const overlap = ["validate", "--root", "tests/data/overlap"];
  assert.match(run(0, overlap).output, /All events are valid warnings=4 count=12\s*$/);
  assert.match(
    run(1, [...overlap, "--fail-on", "overlap"]).output,
    /Validation failed errorCount=4 warningCount=0 eventCount=12\s*$/,
  );
  report("tests/data/application", 2);
  run(2, ["fix", "--root", "tests/data/application"]);

  const source = "tests/data/migrate-2026-01";
  const plan = join(tmp, "migrate");
  cpSync(source, plan, { recursive: true });
  assert.match(run(2, ["validate", "--root", plan]).output, /Run "opentp migrate"/);
  const prior = snapshot(plan);
  const blocked = JSON.parse(run(1, ["migrate", "--json", "--root", plan]).stdout);
  assert.equal(blocked.summary.written, false);
  assert.equal(blocked.presenceChanges.length, 17);
  assert.match(blocked.errors[0].message, /--accept-required-values/);
  assert.deepEqual(snapshot(plan), prior);
  run(0, ["migrate", "--accept-required-values", "--root", plan]);
  const expected = snapshot(`${source}.expected`);
  assert.deepEqual(snapshot(plan), expected);
  report(plan, 3, 1);
  assert.match(run(0, ["migrate", "--root", plan]).output, /Nothing to migrate/);
  run(0, ["migrate", "--check", "--root", plan]);
  assert.deepEqual(snapshot(plan), expected);

  const dest = join(tmp, "out.json");
  const generate = ["generate", "json", "--root", valid];
  const piped = run(0, generate).stdout;
  run(0, [...generate, "-o", dest]);
  assert.deepEqual(Buffer.from(piped), readFileSync(dest));
  execFileSync(process.execPath, ["tests/mcp-smoke.mjs", binary, "mcp", "--root", valid], {
    env,
    stdio: "inherit",
  });

  // Running in an untrusted plan must not preload a script or read .env.
  cpSync(valid, join(tmp, "plan"), { recursive: true });
  writeFileSync(join(tmp, "bunfig.toml"), 'preload = ["./preload.js"]\n');
  writeFileSync(join(tmp, "preload.js"), 'require("node:fs").writeFileSync("preload-ran", "x");\n');
  writeFileSync(join(tmp, ".env"), "OPENTP_LOG_LEVEL=bogus\n");
  run(0, ["validate", "--root", "plan"], tmp);
  assert.ok(!existsSync(join(tmp, "preload-ran")));

  if (examples) {
    report(join(examples, "simple"), 1);
    report(join(examples, "full"), 5);
    const warnings = report(join(examples, "extensions"), 1, 2);
    const names = warnings.map((w) => {
      assert.equal(w.rule, "unknownCheck");
      const [, id] = w.message.match(/^Unknown check '(mytool\.[^']+)'/);
      return id;
    });
    assert.equal(new Set(names).size, 2);
    console.log("Spec examples verified");
  }
  console.log("Release smoke tests passed");
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
