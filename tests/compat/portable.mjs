// Run from the CLI root with the candidate CLI, the projection helper and the compiled module.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { gzipSync, brotliCompressSync, constants } from "node:zlib";
import { engine } from "../../ui/src/engine.ts";
import { boundary, queries } from "./portable-cases.mjs";
import { serve } from "./service.mjs";

const [binary, builder, file] = process.argv.slice(2);
const bytes = readFileSync(file);
const module = await WebAssembly.compile(bytes);
const portable = await engine(module);
const wasmSize = { raw: bytes.length, gzip9: gzipSync(bytes, { level: 9 }).length };
for (const level of [6, 11])
  wasmSize["br" + level] = brotliCompressSync(bytes, {
    params: { [constants.BROTLI_PARAM_QUALITY]: level },
  }).length;
assert(wasmSize.raw <= 2.25 * 1024 * 1024 && wasmSize.gzip9 <= 800 * 1024 && wasmSize.br6 <= 600 * 1024);
const root = "tests/data/silver";
const data = execFileSync(builder, [join(root, "plan")]);
assert.deepEqual(execFileSync(builder, [join(root, "plan")]), data);
const version = JSON.parse(data).cli;
assert.throws(() => portable.search("test"), /unavailable/);
assert.throws(() => portable.load(data, "old"), /version/);
assert.throws(() => portable.load(Buffer.from("{}"), version), /Invalid/);
assert.throws(() => portable.load(Buffer.alloc(4194305), version), /Invalid/);
const targets = portable.load(data, version);
assert.deepEqual(targets, ["web", "android", "ios"]);
assert.throws(() => portable.match("web", false, "\uD800"), /Unicode/);
assert.throws(() => portable.match("web", false, " ".repeat(65535) + "{}"), /64 KiB/);
assert.throws(() => portable.match("web", false, "界".repeat(22000)), /64 KiB/);
assert.equal(portable.match("web", false, " ".repeat(65533) + "{}").outcome, "unmatched");
assert.equal(portable.match("web", false, " ".repeat(65534) + "{}").outcome, "unmatched");
assert.throws(() => portable.match("unknown", true, "{}"), /target/);
assert.throws(() => portable.search(" "), /Invalid/);
assert.throws(() => portable.search("é".repeat(513)), /Invalid/);
assert.doesNotThrow(() => portable.search("é".repeat(512)));
assert.throws(
  () => portable.load(Buffer.from(JSON.stringify({ ...JSON.parse(data), cli: "old" })), version),
  /version/,
);
assert.throws(() => portable.match("web", false, "{}"), /unavailable/);
portable.load(data, version);
const ex = (await WebAssembly.instantiate(module, {})).exports;
assert.equal(ex.reserve(3, 10), 0);
assert.equal(ex.reserve(2, -1), 0);
assert.equal(ex.reserve(0, 0), 0);
assert.equal(ex.reserve(1, 1025), 0);
assert.throws(() => ex.memory.grow(513), RangeError);
function send(kind, input, index = 0, current = 0) {
  const ptr = ex.reserve(kind, input.length);
  assert(ptr > 0);
  new Uint8Array(ex.memory.buffer, ptr, input.length).set(input);
  const offset = ex.respond(index, current);
  return JSON.parse(Buffer.from(ex.memory.buffer, offset, ex.reply_len()).toString("utf8"));
}
assert.deepEqual(send(0, data).targets, targets);
assert.match(send(2, Buffer.from([255])).error, /Invalid JSON/);
assert.match(send(2, Buffer.from("{}"), 65535).error, /target/);
assert.match(send(2, Buffer.from("{}"), 0, 2).error, /options/);
assert.match(send(0, Buffer.from("bad")).error, /Invalid/);
assert.match(send(2, Buffer.from("{}")).error, /unavailable/);

