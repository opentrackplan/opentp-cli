// Check the complete, portable file. Use only a temporary public fixture.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cliEnv, write } from "./service.mjs";

const source = fileURLToPath(new URL("../data/silver/plan", import.meta.url));
export const title = "Sale </script><img src=x onerror=alert(1)> & \u2028\u2029 🦀";
const forbidden = "INTERNAL_X94_PRIVATE";
const data = (html) =>
  JSON.parse(html.match(/<script id="plan" type="application\/json">([^<]+)<\/script>/)[1]);
const sha = (s, format = "hex") => createHash("sha256").update(s).digest(format);
export function setup(binary) {
  const temp = mkdtempSync(join(tmpdir(), "opentp offline "));
  const root = join(temp, "work tree");
  cpSync(source, root, { recursive: true });
  const get = (name) => readFileSync(join(root, name), "utf8");
  const change = (name, a, b) => {
    const s = get(name);
    assert.ok(s.includes(a));
    write(
      root,
      name,
      s.replace(a, () => b),
    );
  };
  change(
    "opentp.yaml",
    "Silver coverage",
    JSON.stringify(title).replaceAll("\u2028", "\\u2028").replaceAll("\u2029", "\\u2029"),
  );
  change(
    "opentp.yaml",
    "type: string, minLength: 1",
    `type: string, minLength: 1, example: ${forbidden}_example, description: ${forbidden}_note, pii: {}, x-sample: ${forbidden}_extension`,
  );
  change("opentp.yaml", "kind: {type: string}", `kind: {type: string, pattern: '^.*|${forbidden}_pattern$'}`);
  change("dictionaries/methods.yaml", "phone", forbidden + "_member");
  change("events/checkout/express.yaml", "value: express", "value: " + forbidden + "_fixed");
  change("events/checkout/pay.yaml", "kind: {}", `kind: {enum: [${forbidden}_enum]}`);
  change("events/auth/login.yaml", "Require the application session", forbidden + "_description");
  const runs = `opentp: 2026-11
checks:
  bindings:
    external-proof:
      webhook: {url: "https://example.com/${forbidden}_endpoint", headers: {Token: "${forbidden}_secret"}}
generate:
  run:
    - {generator: json, output: out/json.txt}
    - {generator: site, output: out/reference.html, target: web, events: {area: auth}}
`;
  write(root, "opentp.cli.yaml", runs);
  function run(args = [], status = 0) {
    const result = spawnSync(resolve(binary), ["generate", ...args, "--offline"], {
      cwd: root,
      env: { ...cliEnv, SECRET: forbidden + "_env" },
      encoding: "utf8",
      maxBuffer: 40 * 1024 * 1024,
    });
    assert.equal(result.status, status, JSON.stringify(args) + " " + result.stderr);
    return result;
  }
  return {
    temp,
    root,
    run,
    get,
    runs,
    change,
    dispose: () => rmSync(temp, { recursive: true, force: true }),
  };
}

