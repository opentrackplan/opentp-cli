// Consume the generated TypeScript modules as an application would.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [binary, examples, compiler] = process.argv.slice(2);
if (!binary || !examples)
  throw Error("Usage: node tests/compat/generated.mjs <executable> <spec examples> [tsc]");
const out = mkdtempSync(join(tmpdir(), "opentp-exports-"));
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));
const files = [];

async function generate(root, target) {
  const code = execFileSync(
    resolve(binary),
    ["generate", "ts", "--root", root, "--target", target],
    {
      encoding: "utf8",
      env,
      timeout: 10000,
    },
  );
  assert.doesNotMatch(code, /^import\s/m);
  const file = join(out, `module-${files.length}.mts`);
  writeFileSync(file, code);
  files.push(file);
  const module = await import(pathToFileURL(file));
  assert.equal(typeof module.createAnalytics, "function");
  return module;
}

try {
  const generic = await generate(join(examples, "path-only"), "web");
  const calls = [];
  generic.createAnalytics({ send: (...args) => calls.push(args) }).auth.login();
  assert.deepEqual(calls.pop(), ["auth::login", { event_name: "login" }]);

  const web = await generate("tests/data/tracker", "web");
  const tracker = { trackSelfDescribingEvent: (hit) => calls.push(hit) };
  const schema = "iglu:com.acme/event/jsonschema/1-0-0";
  const login = { schema, data: { event_name: "login" } };
  web.trackAuthLogin(tracker);
  assert.deepEqual(calls.pop(), { event: login });
  web.createAnalytics(tracker).auth.login({ authMethod: "email", dimension_1: "business" });
  assert.deepEqual(calls.pop(), {
    event: { schema, data: { event_name: "login", auth_method: "email" } },
    context: [
      { schema: "iglu:com.acme/dimensions/jsonschema/1-0-0", data: { dimension_1: "business" } },
    ],
  });

  for (const api of ["v2", "v3"]) {
    web.trackAuthLogin(web.jsTag((...args) => calls.push(args), api));
    assert.deepEqual(calls.pop(), [
      "trackSelfDescribingEvent",
      ...(api === "v2" ? [login, []] : [{ event: login }]),
    ]);
  }
  const ios = await generate("tests/data/tracker", "ios");
  ios.createAnalytics(tracker).onboarding.stepView({ stepIndex: 0, deviceIsWebview: false });
  assert.deepEqual(calls.pop(), {
    event: { schema, data: { event_name: "onboarding_step_view", step_index: 0 } },
    context: [
      { schema: "iglu:com.acme/mobile_context/jsonschema/1-0-0", data: { isWebview: false } },
    ],
  });
  assert.deepEqual(calls, []);

  if (compiler) {
    execFileSync(
      compiler.includes("/") || compiler.includes("\\") ? resolve(compiler) : compiler,
      ["--strict", "--noEmit", "--target", "ES2020", "--skipLibCheck", ...files],
      {
        cwd: out,
        env,
        stdio: "inherit",
        timeout: 30000,
      },
    );
  }
  console.log("Generated TypeScript verified with generic and Snowplow trackers");
} finally {
  rmSync(out, { recursive: true, force: true });
}
