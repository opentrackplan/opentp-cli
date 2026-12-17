// Same-origin and reload checks against the actual candidate, with an empty PATH.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { connect } from "node:net";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { cliEnv, fixture, getCase, hash, serve, write } from "./service.mjs";

async function request(url, options) {
  try {
    return await fetch(url, options);
  } catch (error) {
    throw new Error(
      `Failed to fetch ${new URL(url).pathname}, ${options?.body?.length ?? 0} bytes`,
      {
        cause: error,
      },
    );
  }
}
const bin = resolve(process.argv[2]);
const sample = fixture();
const root = sample.dir;
const cache = join(root, "cache");
cliEnv.OPENTP_CACHE_DIR = cache;
const { address, stop } = await serve(bin, root);
const login = "events/auth/login.yaml";
const hidden = "SENSITIVE_TRANSIENT_VALUE";
const url = new URL(address);
const secret = "PRIVATE_BINDING_SENTINEL";
const hit = JSON.stringify({
  ...getCase("recognizedHits").expect.hits.find((v) => v.name === "partner").hit,
  extra: hidden,
});
const planFiles = () =>
  Object.fromEntries(
    readdirSync(root, { recursive: true })
      .sort()
      .filter((f) => f.endsWith(".yaml"))
      .map((f) => [f, hash(readFileSync(join(root, f)))]),
  );

