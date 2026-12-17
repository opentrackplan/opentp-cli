// Compare structural and semantic diagnostics on the same small plan after
// replacing one keyword at a time. JSON documents are also YAML 1.2 inputs.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  closeSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const binary = resolve(process.argv[2]);
const root = realpathSync(mkdtempSync(join(tmpdir(), "opentp-structure-")));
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

// Event, error and warning counts plus a digest of every sorted diagnostic.
// A different path, duplicate or message must fail even when the totals match.
const checks = {
  field: [754, 726, 3, "9ed64fd08a7e3df27fc055a137a067a8e1359a403f47492b71e0388c3b7ff379"],
  event: [239, 238, 3, "94cefed603b2363d68a570ea11f2ff8ee3de7d0a6d534151de45446965ec9177"],
  payload: [260, 276, 5, "911737ee24a2a21a2727636fa39b36223d6c058026727b5597bdc11ddbd593e6"],
  variant: [156, 193, 5, "2a19095db123ef996dcac07a46ccba5e43494b6c794820b80470e32f3063d5c2"],
  dictionary: [0, 183, 0, "1d11fa6bf9972c60acf76f4b9f2e0ecda2189255d15e25b15a7b0e252261f082"],
};

function run(cwd) {
  const file = join(root, "result.json");
  const fd = openSync(file, "w");
  let result;
  try {
    result = spawnSync(binary, ["validate", "--json"], {
      cwd,
      env,
      timeout: 60000,
      stdio: ["ignore", fd, "pipe"],
    });
  } finally {
    closeSync(fd);
  }
  if (result.error) throw result.error;
  assert.equal(result.status, 1, result.stderr.toString());
  assert.equal(result.stderr.length, 0);
  const doc = JSON.parse(readFileSync(file));
  for (const error of doc.errors) {
    if (error.path === "spec.paths.events.root") {
      assert.equal(error.message, `Events directory not found: ${join(cwd, "events")}`);
      error.message = "Events directory not found: <ROOT>/events";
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
  const doc = run(dir);
  const digest = createHash("sha256").update(JSON.stringify(doc)).digest("hex");
  assert.deepEqual(
    [doc.events, doc.errors.length, doc.warnings.length, digest],
    checks[kind],
    kind,
  );
  return index;
}
try {
  let total = 0;
  for (const [kind, fields] of Object.entries(keywords)) total += exercise(kind, fields);
  console.log(total, "mutated documents checked");
} finally {
  rmSync(root, { recursive: true, force: true });
}