function verify(binary) {
  const { temp, root, run, get, runs, change, dispose } = setup(binary);
  try {
    const html = run(["site"]).stdout;
    assert.ok(html.endsWith("</html>\n"));
    assert.equal(html, run(["site"]).stdout);
    assert.equal(html.match(/^<script\b/gm).length, 2);
    for (const text of [
      forbidden,
      temp,
      root,
      "/api/",
      "<img src=x",
      "unsafe-eval",
      "unsafe-inline",
      "sourceMappingURL",
      "</script><img",
      "events/auth/login.yaml",
    ])
      assert.ok(!html.includes(text), text);
    for (const raw of [
      "\\u003c",
      "\\u003e",
      "\\u0026",
      "\\u2028",
      "\\u2029",
      "default-src 'none'",
      "connect-src 'none'",
    ])
      assert.ok(html.includes(raw), raw);
    for (const tag of ["style", "script"]) {
      const match = html.match(new RegExp(`<${tag}>([\\s\\S]*?)</${tag}>`));
      assert.ok(html.includes("'sha256-" + sha(match[1], "base64") + "'"));
    }
    const { info, events } = data(html);
    assert.equal(info.title, title);
    assert.equal(events.length, 7);
    assert.equal(events.find((e) => e.entry.key === "legacy::ping").entry.status, "deprecated");
    const auth = events.find((e) => e.entry.key === "auth::login");
    assert.deepEqual(auth.entry.taxonomy, { area: "auth", action: "login" });
    for (const p of auth.payload) {
      assert.equal(p.versions.length, 2);
      assert.equal(p.versions.find((v) => v.name === "v1").deprecated, true);
      const fields = p.versions.find((v) => v.current).fields;
      assert.deepEqual(fields.find((f) => f.name === "method").dictionary, {
        name: "methods",
        kind: "string",
      });
      assert.ok(fields.find((f) => f.name === "user_id").protected);
      assert.ok(fields.find((f) => f.name === "session_id").required);
    }
    assert.equal(data(run(["site", "--taxonomy", "area=absent"]).stdout).events.length, 0);
    const opts = ["site", "--target", "web", "--taxonomy", "area=auth"];
    const filtered = run(opts).stdout;
    assert.equal(data(filtered).events.length, 1);
    assert.equal(data(filtered).events[0].entry.id, auth.entry.id);
    assert.deepEqual(
      data(filtered).events[0].payload.map((p) => p.target.name),
      ["web"],
    );
    assert.ok(!filtered.includes("catalog::search"));
    const path = "out/reference.html",
      dest = join(root, path);
    run([...opts, "--check", "-o", path], 1);
    assert.ok(!existsSync(join(root, "out")));
    run(["--check"], 1);
    assert.ok(!existsSync(join(root, "out")));
    run();
    assert.equal(get(path), filtered);
    const mtime = statSync(dest, { bigint: true }).mtimeNs;
    run(["--check"]);
    run([...opts, "-o", path, "--check"]);
    assert.equal(statSync(dest, { bigint: true }).mtimeNs, mtime);
    for (const changed of ["\ufeff" + filtered, filtered.slice(0, -1), filtered.replaceAll("\n", "\r\n")]) {
      writeFileSync(dest, changed);
      run(["--check"], 1);
      assert.equal(get(path), changed);
    }
    run(["site", "-o", path]);
    assert.equal(get(path), html);
    for (const bad of [
      ["--pretty"],
      ["--no-pretty"],
      ["--check"],
      ["--file", "opentp.yaml"],
      ["--package", "org.test"],
      ["--full"],
      ["--target", "absent"],
    ])
      run(["site", ...bad], 2);
    for (const bad of ["file: opentp.yaml", "pretty: false", "full: false", "package: org.test"]) {
      write(root, "opentp.cli.yaml", runs.replace("generator: site", `generator: site, ${bad}`));
      run([], 2);
    }
    for (const dest of ["out/json.txt", "../outside.html"]) {
      write(root, "opentp.cli.yaml", runs.replace(path, dest));
      run([], 2);
      assert.ok(!existsSync(join(temp, "outside.html")));
    }
    write(root, "opentp.cli.yaml", runs);
    // Invalid contracts outside the projection still fail full validation.
    change("events/catalog/search.yaml", "value: search", "value: 42");
    run(opts, 1);
    assert.equal(get(path), html);
    const clean = join(temp, "clean");
    cpSync(source, clean, { recursive: true });
    const bytes = run(["site", "--root", clean]).stdout;
    console.log("Offline reference SHA256", sha(bytes), Buffer.byteLength(bytes));
    if (process.argv[3]) writeFileSync(process.argv[3], sha(bytes) + "\n");
    console.log("Offline site contracts passed");
  } finally {
    dispose();
  }
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) verify(process.argv[2]);
