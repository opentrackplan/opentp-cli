// Real stdio LSP client. The catalog is served on loopback. The editor content
// provider returns the checked-in bytes for each canonical schema URL.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { createMessageConnection, StreamMessageReader, StreamMessageWriter } from "vscode-jsonrpc/node";

const catalog = JSON.parse(readFileSync("catalog.json", "utf8"));
const docs = new Map();
for (const path of ["spec", "spec-2026-11", "spec-2026-12", "editor", "."]) {
  const dir = resolve("../../schemas", path);
  for (const name of readdirSync(dir).filter((n) => n.endsWith(".json"))) {
    const value = readFileSync(join(dir, name), "utf8");
    const id = JSON.parse(value).$id;
    assert.ok(id.startsWith("https://opentp.dev/schemas/") && !docs.has(id));
    docs.set(id, value);
  }
}
function checkRefs(node, id) {
  if (node && typeof node === "object") {
    if (typeof node.$ref === "string")
      assert.ok(docs.has(new URL(node.$ref, id).href.split("#")[0]), node.$ref);
    for (const value of Object.values(node)) checkRefs(value, id);
  }
}
for (const [id, value] of docs) checkRefs(JSON.parse(value), id);
assert.deepEqual(
  catalog.schemas.flatMap((s) => s.fileMatch),
  ["opentp.yaml", "opentp.yml", "opentp.cli.yaml", "opentp.cli.yml"],
);
const [root, cli] = catalog.schemas;
const home = mkdtempSync(join(tmpdir(), "opentp-editor-"));
let online = true,
  requests = 0;