const lines = readFileSync(join(root, "silver.jsonl"), "utf8").trim().split(/\r?\n/);
const server = await serve(binary, join(root, "plan"));
const stats = {};
let checked = 0;
try {
  const { address } = server;
  const { generation, cli } = await (await fetch(address + "/api/plan")).json();
  assert.equal(cli, version);
  async function check(raw, target, currentOnly) {
    const endpoint = address + "/api/match?" + new URLSearchParams({ target, currentOnly, generation });
    const r = await fetch(endpoint, {
      method: "POST",
      headers: { Origin: address, "Content-Type": "application/json" },
      body: raw,
    });
    assert([200, 400].includes(r.status));
    const expected = await r.json();
    delete expected.generation;
    let result;
    try {
      result = portable.match(target, currentOnly, raw);
    } catch (e) {
      result = { error: e.message };
    }
    assert.deepEqual(result, expected, "case " + checked + " on " + target);
    const kind = expected.outcome ?? "rejected";
    stats[kind] = (stats[kind] ?? 0) + 1;
    checked++;
  }
  for (const target of targets)
    for (const current of [false, true])
      for (const raw of [...lines, ...boundary]) await check(raw, target, current);
  assert.deepEqual(stats, {
    matched: 52,
    unmatched: 108,
    ambiguous: 6,
    rejected: 72,
    invalid: 46,
    incomplete: 4,
  });
  for (const q of queries) {
    const r = await fetch(address + "/api/search?" + new URLSearchParams({ q, generation }));
    const expected = await r.json();
    delete expected.generation;
    assert.deepEqual(portable.search(q), expected);
    checked++;
  }
  assert.equal(checked, 304);
  for (const raw of [
    '{"value":"\\uD800"}',
    '{"value":"\\uD83C\\uDF4F"}',
    '{"n":01}',
    '{"v":' + "[".repeat(65) + "1" + "]".repeat(65) + "}",
    " ".repeat(65533) + "{}",
    " ".repeat(65534) + "{}",
  ]) {
    await check(raw, "web", true);
  }
  let seed = 170;
  function random(n) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return Math.floor((seed / 4294967296) * n);
  }
  const names = [
    "method",
    "user_id",
    "account",
    "event_name",
    "kind",
    "session_id",
    "step_index",
    "receipt",
    "is_trial",
    "extra",
  ];
  const values = [
    "normal",
    "express",
    null,
    "",
    false,
    2,
    "😀",
    -1,
    2.4,
    "1",
    ["x"],
    {},
    "phone",
    "login",
    true,
  ];
  const trials = [];
  for (let i = 0; i < 5000; i++) {
    const hit = JSON.parse(lines[random(lines.length)]);
    const field = names[random(names.length)];
    if (!hit || Array.isArray(hit) || typeof hit !== "object") throw Error("Expected object");
    hit[field] = values[random(values.length)];
    let raw = JSON.stringify(hit);
    if (i % 11 === 0) raw = raw.slice(0, random(raw.length));
    if (i % 17 === 0) raw = '{"a":1,"\\u0061":2,"hit":' + raw + "}";
    trials.push([raw, targets[random(3)], random(2) === 1]);
  }
  for (let i = 0; i < trials.length; i += 8)
    await Promise.all(trials.slice(i, i + 8).map(([raw, t, c]) => check(raw, t, c)));
  const legacy = await serve(binary, "tests/data/tracker");
  try {
    const data = execFileSync(builder, ["tests/data/tracker"]);
    const { generation } = await (await fetch(legacy.address + "/api/plan")).json();
    for (const target of portable.load(data, version))
      for (const currentOnly of [false, true]) {
        const raw = '{"event_name":"login","auth_method":"email"}';
        const endpoint =
          legacy.address + "/api/match?" + new URLSearchParams({ target, currentOnly, generation });
        const response = await fetch(endpoint, {
          method: "POST",
          headers: { Origin: legacy.address, "Content-Type": "application/json" },
          body: raw,
        });
        assert.equal(response.status, 200);
        const { generation: actual, ...report } = await response.json();
        assert.equal(actual, generation);
        assert.deepEqual(portable.match(target, currentOnly, raw), report);
        checked++;
      }
  } finally {
    await legacy.stop();
  }
  for (const name of ["orchard", "labels"]) {
    const root = join("tests/data/december", name);
    const plan = execFileSync(builder, [root]);
    const info = JSON.parse(plan);
    assert.equal(info.format, 2);
    assert(info.types && !info.dictionaries);
    const reference = await serve(binary, root);
    try {
      const { generation } = await (await fetch(reference.address + "/api/plan")).json();
      const cases = JSON.parse(readFileSync(root + ".json", "utf8"));
      for (const target of portable.load(plan, version)) {
        for (const currentOnly of [false, true]) {
          for (const { id, input, outcome } of cases) {
            const raw = JSON.stringify(input);
            const url = reference.address + "/api/match?" + new URLSearchParams({ target, currentOnly, generation });
            const response = await fetch(url, {
              method: "POST", headers: { Origin: reference.address, "Content-Type": "application/json" }, body: raw,
            });
            assert.equal(response.status, 200);
            const { generation: actual, ...report } = await response.json();
            assert.equal(actual, generation);
            assert.equal(report.outcome, outcome, name + "/" + id);
            assert.deepEqual(portable.match(target, currentOnly, raw), report, name + "/" + id);
            checked++;
          }
        }
      }
      for (const q of ["AuthMethod", "price", "variant", "Amount", "Product", "DisplayName", "Open"]) {
        const { generation: actual, ...result } = await (await fetch(
          reference.address + "/api/search?" + new URLSearchParams({ q, generation }))).json();
        assert.equal(actual, generation);
        assert.deepEqual(portable.search(q), result);
        checked++;
      }
    } finally {
      await reference.stop();
    }
  }
  console.log(JSON.stringify({ version, checked, stats, wasmSize }));
} finally {
  await server.stop();
}
