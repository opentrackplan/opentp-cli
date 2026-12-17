// Compare the actual bytes. JSON.parse alone hides differences beyond MAX_SAFE_INTEGER.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const binary = resolve(process.argv[2]);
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

// Exact bytes also cover exponent formatting, signed zero and the numeric filter.
const checksums = {
  "0 validate --json": "80e54ded191f0442ef7e61f0719a1da4eb35279e900831eaf572acb2ae7271e1",
  "0 generate json --target web":
    "4f450bc2bd6083238717321f9a79fbec2bb9b1896b45392755869571c023a9b8",
  "0 generate yaml --target web":
    "2f0c1f9a849f727672cc66bb00410e3e87a2fbfa1ea8f717a54240526ae8c077",
  "0 generate ts --target web": "78f93d3994d5c600568e8d76219247652c4545867d61de328707a60f7f12a9bc",
  "0 generate json --no-pretty --taxonomy rank=9007199254740992":
    "f7c114f0e3b482833463c1aebc7066288ff79dc2225b3c94d0719ad38924fe8b",
  "0 generate json --no-pretty --taxonomy rank=0x20000000000001":
    "f7c114f0e3b482833463c1aebc7066288ff79dc2225b3c94d0719ad38924fe8b",
  "0 generate template --file numbers.tpl":
    "448e58cdb93a8590b690c9b0e0f2229ce4e97690455ac0efc9b3ba30af529372",
  "1 validate --json": "350815d98ad6d414465bf2258c8f996431c7eded81b65b88c62c675e526d0e1d",
};

function check(args, status = 0) {
  // Keep the byte contracts for the full, history-bearing formats.
  const cliArgs =
    args[0] === "generate" && ["json", "yaml"].includes(args[1]) ? [...args, "--full"] : args;
  const result = spawnSync(binary, cliArgs, { cwd: root, env, encoding: "utf8", timeout: 10000 });
  if (result.error) throw result.error;
  assert.equal(result.status, status, result.stderr || result.stdout.slice(0, 800));
  assert.equal(result.stderr, "");
  const key = [status, ...args].join(" ");
  assert.equal(createHash("sha256").update(result.stdout).digest("hex"), checksums[key], key);
  return result.stdout;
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
  check(["validate", "--json"]);
  for (const format of ["json", "yaml", "ts"]) check(["generate", format, "--target", "web"]);
  for (const value of ["9007199254740992", "0x20000000000001"]) {
    const data = check(["generate", "json", "--no-pretty", "--taxonomy", `rank=${value}`]);
    assert.equal(JSON.parse(data).events.length, 1);
  }
  writeFileSync(
    join(root, "numbers.tpl"),
    "{{#each events}}{{taxonomy.rank}} {{payload}}{{/each}}",
  );
  check(["generate", "template", "--file", "numbers.tpl"]);
  writeFileSync(path, valid.replace("example: 1e-6", "example: 1e-8, value: 1e-6, minimum: 1e-5"));
  check(["validate", "--json"], 1);
  console.log("Numeric boundaries verified across validation, filters and all four generators");
} finally {
  rmSync(root, { recursive: true, force: true });
}
