// Compare structural and semantic diagnostics on the same small plan after
// replacing one keyword at a time. JSON documents are also YAML 1.2 inputs.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  closeSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const [candidate, reference] = process.argv.slice(2).map((p) => resolve(p));
const root = mkdtempSync(join(tmpdir(), "opentp-structure-"));
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));
const plan = JSON.parse(readFileSync(new URL("./contracts.json", import.meta.url))).inputs[
  "examples/simple/opentp.yaml"
];
const values = [
  null,
  [],
  {},
  7,
  0,
  -1.5,
  false,
  true,
  "",
  "true",
  "object",
  "2026-03-45",
  "1.2e+01",
  "\\",
  "[",
  "+",
  "a::b",
  ["email"],
  ["email", "email"],
  ["a", 1, false],
  ["a", {}],
  { "x-a": 1 },
  { item: "x" },
  { name: false },
  { type: "string" },
  [null],
];
const keywords = {
  field: [
    "type",
    "required",
    "title",
    "enum",
    "dict",
    "value",
    "policy",
    "checks",
    "pii",
    "format",
    "pattern",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "items",
    "example",
    "examples",
    "description",
    "contains",
    "x-opentp",
    "x-extra",
    "not",
    "additionalProperties",
    "count",
    "minItems",
    "maxItems",
    "exclusiveMinimum",
    "uniqueItems",
  ],
  event: [
    "key",
    "taxonomy",
    "lifecycle",
    "meta",
    "payload",
    "description",
    "ignore",
    "x-opentp",
    "x-abc",
    "checks",
  ],
  payload: [
    "schema",
    "current",
    "legacy",
    "web",
    "all",
    "targets",
    "meta",
    "x-opentp",
    "x-abc",
    "$ref",
  ],
  variant: ["schema", "meta", "$ref", "title", "x-opentp", "x-abc"],
  dictionary: ["type", "values", "title", "x-opentp", "x-abc", "name", "description", "version"],
};

function run(binary, cwd) {
  const file = join(root, "result.json");
  const fd = openSync(file, "w");
  const bundle = binary.endsWith(".cjs");
  let result;
  try {
    result = spawnSync(
      bundle ? process.execPath : binary,
      [...(bundle ? [binary] : []), "validate", "--json"],
      { cwd, env, timeout: 60000, stdio: ["ignore", fd, "pipe"] },
    );
  } finally {
    closeSync(fd);
  }
  if (result.error) throw result.error;
  assert.equal(result.status, 1, result.stderr.toString());
  assert.equal(result.stderr.length, 0);
  const doc = JSON.parse(readFileSync(file));
  if (binary === reference) {
    for (const warning of doc.warnings) {
      if (warning.rule === "unknownCheck")
        warning.message = warning.message.replace(
          "not a built-in or plugin check",
          "not a built-in check",
        );
    }
  }
  assert.equal(doc.success, false);
  assert.ok(doc.errors.length > 0);
  // Traversal differs between filesystems. Compare each diagnostic with its
  // multiplicity and original details, independently of discovery order.
  for (const group of ["errors", "warnings"])
    doc[group] = doc[group].map((e) => JSON.stringify(e)).sort();
  return doc;
}
function exercise(kind, fields) {
  const dir = join(root, kind);
  const dict = kind === "dictionary";
  const folder = join(dir, dict ? "dictionaries" : "events/auth");
  mkdirSync(folder, { recursive: true });
  // Leave events absent in the dictionary case to check the default root path.
  const yaml = dict
    ? plan.replace("  paths:\n", "  paths:\n    dictionaries:\n      root: /dictionaries\n")
    : plan;
  writeFileSync(join(dir, "opentp.yaml"), yaml);
  let index = 0;
  for (const keyword of fields)
    for (const value of values) {
      const id = `doc_${String(index++).padStart(4, "0")}`;
      const field = { type: "string" };
      const schema = { event_name: { value: id }, auth_method: field };
      const variant = { schema };
      const payload = kind === "variant" ? { current: "v1", v1: variant } : { schema };
      const event = { key: `auth::${id}`, taxonomy: { action: "click" }, payload };
      const dictionary = { type: "string", values: ["correct"] };
      const data = dict ? { opentp: "2026-09", dict: dictionary } : { opentp: "2026-09", event };
      const target = { field, event, payload, variant, dictionary }[kind];
      target[keyword] = value;
      writeFileSync(join(folder, `${id}.yaml`), `${JSON.stringify(data)}\n`);
    }
  const expected = run(reference, dir);
  const actual = run(candidate, dir);
  for (const k of ["events", "errors", "warnings"]) {
    const a = actual[k],
      b = expected[k];
    if (Array.isArray(b)) {
      const i = b.findIndex((line, i) => a[i] !== line);
      assert.equal(a.length, b.length, `${kind} ${k}`);
      if (i !== -1) assert.equal(a[i], b[i], `${kind} ${k} at ${i}`);
    } else assert.equal(a, b, `${kind} ${k}`);
  }
  assert.deepEqual(actual, expected);
  return index;
}
try {
  let total = 0;
  for (const [kind, fields] of Object.entries(keywords)) total += exercise(kind, fields);
  console.log(total, "mutated documents matched the TypeScript validator");
} finally {
  rmSync(root, { recursive: true, force: true });
}
