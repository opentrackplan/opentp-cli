import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { write } from "../compat/service.mjs";

const load = (path) => JSON.parse(readFileSync(new URL(path, import.meta.url)));
const cases = load("cases.json");
const expected = load("extra.json");
for (const mode of ["self", "structured", "generic"]) expected[mode] = cases.map((item) => item[mode]);
const results = process.argv.slice(2);
assert.ok(results.length > 0);
for (const name of results) {
  const calls = load("build/" + name + ".json");
  assert.deepEqual(calls, expected);
  write("tests/clients/build/captures", name + ".json", JSON.stringify(calls, null, 2) + "\n");
  console.log(name + ": 11 independent tracker records and 5 copied calls passed");
}