async function raw(line, headers = "", expected = 403, host = url.host) {
  const res = await new Promise((ok, fail) => {
    let bytes = "";
    const socket = connect(Number(url.port), "127.0.0.1", () =>
      socket.write(`${line} HTTP/1.1\r\nHost: ${host}\r\n${headers}Connection: close\r\n\r\n`),
    );
    socket
      .on("error", fail)
      .on("data", (b) => {
        bytes += b;
      })
      .on("end", () => ok(bytes));
    socket.setTimeout(8000, () => socket.destroy(new Error("timeout")));
  });
  assert.ok(res.startsWith(`HTTP/1.1 ${expected} `), res.slice(0, 200));
  assert.doesNotMatch(res, /Access-Control-Allow-Origin/i);
}
async function api(path, code = 200, body) {
  const res = await request(
    `${address}/api/${path}`,
    body === undefined
      ? {}
      : {
          method: "POST",
          headers: { Origin: address, "Content-Type": "application/json" },
          body,
        },
  );
  const raw = await res.text();
  assert.equal(res.status, code, raw.slice(0, 120));
  assert.equal(res.headers.get("cache-control"), "no-store");
  assert.match(res.headers.get("content-type"), /^application\/json/);
  for (const marker of [secret, root, hidden]) assert.ok(!raw.includes(marker));
  return JSON.parse(raw);
}
const match = (g, code, body = hit) => api(`match?target=web&generation=${g}`, code, body);
try {
  const sources = planFiles();
  const manifest = readFileSync(new URL("../../ui/dist/opentp.json", import.meta.url));
  const status = await api("status");
  assert.equal(status.bundle, hash(manifest));
  // Browsers can open an idle socket before navigation. Fragments of one
  // request must survive pauses after accept and in the middle of a header.
  const slow = await new Promise((ok, fail) => {
    let bytes = "";
    const socket = connect(Number(url.port), "127.0.0.1", async () => {
      await delay(65);
      if (!socket.destroyed) socket.write("GET /api/status HTTP/1.1\r\nHo");
      await delay(65);
      if (!socket.destroyed) socket.write(`st: ${url.host}\r\n\r\n`);
    });
    socket
      .on("error", fail)
      .on("data", (b) => {
        bytes += b;
      })
      .on("end", () => ok(bytes));
    socket.setTimeout(8000, () => socket.destroy(new Error("timeout")));
  });
  assert.match(slow, /^HTTP\/1\.1 200 /);
  for (const [name, digest] of Object.entries(JSON.parse(manifest).assets)) {
    const res = await request(`${address}/${name}`);
    assert.equal(res.status, 200);
    assert.equal(hash(Buffer.from(await res.arrayBuffer())), digest);
    assert.match(res.headers.get("content-security-policy"), /frame-ancestors 'none'/);
  }
  const occupied = spawnSync(bin, ["serve", "--root", root, "--port", url.port], {
    env: cliEnv,
    timeout: 5000,
    encoding: "utf8",
  });
  assert.equal(occupied.status, 2);
  assert.match(occupied.stderr, /--port 0/);
  await raw("GET /", "", 403, "evil.invalid");
  await raw("GET /", "Origin: https://evil.invalid\r\n");
  await raw("GET /", "Host: evil.invalid\r\n", 400);
  await raw("GET /api/plan", "Sec-Fetch-Site: cross-site\r\n");
  await raw("POST /api/match", "Content-Type: application/json\r\n");
  await raw("POST /api/match", `Origin: ${address}\r\nContent-Length: 1048577\r\n`, 413);
  await raw("POST /api/match", `Origin: ${address}\r\nContent-Type: text/plain\r\n`, 415);
  await raw("POST /api/match", `Origin: ${address}\r\nTransfer-Encoding: chunked\r\n`, 400);
  for (const line of ["PUT /", "POST /api/event", "GET /api/match", "OPTIONS /api/match"])
    await raw(line, "", 405);
  for (const path of [
    "/../../opentp.yaml",
    "/assets/../index.html",
    "/%2e%2e/opentp.cli.yaml",
    "/events/auth/login.yaml",
  ])
    await raw(`GET ${path}`, "", 404);
  await api("missing", 404);
  await api("event?key=unknown", 404);
  const { generation: g } = await api("plan");
  assert.equal(g, status.generation);
  assert.equal((await api("search?q=auth%3A%3Alogin")).keys[0], "auth::login");
  assert.equal((await api("search?q=us")).keys[0], "auth::login");
  const event = await api("event?key=auth%3A%3Alogin");
  assert.equal(
    event.payload[0].versions[1].fields.find((v) => v.name === "method").origins.enum.segments[2],
    "v1",
  );
  assert.deepEqual((await api("overlap?event=auth%3A%3Alogin")).pairs, []);
  await api("overlap?event=auth%3A%3Alogin&currentOnly=invalid", 400);
  await api(`match?target=web&generation=${g}&currentOnly=invalid`, 400, hit);
  const cli = spawnSync(bin, ["match", "-", "--json"], {
    cwd: root,
    env: cliEnv,
    input: hit,
    encoding: "utf8",
  });
  assert.equal(cli.status, 0, cli.stderr);
  const before = await match(g, 200);
  assert.deepEqual(before, { ...JSON.parse(cli.stdout), generation: g });
  for (const bad of [
    `{"a":"${hidden}","\\u0061":2}`,
    '{"n":9007199254740993}',
    "[]",
    "{}{}",
    new Uint8Array([0xff]),
  ]) {
    await match(g, 400, bad);
  }
  await match(g, 200, "{}".padEnd(1048576));
  await api("match?target=web", 409, hit);
  assert.deepEqual(planFiles(), sources);
  write(root, login, getCase("widenedHits").files[login]);
  await match(g, 409);
  const after = (await api("status")).generation;
  assert.ok(after > g);
  const [r, pair] = await Promise.all([match(after, 200), api("overlap?event=auth%3A%3Apartner")]);
  assert.equal(r.outcome, "ambiguous");
  assert.equal(pair.versionPairs, 2);
  assert.equal((await api("overlap?event=auth%3A%3Apartner&currentOnly=true")).versionPairs, 1);
  assert.equal((await api("overlap?event=auth%3A%3Apartner&currentOnly=false")).versionPairs, 2);
  const replay = await match(after, 200, pair.pairs[0].relations[0].exampleText);
  assert.equal(replay.validKeys, 0);
  assert.equal(replay.matches.length, 3);
  write(root, login, "event: [");
  await api("status", 422);
  await match(after, 422);
  write(root, login, getCase("recognizedHits").files[login]);
  const restored = (await api("status")).generation;
  assert.ok(restored > after);
  assert.equal((await match(restored, 200)).outcome, "matched");
  const eventFile = "events/auth/added.yaml";
  write(root, eventFile, {
    opentp: "2026-11",
    event: { key: "added", payload: { schema: { event_name: { value: "доставка" } } } },
  });
  assert.equal((await api("plan")).events.length, 3);
  assert.equal((await api(`search?q=${encodeURIComponent("дос")}`)).keys[0], "added");
  rmSync(join(root, eventFile));
  assert.equal((await api("plan")).events.length, 2);
  write(root, "opentp.cli.yaml", { opentp: "2026-11", cli: "<0.13" });
  await api("status", 422);
  write(root, "opentp.cli.yaml", {
    opentp: "2026-11",
    checks: { bindings: { demo: { webhook: { url: `https://example.invalid/${secret}` } } } },
  });
  await api("plan");
  await api("event?key=auth%3A%3Alogin");
  const config = structuredClone(getCase("recognizedHits").files["opentp.yaml"]);
  config.spec.paths.dictionaries = { root: "/dict" };
  config.spec.events.payload.schema.session_id.dict = "sessions";
  const dict = { opentp: "2026-11", dict: { type: "string", values: ["alphaToken"] } };
  write(root, "opentp.yaml", config);
  write(root, "dict/sessions.yaml", dict);
  const old = await api("dictionary?name=sessions");
  assert.deepEqual(old.values, ["alphaToken"]);
  const lookup = await api("search?q=alphaToken");
  assert.deepEqual(lookup.dictionaries, ["sessions"]);
  assert.equal(lookup.keys[0], "auth::login");
  dict.dict.values = ["updated-кириллица"];
  write(root, "dict/sessions.yaml", dict);
  await api(`dictionary?name=sessions&generation=${old.generation}`, 409);
  const edited = await api("dictionary?name=sessions");
  assert.deepEqual(edited.values, dict.dict.values);
  assert.deepEqual((await api("search?q=alphaToken")).dictionaries, []);
  assert.deepEqual((await api(`search?q=${encodeURIComponent("кириллица")}`)).dictionaries, [
    "sessions",
  ]);
  rmSync(join(root, "dict/sessions.yaml"));
  await api("plan", 422);
  write(root, "dict/sessions.yaml", dict);
  assert.ok((await api("plan")).generation > edited.generation);
  // Switch from a local plan to a pinned checkout with no Git on PATH.
  // Losing or replacing that checkout must never leave the old view live.
  const pin = "ab".repeat(20);
  const ref = `https://example.invalid/plan.git#${pin}`;
  const checkout = join(cache, "plans", hash(ref).slice(0, 16));
  const objects = join(checkout, ".git", "objects");
  mkdirSync(objects, { recursive: true });
  for (const [file, value] of Object.entries(getCase("recognizedHits").files)) {
    write(checkout, file, value);
  }
  write(checkout, ".git/HEAD", pin);
  rmSync(join(root, "opentp.yaml"));
  write(root, "opentp.cli.yaml", { opentp: "2026-11", plan: `git+${ref}` });
  const pinned = await api("plan");
  assert.equal(pinned.events.length, 2);
  write(checkout, ".git/HEAD", "ref: refs/heads/main");
  await api("status", 422);
  await match(pinned.generation, 422);
  write(checkout, ".git/HEAD", pin);
  await match(pinned.generation, 409);
  const fresh = await api("plan");
  rmSync(objects, { recursive: true });
  await api("plan", 422);
  mkdirSync(objects);
  assert.ok((await api("status")).generation > fresh.generation);
  console.log(
    "Verified standalone assets, loopback isolation, hit privacy, parity and atomic reloads",
  );
} finally {
  const logs = await stop();
  assert.ok(!logs.includes(hidden) && !logs.includes(secret));
  sample.dispose();
}