const server = createServer((req, res) => {
  assert.equal(req.url, "/catalog.json");
  requests++;
  res.writeHead(online ? 200 : 503, { "content-type": "application/json" });
  res.end(JSON.stringify(catalog));
});
server.listen(0, "127.0.0.1");
await once(server, "listening");
const url = "http://127.0.0.1:" + server.address().port + "/catalog.json";
const child = spawn(
  process.execPath,
  [resolve("node_modules/yaml-language-server/bin/yaml-language-server"), "--stdio"],
  {
    cwd: home,
    env: {
      HOME: home,
      USERPROFILE: home,
      XDG_CACHE_HOME: home,
      PATH: "",
      SystemRoot: process.env.SystemRoot,
    },
    stdio: ["pipe", "pipe", "inherit"],
  },
);
const client = createMessageConnection(
  new StreamMessageReader(child.stdout),
  new StreamMessageWriter(child.stdin),
);
const loaded = new Set();
const providerErrors = [];
client.onRequest("workspace/configuration", ({ items }) =>
  items.map(({ section }) =>
    section === "yaml"
      ? {
          validate: true,
          completion: true,
          schemaStore: { enable: true, url },
          schemas: { [root.versions["2026-11"]]: "**/override/opentp.yaml" },
        }
      : {},
  ),
);
client.onRequest("vscode/content", (id) => {
  if (!docs.has(id) || !online) {
    providerErrors.push(id);
    throw Error("Schema unavailable");
  }
  loaded.add(id);
  return docs.get(id);
});
client.onRequest("client/registerCapability", () => null);
let ready;
const storeReady = new Promise((r) => {
  ready = r;
});
client.onNotification("yaml/schema/store/initialized", () => ready());
const pending = new Map();
client.onNotification("textDocument/publishDiagnostics", ({ uri, diagnostics }) =>
  pending.get(uri)?.(diagnostics),
);
client.listen();
let revision = 0;
function timed(promise, label) {
  let timer;
  return Promise.race([
    promise,
    new Promise((_, fail) => {
      timer = setTimeout(() => fail(new Error("Timed out waiting for " + label)), 12000);
    }),
  ]).finally(() => clearTimeout(timer));
}
async function inspect(file, text, pattern, completion = false) {
  const uri = pathToFileURL(join(home, file)).href;
  const version = ++revision;
  const promise = new Promise((ok) => pending.set(uri, ok));
  await client.sendNotification("textDocument/didOpen", {
    textDocument: { uri, version, text, languageId: "yaml" },
  });
  const issues = await timed(promise, file);
  pending.delete(uri);
  const errors = issues.filter((d) => d.severity === 1 || d.severity === 2).map((d) => d.message);
  if (pattern) assert.match(errors.join("\n"), pattern, file + " " + errors.join("; "));
  else assert.deepEqual(errors, [], file + " " + errors.join("; "));
  if (completion) {
    const result = await client.sendRequest("textDocument/completion", {
      textDocument: { uri },
      position: { line: text.split("\n").length - 1, character: 0 },
    });
    const labels = (result.items ?? result).map((item) => item.label);
    const wanted = typeof completion === "string" ? [completion] : ["spec", "info"];
    assert.ok(wanted.some(k => labels.includes(k)), file + " " + JSON.stringify(labels));
  }
  const closing = new Promise((ok) => pending.set(uri, ok));
  await client.sendNotification("textDocument/didClose", { textDocument: { uri } });
  assert.deepEqual(await timed(closing, "close " + file), []);
  pending.delete(uri);
}
const plan = (version) => `opentp: ${version}
info: {title: Trial, version: "1"}
spec:
  paths:
    events: {root: /events, template: "{name}.yaml"}
  events:
    taxonomy:
      name: {title: Name, type: string, required: true}
    payload:
      targets: {all: [web]}
`;
const pin = (uri) => "# yaml-language-server: $schema=" + uri + "\n";
try {
  await timed(
    client.sendRequest("initialize", {
      processId: process.pid,
      rootUri: pathToFileURL(home).href,
      capabilities: {
        workspace: { configuration: true },
        textDocument: { completion: { completionItem: { snippetSupport: true } } },
      },
    }),
    "initialize",
  );
  await client.sendNotification("yaml/registerContentRequest");
  await client.sendNotification("yaml/supportSchemaSelection");
  await client.sendNotification("initialized", {});
  await timed(storeReady, "SchemaStore");
  for (const [profile, uri] of Object.entries(root.versions)) {
    for (const file of ["opentp.yaml", "nested/opentp.yml"]) {
      await inspect(file, plan(profile));
      await inspect(file, pin(uri) + plan(profile));
      await inspect(file, plan(profile) + "bogus: true\n", /bogus|additional properties/i);
    }
  }
  await inspect("override/opentp.yaml", pin(root.versions["2026-09"]) + plan("2026-09"));
  await inspect("opentp.yaml", plan("2026-01"), /2026-(09|11|12)|constant/i);
  const december = "https://opentp.dev/schemas/2026-12/";
  const orchard = name => readFileSync("../data/december/orchard/" + name, "utf8");
  await inspect("dec/opentp.yml", orchard("opentp.yaml"));
  await inspect("dec/opentp.yaml", pin(root.versions["2026-12"]) + "opentp: 2026-12\n", /info|spec|missing|required/i, "spec");
  const type = pin(december + "type.schema.json");
  const event = pin(december + "event.schema.json");
  await inspect("dec/types/Product.yaml", type + orchard("types/Product.yaml"));
  await inspect("dec/types/Country.yml", type + "opentp: 2026-12\ntype: string\n", undefined, "enum");
  await inspect("dec/types/Area.yaml", type + "opentp: 2026-12\ntype: string\nenum: []\n", /fewer|empty|short|least|items/i);
  await inspect("dec/types/Bad.yaml", type + "opentp: 2026-12\ntype: string\ndict: old\n", /dict|additional/i);
  await inspect("dec/events/purchase.yaml", event + orchard("events/shop/checkout/purchase.yaml"));
  await inspect("dec/events/draft.yml", event + "opentp: 2026-12\n", /event|missing|required/i, "event");
  await inspect("dec/opentp.cli.yaml", pin(cli.url) + "opentp: 2026-12\n", undefined, "tracker");
  await inspect("dec/opentp.cli.yml", pin(cli.url) + orchard("../bindings/ga4.yaml"));
  for (const file of ["dec/types/Product.yml","dec/events/auth.yml","other/my-opentp.yaml","other/opentp.yaml.bak"])
    await inspect(file, "unrelated: true\n");
  await inspect(
    "opentp.yaml",
    pin(root.versions["2026-11"]) + "opentp: 2026-11\n",
    /info|spec|missing|required/i,
    true,
  );
  for (const file of ["opentp.cli.yml", "team/opentp.cli.yaml"]) {
    for (const mode of ["", pin(cli.url)]) {
      const config =
        mode + "opentp: 2026-11\ngenerate:\n  run:\n    - generator: site\n      output: index.html\n";
      await inspect(file, config);
      await inspect(file, config + "      pretty: true\n", /not |must|disallow|unexpected/i);
      await inspect(file, config + "      unsupported: true\n", /unsupported/i);
    }
  }
  for (const file of ["random.yml", "event.yaml", "events/a.yaml", "dict.yaml", "another.opentp.yaml"])
    await inspect(file, "unrelated: true\n");
  assert.ok(
    loaded.has(root.url) && loaded.has(cli.url) && Object.values(root.versions).every((v) => loaded.has(v)),
  );
  online = false;
  await inspect("reopen/opentp.yml", plan("2026-12"));
  await inspect("reopen/types/Product.yaml", type + orchard("types/Product.yaml"));
  await inspect("reopen/opentp.yml", plan("2026-09"));
  await inspect("reopen/opentp.yml", plan("2026-11") + "bogus: true\n", /bogus|additional properties/i);
  assert.deepEqual(providerErrors, []);
  assert.equal(requests, 1);
  console.log(
    `YAML Language Server 2.0.0 · ${revision} documents · ${loaded.size} schema URLs · completions, diagnostics and cached reopen passed`,
  );
  await client.sendRequest("shutdown");
  await client.sendNotification("exit");
} finally {
  client.dispose();
  child.kill();
  server.close();
  rmSync(home, { force: true, recursive: true, maxRetries: 3 });
}
