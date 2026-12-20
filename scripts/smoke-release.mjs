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
const specCommit = process.argv[4];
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

// Read the release inputs from immutable Git objects, never from a moving
// branch. Run both upgrade routes on disposable copies with the built binary.
function specHistory() {
  const repo = resolve(examples, "..");
  const git = (...args) => execFileSync("git", ["-C", repo, ...args]);
  const rev = (ref) => git("rev-parse", `${ref}^{commit}`).toString().trim();
  assert.equal(rev("HEAD"), specCommit);
  assert.deepEqual(snapshot(join(repo, "schemas")), snapshot(resolve("schemas/spec-2026-12")));
  assert.ok(
    readFileSync(join(repo, "conformance/cases.json")).equals(
      readFileSync("tests/data/spec-2026-12.json"),
    ),
    "The bundled conformance cases differ from the pinned specification",
  );
  report(join(examples, "path-only"), 1);
  report(join(examples,"orchard"),5);
  report(join(examples,"labels"),1);
  const tags = {
    "2026-11":"07a07ce8f05ffd08101141076f1b46b1d5f7480f",
    "2026-01": "27b1a4c6eeb32c8bc8ba07ed6fb0d95d13b5a740",
    "2026-09": "202598b86e87cf3a67d21ae71d46aab3a84fb9d4",
  };
  for (const [tag, commit] of Object.entries(tags)) {
    assert.equal(rev(`refs/tags/${tag}`), commit);
    const root = join(tmp, tag);
    mkdirSync(root);
    // Git Bash tar cannot use a native Windows path with -C. Let Node set
    // the working directory and preserve the original bytes on every runner.
    execFileSync("tar", ["-xf", "-"], {
      cwd: root,
      input: git(
        "-c",
        "core.autocrlf=false",
        "archive",
        "--format=tar",
        commit,
        "schemas",
        "examples",
      ),
    });
    if (tag === "2026-09") {
      assert.deepEqual(snapshot(join(root, "schemas")), snapshot(resolve("schemas/spec")));
    }
    if (tag === "2026-11") {
      assert.deepEqual(snapshot(join(root, "schemas")), snapshot(resolve("schemas/spec-2026-11")));
      assert.deepEqual(git("show",commit+":conformance/cases.json"),readFileSync("tests/data/spec-2026-11.json"));
    }
    for (const name of readdirSync(join(root,"examples"))) {
      const source=join(root,"examples",name);
      if (!existsSync(join(source,"opentp.yaml"))) continue;
      const direct=join(tmp,`december-${tag}-${name}`);
      cpSync(source,direct,{recursive:true});
      const args=["migrate","--json","--to","2026-12"];
      if(tag==="2026-01"&&name==="full") args.push("--accept-required-values");
      const prior=snapshot(direct);
      const review=JSON.parse(run(0,[...args,"--dry-run"],direct).stdout);
      assert.equal(review.summary.ready,true);
      assert.deepEqual(snapshot(direct),prior);
      const apply=JSON.parse(run(0,[...args,"--expect-preview",review.previewId],direct).stdout);
      assert.equal(apply.summary.written,true);
      report(direct,name==="full"?5:1,name!=="extensions"?0:tag==="2026-01"?3:2);
      const migrated=snapshot(direct);
      assert.equal(JSON.parse(run(0,["migrate","--json","--to","2026-12","--check"],direct).stdout).summary.changed,0);
      assert.deepEqual(snapshot(direct),migrated);
      if (tag !== "2026-11") upgradeExample(source, tag, name);
    }
  }
  console.log("Three bundles, shared cases and all historical upgrades verified");
}

