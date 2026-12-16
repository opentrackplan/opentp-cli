// Trusted plugins may opt into an existing runtime for host-specific APIs.
// Run entirely against a copied fixture, including the preload probes.
import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import {
  appendFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const [binary, bun] = process.argv.slice(2);
const root = mkdtempSync(join(tmpdir(), "opentp trusted plugin "));
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));

function plugin(dir, name, body, type = "module") {
  const path = join(root, dir, name);
  mkdirSync(path, { recursive: true });
  writeFileSync(join(path, "package.json"), JSON.stringify({ type }));
  writeFileSync(join(path, "index.js"), body);
}

function run(runtime, argv, extra = {}) {
  const result = spawnSync(resolve(binary), argv, {
    cwd: root,
    env: { ...env, OPENTP_PLUGIN_RUNTIME: runtime, ...extra },
    encoding: "utf8",
    timeout: 30000,
  });
  if (result.error) throw result.error;
  assert.equal(result.signal, null);
  assert.ok(!existsSync(join(root, "preloaded")));
  return result;
}

try {
  cpSync(resolve("tests/data/coverage-valid"), root, { recursive: true });
  writeFileSync(join(root, ".env"), "OPENTP_PROBE_SECRET=inherited\n");
  writeFileSync(join(root, "bunfig.toml"), 'preload = ["./preload.cjs"]\n');
  writeFileSync(join(root, "preload.cjs"), 'require("node:fs").writeFileSync("preloaded","yes")\n');
  appendFileSync(join(root, "opentp.cli.yaml"), "\ngenerate:\n  plugins: [formats]\n");
  plugin(
    "formats",
    "exporter",
    `
    import {createHash} from "node:crypto"
    import {writeFileSync} from "node:fs"
    import {setTimeout} from "node:timers/promises"
    console.log("module loaded")
    writeFileSync("loaded", "yes")
    export default {name:"exporter", async generate(ctx) {
      await setTimeout(1)
      if (process.env.OPENTP_PROBE_SECRET) throw Error("automatic environment load")
      if (!(ctx.dictionaries instanceof Map) || !Object.isFrozen(ctx.cliConfig)) throw Error("bad context")
      const value = ctx.effective(ctx.events[0])
      value.x = true
      if (ctx.effective(ctx.events[0]).x) throw Error("shared callback data")
      return {stdout: createHash("sha256").update(Buffer.from(String(ctx.events.length))).digest("hex")}
    }}
  `,
  );
  plugin(
    "rules",
    "override",
    `
    const {setTimeout} = require("node:timers/promises")
    let calls=0
    module.exports = {name:"pattern", async validate(value){
      await setTimeout(1)
      throw Error("rule failure "+(++calls))
    }}
  `,
    "commonjs",
  );
  plugin(
    "steps",
    "stable",
    `
    import { basename } from "node:path"
    export default { name:"lower", factory:()=>x=>basename("tmp/"+x.toLowerCase()) }
  `,
  );
  const denied = run("relative-path", ["generate", "exporter"]);
  assert.equal(denied.status, 2);
  assert.match(denied.stderr, /not loaded/);
  assert.doesNotMatch(denied.stderr, /OPENTP_PLUGIN_RUNTIME/);
  assert.ok(!existsSync(join(root, "loaded")));
  const bad = run("relative-path", ["generate", "exporter", "--allow-plugins"]);
  assert.equal(bad.status, 2);
  assert.match(bad.stderr, /OPENTP_PLUGIN_RUNTIME/);
  const unused = run("relative-path", ["validate", "--json"]);
  assert.equal(unused.status, 0, unused.stderr);
  for (const runtime of [process.execPath, ...(bun ? [resolve(bun)] : [])]) {
    const gen = run(runtime, ["generate", "exporter"], { OPENTP_ALLOW_PLUGINS: "1" });
    assert.equal(gen.status, 0, gen.stderr);
    assert.equal(gen.stdout, "4b227777d4dd1fc61c6f884f48641d02b4d121d3fd328cb08b5531fcacdabf8a");
    assert.match(gen.stderr, /module loaded/);
    assert.ok(existsSync(join(root, "loaded")));
    const rules = run(runtime, [
      "validate",
      "--json",
      "--external-rules",
      "rules",
      "--external-transforms",
      "steps",
    ]);
    assert.equal(rules.status, 1, rules.stderr);
    const report = JSON.parse(rules.stdout);
    assert.equal(report.events, 4);
    assert.ok(report.errors.some((e) => e.message.includes("rule failure 1")));
    assert.ok(report.errors.some((e) => e.message.includes("rule failure 2")));
    assert.ok(!report.errors.some((e) => e.message.includes("Key mismatch")));
    console.log("Optional plugin runtime verified", runtime);
  }
} finally {
  rmSync(root, { recursive: true, force: true });
}
