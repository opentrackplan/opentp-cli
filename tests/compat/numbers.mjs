// Compare the actual bytes. JSON.parse alone hides differences beyond MAX_SAFE_INTEGER.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const [candidate, reference] = process.argv.slice(2).map((arg) => resolve(arg));
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));
const { inputs } = JSON.parse(readFileSync(new URL("./contracts.json", import.meta.url)));
const root = mkdtempSync(join(tmpdir(), "opentp-numbers-"));
const numbers = [
  "0.000001",
  "-1e-6",
  "1e-7",
  "1e-20",
  "1e19",
  "1e20",
  "1e21",
  "1.2300",
  "0.1",
  "9007199254740991",
  "9007199254740993",
  "9223372036854775807",
  "0x20000000000001",
  `0x${"f".repeat(36)}`,
  `0o${"7".repeat(60)}`,
  "-0.0",
  "5e-324",
  "1.7976931348623157e308",
];

function compare(args, status = 0) {
  function run(file) {
    const bundle = file.endsWith(".cjs");
    const result = spawnSync(bundle ? process.execPath : file, bundle ? [file, ...args] : args, {
      cwd: root,
      env,
      encoding: "utf8",
      timeout: 10000,
    });
    if (result.error) throw result.error;
    assert.equal(result.status, status, result.stderr || result.stdout.slice(0, 800));
    return result;
  }
  const expected = run(reference);
  const actual = run(candidate);
  assert.equal(actual.stderr, expected.stderr);
  assert.equal(actual.stdout, expected.stdout, args.join(" "));
  return actual.stdout;
}

try {
  mkdirSync(join(root, "events/auth"), { recursive: true });
  const plan = inputs["examples/simple/opentp.yaml"].replace(
    "    taxonomy:\n",
    "    taxonomy:\n      rank: {title: Rank, type: integer}\n",
  );
  const event = inputs["examples/simple/events/auth/login_click.yaml"].replace(
    "  taxonomy:\n",
    "  taxonomy:\n    rank: 9007199254740993\n",
  );
  const definitions = numbers.map((_, i) => `        n${i}: { type: number }`).join("\n");
  const values = numbers.map((n, i) => `      n${i}: { value: ${n} }`).join("\n");
  writeFileSync(
    join(root, "opentp.yaml"),
    `${plan.trimEnd()}
        constant: { type: integer, value: 9007199254740992 }
        ratio: { type: number, enum: [0.000001, 1e-7] }
        samples: { type: array, items: { type: number } }
${definitions}
`,
  );
  const path = join(root, "events/auth/login_click.yaml");
  const valid = `${event.trimEnd()}
      constant: { value: 9007199254740993 }
      ratio: { example: 1e-6 }
      samples: { value: [1e-6, -0, 1e20] }
${values}
`;
  writeFileSync(path, valid);
  compare(["validate", "--json"]);
  for (const format of ["json", "yaml", "ts"]) compare(["generate", format, "--target", "web"]);
  for (const value of ["9007199254740992", "0x20000000000001"]) {
    const data = compare(["generate", "json", "--no-pretty", "--taxonomy", `rank=${value}`]);
    assert.equal(JSON.parse(data).events.length, 1);
  }
  writeFileSync(
    join(root, "numbers.tpl"),
    "{{#each events}}{{taxonomy.rank}} {{payload}}{{/each}}",
  );
  compare(["generate", "template", "--file", "numbers.tpl"]);
  writeFileSync(path, valid.replace("example: 1e-6", "example: 1e-8, value: 1e-6, minimum: 1e-5"));
  compare(["validate", "--json"], 1);
  console.log("Numeric boundaries verified across validation, filters and all four generators");
} finally {
  rmSync(root, { recursive: true, force: true });
}
