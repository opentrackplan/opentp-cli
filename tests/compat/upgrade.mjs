// Run only after startup.mjs has verified the published 0.17.0 asset.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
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
  // The November API used a separate native enum for each event. Upgrade
  // the plan and consumer pin independently and replay the logical calls.
  const shared = join(temp, "shared");
  const app = join(temp, "consumer");
  cpSync(resolve("tests/data/december/migration/before"), shared, {recursive: true});
  const settings = (spec) => write(app, "opentp.cli.yaml", {
    opentp: spec, plan: "../shared", cli: "0.17.0 || 0.18.0",
  });
  settings("2026-11");
  const client = (exe, lang) => run(exe, app, ["generate", lang, "--target", "android", "--offline"]);
  const earlier = {};
  for (const lang of ["ts", "kotlin", "swift"]) {
    earlier[lang] = client(control, lang);
    assert.equal(client(candidate, lang), earlier[lang], lang);
  }
  const migrate = ["migrate", "--to", "2026-12", "--json"];
  const review = JSON.parse(run(candidate, shared, [...migrate, "--dry-run"]));
  assert.ok(review.previewId);
  run(candidate, shared, [...migrate, "--expect-preview", review.previewId]);
  run(candidate, app, ["validate", "--offline"], 2);
  settings("2026-12");
  run(control, app, ["validate", "--offline"], 2);
  run(candidate, app, ["validate", "--offline"]);
  for (const lang of ["kotlin", "swift"]) {
    const current = client(candidate, lang);
    assert.equal(earlier[lang].match(/enum (?:class )?AuthMethod\b/g)?.length, 2);
    assert.equal(current.match(/enum (?:class )?AuthMethod\b/g)?.length, 1);
    assert.equal(current.match(/authMethod: Types\.AuthMethod/g)?.length, 2);
  }
  const latest = client(candidate, "ts");
  assert.equal(latest.match(/^export type AuthMethod = /gm)?.length, 1);
  for (const [file, text] of [["before.mts", earlier.ts], ["after.mts", latest]]) {
    write(temp, file, text);
    const {createAnalytics} = await import(pathToFileURL(join(temp, file)).href);
    const hits = [];
    const analytics = createAnalytics({send(key, payload) {hits.push({key, payload})}});
    for (const authMethod of ["email", "google", "apple"]) {
      analytics.auth.login({authMethod});
      analytics.auth.signup({authMethod});
    }
    assert.deepEqual(hits, ["email", "google", "apple"].flatMap((auth_method) => [
      {key:"auth::login", payload:{application_id:"shop", event_name:"login", auth_method}},
      {key:"auth::signup", payload:{application_id:"shop", event_name:"sign_up", auth_method}},
    ]));
  }
  console.log("Three profiles, pin bridge, application settings, migration, recorded calls and rollback passed.");
} finally {
  rmSync(temp, { recursive: true, force: true });
}
