// Run only after startup.mjs has verified the published 0.17.0 asset.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { cliEnv, write } from "./service.mjs";

const [candidate, control] = process.argv.slice(2).map((p) => resolve(p));
const temp = mkdtempSync(join(tmpdir(), "OpenTP upgrade "));
function run(exe, cwd, args, status = 0) {
  const res = spawnSync(exe, args, {
    cwd,
    env: cliEnv,
    encoding: "utf8",
    input: '{"action":"view"}',
    timeout: 15000,
  });
  assert.equal(res.status, status, JSON.stringify(args) + " " + res.stderr);
  return res.stdout;
}
try {
  for (const spec of ["2026-09", "2026-11"]) {
    const base = join(temp, spec, "base"),
      head = join(temp, spec, "head");
    const app = join(temp, spec, "app");
    const settings = (root, cli) =>
      write(root, "opentp.cli.yaml", {
        opentp: spec,
        ...(cli ? { cli } : {}),
        generate: { run: [{ generator: "json", output: "export.json" }] },
      });
    const validate = ["validate", "--offline", "--json"];
    const diff = ["diff", "--base-dir", base, "--json"];
    for (const root of [base, head]) {
      write(root, "opentp.yaml", {
        opentp: spec,
        info: { title: "Test", version: "1" },
        spec: {
          paths: { events: { root: "/events", template: "{event}.yaml" } },
          events: {
            taxonomy: { event: { title: "Event", type: "string", required: true } },
            payload: { targets: { all: ["web"] }, schema: { action: { type: "string" } } },
          },
        },
      });
      write(root, "events/view.yaml", {
        opentp: spec,
        event: { key: "view", taxonomy: {}, payload: { schema: { action: { value: "view" } } } },
      });
    }
    for (const [pin, old, next] of [
      ["", 0, 0],
      ["0.17.0", 0, 2],
      ["^0.17.0", 0, 2],
      [">=0.17 <0.18", 0, 2],
      ["0.18.0", 2, 0],
      [">=0.17.0 <0.19", 0, 0],
      ["0.17.0 || 0.18.0", 0, 0],
      ["^0.15.0", 2, 2],
    ]) {
      settings(head, pin);
      const file = join(head, "opentp.cli.yaml");
      const prior = readFileSync(file, "utf8");
      run(control, head, validate, old);
      run(candidate, head, validate, next);
      assert.equal(readFileSync(file, "utf8"), prior);
    }
    const original = ">=0.17 <0.18",
      bridge = "0.17.0 || 0.18.0",
      latest = ">=0.18 <0.19";
    settings(base, original);
    settings(head, bridge);
    run(control, head, diff);
    run(candidate, head, diff, 2);
    settings(base, bridge);
    settings(head, original);
    run(candidate, head, diff, 2);
    settings(head, bridge);
    assert.equal(run(candidate, head, validate), run(control, head, validate));
    const hit = ["match", "-", "--target", "web", "--json", "--expect", "view"];
    assert.equal(run(candidate, head, hit), run(control, head, hit));
    assert.equal(run(candidate, head, diff), run(control, head, diff));
    run(control, head, ["generate", "--offline"]);
    run(candidate, head, ["generate", "--offline", "--check"]);
    write(app, "opentp.cli.yaml", { opentp: spec, plan: "../head", cli: original });
    run(candidate, app, validate, 2);
    run(control, app, validate);
    write(app, "opentp.cli.yaml", { opentp: spec, plan: "../head", cli: bridge });
    run(candidate, app, validate);
    run(control, app, validate);
    settings(head, latest);
    run(candidate, head, diff);
    run(control, head, diff, 2);
    run(control, app, validate, 2);
    run(candidate, head, ["generate", "site", "--offline", "-o", "index.html"]);
    settings(head, original);
    run(control, head, validate);
    run(control, head, ["generate", "--offline", "--check"]);
  }
  console.log("Both profiles, pin bridge, application settings, exact validation and rollback passed.");
} finally {
  rmSync(temp, { recursive: true, force: true });
}