function upgradeExample(root, tag, name) {
  const migrate = (status, ...flags) =>
    JSON.parse(run(status, ["migrate", "--json", ...flags], root).stdout);
  const target = ["--to", "2026-11"];
  const before = snapshot(root);
  const staged = join(tmp, `staged-${tag}-${name}`);
  cpSync(root, staged, { recursive: true });
  const approval = [];
  if (tag === "2026-01" && name === "full") {
    const blocked = migrate(1, ...target);
    assert.equal(blocked.summary.written, false);
    assert.equal(blocked.summary.ready, false);
    assert.equal(blocked.presenceChanges.length, 1);
    assert.equal(blocked.presenceChanges[0].field, "dimension_1");
    assert.deepEqual(blocked.presenceChanges[0].targets, ["web", "ios", "android"]);
    assert.deepEqual(snapshot(root), before);
    approval.push("--accept-required-values");
  }
  if (tag === "2026-01") run(0, ["migrate", ...approval], staged);
  const count = name === "full" ? 5 : 1;
  const warnings = name !== "extensions" ? 0 : tag === "2026-01" ? 3 : 2;
  report(staged, count, warnings);
  const baseline = JSON.parse(run(0, ["generate", "json"], staged).stdout);
  assert.equal(baseline.opentp, "2026-09");

  const preview = migrate(0, ...target, ...approval, "--dry-run");
  assert.equal(preview.summary.from, tag);
  assert.equal(preview.summary.ready, true);
  assert.equal(preview.summary.written, false);
  assert.equal(preview.summary.changed, Object.keys(before).length);
  assert.deepEqual(snapshot(root), before);
  const applied = migrate(0, ...target, ...approval);
  assert.equal(applied.summary.written, true);
  assert.deepEqual(applied.inventory, preview.inventory);
  report(root, count, warnings);
  const exported = JSON.parse(run(0, ["generate", "json"], root).stdout);
  assert.deepEqual(exported, { ...baseline, opentp: "2026-11" });
  const after = snapshot(root);
  if (tag === "2026-01") {
    const second = JSON.parse(run(0, ["migrate", "--json", ...target], staged).stdout);
    const stagedFiles = snapshot(staged);
    const created = name === "extensions";
    assert.equal(applied.created.length, Number(created));
    assert.equal(
      applied.warnings.some((w) => w.path === "cli"),
      false,
    );
    assert.equal(
      second.warnings.some((w) => w.path === "cli"),
      false,
    );
    if (created) {
      const key = Object.keys(stagedFiles).find((path) => path.endsWith("opentp.cli.yaml"));
      assert.ok(stagedFiles[key].includes('cli: ">=0.18 <0.19"'));
    }
    assert.deepEqual(after, stagedFiles);
  } else {
    for (const [path, data] of Object.entries(before)) {
      assert.equal(after[path], data.replace("opentp: 2026-09", "opentp: 2026-11"));
    }
  }
  const repeat = migrate(0, ...target, "--check");
  assert.equal(repeat.summary.changed, 0);
  assert.equal(repeat.summary.created, 0);
  assert.deepEqual(snapshot(root), after);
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
  const snippets = blocks("docs/getting-started.md").slice(1, 4);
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
  const scope = ["--target", "web"];
  const eventKey = "auth::login_click";
  const site = ["generate", "site", "--offline", "-o", "dist/index.html"];
  run(0, site, root);
  run(0, [...site, "--check"], root);
  assert.match(readFileSync(join(root, "dist/index.html"), "utf8"), /auth::login_click/);
  const expected = JSON.parse(run(0, ["generate", "json", ...scope], root).stdout);
  const view = expected.events[0];
  assert.equal(view.key, eventKey);
  assert.deepEqual(view.taxonomy, {
    area: "auth",
    event: "login_click",
    action: "User clicks the login button",
  });
  assert.deepEqual(Object.keys(view.payload), ["web"]);
  assert.equal(view.payload.web.version, null);
  assert.equal(view.payload.web.fields.event_name.required, true);
  assert.equal(view.payload.web.fields.auth_method.required, true);
  assert.equal(view.payload.web.fields.dimension_1.required, false);
  assert.ok(!("effectivePayload" in view));
  const history = JSON.parse(run(0, ["generate", "json", "--full", ...scope], root).stdout);
  assert.deepEqual(Object.keys(history.events[0].effectivePayload), ["web", "ios", "android"]);
  const hit = join(tmp, "hit.json");
  writeFileSync(hit, JSON.stringify({ event_name: "login_click", auth_method: "email" }));
  const matched = JSON.parse(
    run(0, ["match", hit, ...scope, "--expect", eventKey, "--json"], root).stdout,
  );
  assert.equal(matched.outcome, "matched");
  assert.equal(matched.expectationMet, true);
  assert.equal(matched.matches.length, 1);
  assert.equal(matched.matches[0].key, eventKey);
  assert.equal(
    JSON.parse(run(0, ["overlap", "--event", eventKey, "--json"], root).stdout).keyPairs,
    0,
  );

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
  const old = join(tmp, "before import");
  cpSync(root, old, { recursive: true });
  run(0, ["import", "task.yaml", "--dry-run"], root);
  assert.deepEqual(snapshot(root), before);
  run(0, ["import", "task.yaml"], root);
  report(root, 3);
  const impact = JSON.parse(run(0, ["diff", "--base-dir", old, "--json"], root).stdout);
  assert.equal(impact.summary.affectedEvents, 2);
  assert.equal(impact.changes.filter((c) => c.kind === "eventAdded").length, 2);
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

  if (specCommit) specHistory();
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
