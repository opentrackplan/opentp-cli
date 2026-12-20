// Real loopback reference, a type edit under restored timestamps and an
// independently parsed, portable HTML file. All inputs are synthetic.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { serve, cliEnv } from "./service.mjs";

const bin = resolve(process.argv[2]);
const temp = mkdtempSync(join(tmpdir(), "opentp-typed-"));
const plan = join(temp, "Orchard");
cpSync("tests/data/december/orchard", plan, { recursive: true });
const sentinel = "UNPUBLISHED_VALUE_64";
const typeFile = join(plan, "types", "Product.yaml");
writeFileSync(typeFile, readFileSync(typeFile, "utf8")
  .replace("type: object", "type: object\ntitle: Basket item\nx-private: " + sentinel));
const server = await serve(bin, plan);
async function read(endpoint, status = 200) {
  const response = await fetch(server.address + "/api/" + endpoint);
  const bytes = await response.text();
  assert.equal(response.status, status, endpoint + " " + bytes.slice(0, 360));
  assert(!bytes.includes(sentinel) && !bytes.includes(temp));
  assert.doesNotMatch(bytes, /"(?:dict|typeParents|titleFrom|typeLimits)":/);
  return JSON.parse(bytes);
}
try {
  const { types, dictionaries, generation } = await read("plan");
  assert.equal(types.length, 7);
  assert.deepEqual(dictionaries, []);
  assert.equal(types.find(t => t.id === "SocialAuthMethod").parent, "AuthMethod");
  assert.equal(types.find(t => t.id === "Product").title, "Basket item");
  await read("dictionary?name=AuthMethod", 404);
  await read("type?id=Missing", 404);
  await read("type?id=Amount&limit=0", 400);
  const first = await read("type?id=Product&limit=1");
  assert.equal(first.members[0].name, "product_id");
  const second = await read("type?id=Product&limit=1&cursor=" + first.nextCursor);
  assert.equal(second.members[0].effective.typeId, "Amount");
  assert.equal(second.members[0].effective.minimum, 0);
  await read("type?id=Product&section=uses&limit=1&cursor=" + first.nextCursor, 400);
  const uses = await read("type?id=Amount&section=uses");
  assert(uses.uses.some(u => u.key === "checkout::purchase" && u.inherited));
  assert(uses.uses.some(u => u.typeId === "Product"));
  const search = await read("search?q=price");
  assert(search.types.includes("Product") && search.keys.includes("checkout::purchase"));
  const purchase = await read("event?key=checkout::purchase");
  const current = purchase.payload.find(t => t.target === "web").versions.find(v => v.current);
  const items = current.fields.find(f => f.name === "items");
  const price = items.nested.find(f => f.name === "price");
  assert.deepEqual(price.path, ["items", "properties", "price"]);
  assert.equal(price.origins.minimum.file, "types/Amount.yaml");
  assert.equal(price.origins.required.file, "types/Product.yaml");
  assert.equal(price.typeId, "Amount");
  assert.equal(JSON.parse(current.example).items.length, 1);
  const replay = await fetch(server.address + "/api/match?target=web&generation=" + generation,
    { method: "POST", headers: { Origin: server.address, "Content-Type": "application/json" }, body: current.example });
  assert.equal((await replay.json()).outcome, "matched");
  for (const [language, target] of [["kotlin", "android"], ["swift", "ios"], ["ts", "web"]]) {
    const snippet = await read("snippet?" + new URLSearchParams({ key:"checkout::purchase", language, target, generation }));
    assert.equal(snippet.status, "ready", JSON.stringify(snippet));
    assert.match(snippet.code, /purchase/i);
    assert.match(snippet.code, /price/i);
  }
  const time = new Date("2025-01-02T03:04:05Z");
  utimesSync(typeFile, time, time);
  const before = await read("plan");
  const old = statSync(typeFile);
  const contents = readFileSync(typeFile, "utf8").replace("Basket item", "Basket line");
  writeFileSync(typeFile, contents);
  utimesSync(typeFile, time, time);
  assert.equal(statSync(typeFile).size, old.size);
  assert.equal(statSync(typeFile).mtimeMs, old.mtimeMs);
  const after = await read("plan");
  assert(after.generation > before.generation);
  assert.equal(after.types.find(t => t.id === "Product").title, "Basket line");
  await read("type?id=Product&generation=" + before.generation, 409);
  await read("type?id=Product&limit=1&cursor=" + first.nextCursor, 400);
  writeFileSync(typeFile, "opentp: [");
  await read("plan", 422);
  writeFileSync(typeFile, contents);
  assert((await read("plan")).generation > after.generation);

  const html = () => execFileSync(bin, ["generate", "site", "--offline", "--root", plan],
    { encoding: "utf8", env:cliEnv, maxBuffer: 8 * 1024 * 1024 });
  const result = html();
  assert.equal(result, html());
  const raw = result.match(/<script id="plan" type="application\/json">([^<]+)<\/script>/)[1];
  assert(raw.includes("Basket line") && raw.includes("Product") && raw.includes("Amount"));
  for (const secret of [sentinel, "google", "admin-console", "/types/", "Product.yaml", "USD", "EUR", "minimum\":0"]) {
    assert(!raw.includes(secret), secret);
  }
  // A protected descendant must not reappear via an enclosing array or its
  // generated constructor, including an explicit custom example.
  writeFileSync(typeFile, contents.replace(
    "product_id: {type: string,",
    "product_id: {type: string, pii: {kind: id}, example: " + sentinel + ",",
  ));
  const protectedPlan = await read("plan");
  await read("type?id=Product");
  await read("event?key=checkout::purchase");
  writeFileSync(join(plan, "types", "Variant.yaml"),
    "opentp: 2026-12\ntype: Product\nproperties:\n  product_id: {example: " + sentinel + "}\n" +
    "example: {product_id: " + sentinel + ", price: 2, quantity: 1}\n");
  const variant = await read("type?id=Variant");
  assert(variant.generation > protectedPlan.generation);
  assert.equal(variant.parent, "Product");
  assert.equal(variant.members[0].effective.pii, true);
  assert(!("example" in variant.declaration || "example" in variant.members[0].declaration));
  assert(!html().includes(sentinel));
  for (const [language, target] of [["kotlin", "android"], ["swift", "ios"], ["ts", "web"]]) {
    const snippet = await read("snippet?" + new URLSearchParams({
      key: "checkout::purchase", language, target, generation: variant.generation,
    }));
    assert.equal(snippet.status, "protectedInput");
    assert(!("code" in snippet || "imports" in snippet));
  }
  console.log("December reference, nested samples, type revisions, pagination and offline projection passed");
} finally {
  await server.stop();
  rmSync(temp, { recursive: true, force: true });
}
