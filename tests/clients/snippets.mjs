// Process-level checks for the local reference. Only generated calls may leave this endpoint.
import assert from "node:assert/strict";
import { cpSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { serve, write } from "../compat/service.mjs";

const binary = process.argv[2];
const root = mkdtempSync(join(tmpdir(), "opentp-client-"));
cpSync(new URL("./plan", import.meta.url), root, { recursive: true });
const file = "events/auth/login.yaml";
const read = (path) => readFileSync(join(root, path), "utf8");
const login = read(file);
const settings = read("opentp.cli.yaml");
const plan = read("opentp.yaml");
const secret = "PRIVATE_REFERENCE_VALUE_841";
const hidden = new RegExp(
  [secret, "iglu:", "opentp.cli.yaml", "example.invalid", "events/auth/"].join("|"),
  "i",
);
const server = await serve(binary, root);
async function request(path, status = 200, init) {
  const res = await fetch(server.address + "/api/" + path, init);
  const bytes = await res.text();
  assert.doesNotMatch(bytes, hidden);
  assert.equal(res.status, status, path + " " + bytes.slice(0, 500));
  assert.equal(res.headers.get("cache-control"), "no-store");
  return JSON.parse(bytes);
}
const revision = async () => (await request("status")).generation;
async function example(opts = {}, status = 200, init) {
  const args = { key: "auth::login", target: "android", ...opts };
  if (!("generation" in args)) args.generation = await revision();
  return request("snippet?" + new URLSearchParams(args), status, init);
}

try {
  const g = await revision();
  const kotlin = await example();
  assert.deepEqual(kotlin, {
    generation: g,
    key: "auth::login",
    target: "android",
    version: "v2",
    status: "ready",
    language: "kotlin",
    preferred: true,
    run: 3,
    runs: [3],
    code: "analytics.auth.login(authMethod = AuthMethod.EMAIL)",
    imports: ["import opentp.generated.Analytics.AuthLogin.AuthMethod"],
  });
  assert.equal((await example({ target: "ios" })).code, "analytics.auth.login(authMethod: .email)");
  assert.equal((await example({ target: "web" })).code, 'analytics.auth.login({ authMethod: "email" })');
  const swift = await example({ key: "onboarding::step_view", language: "swift" });
  assert.equal(swift.version, null);
  assert.equal(swift.run, undefined);
  assert.match(swift.code, /stepIndex: Int64\(0\), isTrial: false/);
  await example({ generation: -1 }, 409);
  await request("snippet?target=android&key=auth%3A%3Alogin", 409);
  await example({ key: "unknown" }, 404);
  await example({ key: "onboarding::step_view", target: "web" }, 400);
  for (const opt of [
    { language: "java" },
    { target: "mobile" },
    { file: secret },
    { output: secret },
    { run: "-1" },
    { run: 1 },
    { run: 4 },
    { run: 2, language: "ts" },
    { version: "v1" },
    { package: secret },
    { body: secret },
  ]) {
    await example(opt, 400);
  }
  await example({}, 403, { headers: { origin: "https://example.invalid" } });
  await example({}, 405, { method: "POST" });

  write(root, "opentp.cli.yaml", "opentp: 2026-11\ntracker: {type: amplitude}\n");
  for (const language of ["ts", "kotlin", "swift"]) {
    const unsupported = await example({ language });
    assert.equal(unsupported.status, "unsupportedBinding");
    assert.ok(!("code" in unsupported || "imports" in unsupported));
  }
  write(root, "opentp.cli.yaml", settings);

  const alias = login.replace("key: auth::login", "key: auth::login\n  aliases: [{key: older}]");
  write(root, file, alias);
  assert.equal((await example({ key: "older" })).key, "auth::login");
  await example({ generation: g }, 409);
  const extra =
    "    - {generator: kotlin, target: android, package: test.secondary, events: {area: auth}, output: client.kt}\n";
  const excluded =
    "    - {generator: kotlin, target: android, package: test.hidden, events: {area: onboarding}, output: other.kt}\n";
  const template = `    - {generator: template, file: ${secret}, output: template.txt}\n`;
  write(root, "opentp.cli.yaml", settings + extra + excluded + template);
  const choose = await example();
  assert.deepEqual(choose.runs, [3, 5]);
  assert.equal(choose.status, "chooseRun");
  assert.ok(!choose.code);
  await example({ run: 6 }, 400);
  await example({ run: 7 }, 400);
  assert.deepEqual((await example({ run: 5 })).imports, [
    "import test.secondary.Analytics.AuthLogin.AuthMethod",
  ]);
  const conflict = "events/more/login.yaml";
  write(root, conflict, login.replace("auth::login", "auth.login"));
  assert.equal((await example({ run: 3 })).status, "invalidSymbols");
  assert.equal((await example({ run: 5 })).status, "ready");
  rmSync(join(root, conflict));
  write(root, "opentp.cli.yaml", settings);

  // Protected fields, provider values and literals cannot become examples.
  const optional = login.replace("dimension_1: {}", `dimension_1: {pii: {kind: id}, example: ${secret}}`);
  write(root, file, optional);
  assert.equal((await example()).code, kotlin.code);
  write(root, file, optional.replace("pii:", "required: true, pii:"));
  for (const language of ["ts", "kotlin", "swift"]) {
    const withheld = await example({ language });
    assert.equal(withheld.status, "protectedInput");
    assert.ok(!("code" in withheld || "imports" in withheld || "fields" in withheld));
  }
  write(root, file, login);
  write(root, "opentp.yaml", plan.replace("type: array, items", "type: array, pii: {kind: id}, items"));
  const mobile = "events/onboarding/step_view.yaml";
  const step = read(mobile);
  write(root, mobile, step.replace("methods: {}", "methods: {required: true}"));
  assert.equal((await example({ key: "onboarding::step_view" })).status, "protectedInput");
  write(
    root,
    mobile,
    step.replace("methods: {}", "methods: {required: true, minItems: 2, uniqueItems: true}"),
  );
  write(root, "opentp.yaml", plan);
  assert.match(
    (await example({ key: "onboarding::step_view", language: "ts" })).code,
    /methods: \["\w+",\s*"\w+"\]/,
  );
  write(root, "opentp.yaml", plan.replace("items: {type: string, dict: methods}", "items: {type: string, minLength: 3}"));
  const arrayCall = await example({ key: "onboarding::step_view", language: "ts" });
  assert.match(arrayCall.code, /methods: \["example",\s*"xxx"\]/);
  write(root, "opentp.yaml", plan);
  write(root, mobile, step);
  write(
    root,
    file,
    login.replace("dimension_1: {}", () => "dimension_1: {required: true, pattern: '^ZZZ$'}"),
  );
  const missing = await example();
  assert.equal(missing.status, "noSafeExample");
  assert.deepEqual(missing.fields, ["dimension_1"]);
  assert.ok(!("code" in missing || "imports" in missing));
  write(
    root,
    "opentp.cli.yaml",
    settings + `checks:\n  bindings:\n    external: {webhook: {url: https://example.invalid/${secret}}}\n`,
  );
  write(
    root,
    file,
    login.replace(
      "dimension_1: {}",
      `dimension_1: {required: true, example: ${secret}, checks: {external: {}}}`,
    ),
  );
  assert.equal((await example()).status, "noSafeExample");
  write(root, "opentp.cli.yaml", settings);
  write(root, file, login.replace("dimension_1: {}", "dimension_1: {example: blue}"));
  assert.match((await example()).code, /experimentGroup = "blue"/);
  write(root, file, login.replace("dimension_1: {}", "dimension_1: {example: " + "x".repeat(16380) + "}"));
  assert.equal((await example()).status, "tooLarge");
  write(root, file, "event: [");
  await example({ generation: g }, 422);
  write(root, file, login);
  assert.equal((await example()).code, kotlin.code);
} finally {
  const logs = await server.stop();
  rmSync(root, { recursive: true, force: true });
  assert.doesNotMatch(logs, hidden);
}
console.log("Snippet selection, revision guards, local examples and privacy passed");
