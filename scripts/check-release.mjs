// Check the Cargo package, executable and public schema coordinates.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

const read = (file) => readFileSync(file, "utf8");
const json = (file) => JSON.parse(read(file));
const [, , tag, binary] = process.argv;
const cargo = JSON.parse(
  execFileSync("cargo", ["metadata", "--locked", "--no-deps", "--format-version", "1"]),
);
assert.equal(cargo.packages.length, 1);
const pkg = cargo.packages[0];
const { version } = pkg;
for (const [installer, pin] of [
  ["install/install.sh", `OPENTP_VERSION=${version} bash`],
  ["install/install.ps1", `$env:OPENTP_VERSION = "${version}"`],
]) {
  for (const file of ["README.md", "docs/getting-started.md", installer]) {
    assert.ok(read(file).includes(pin), `${file} must show the current installer pin: ${pin}`);
  }
}
const spec = json("schemas/spec/version.schema.json").const;
const draft = json("schemas/spec-2026-12/version.schema.json").const;
assert.equal(draft, "2026-12");
assert.match(spec, /^\d{4}-\d{2}$/);
assert.equal(pkg.name, "opentp");
assert.deepEqual(
  pkg.targets.filter((t) => t.kind.includes("bin")).map((t) => t.name),
  ["opentp"],
);
assert.doesNotMatch(read("Cargo.lock"), /^name = ".*quickjs.*"$/im);
assert.ok(
  read("Cargo.lock")
    .replaceAll("\r\n", "\n")
    .includes(`\nname = "opentp"\nversion = "${version}"\n`),
);
const files = readdirSync("schemas/spec")
  .filter((file) => file.endsWith(".json"))
  .sort();
assert.deepEqual(
  files,
  ["dict", "event", "field", "opentp", "version"].map((name) => `${name}.schema.json`),
);
assert.deepEqual(readdirSync(`schemas/spec-${draft}`).sort(), files);
for (const name of files) {
  assert.equal(
    json(`schemas/spec-${draft}/${name}`).$id,
    `https://opentp.dev/schemas/${draft}/${name}`,
  );
  assert.equal(json(`schemas/spec/${name}`).$id, `https://opentp.dev/schemas/${spec}/${name}`);
}
assert.equal(
  json("schemas/opentp.cli.schema.json").$id,
  "https://opentp.dev/schemas/cli/opentp.cli.schema.json",
);
if (tag && tag !== "-") {
  assert.equal(tag, `v${version}`, "Use a new matching version for a new immutable tag");
  assert.ok(
    read("CHANGELOG.md")
      .split(/\r?\n/)
      .some((line) => line.startsWith(`## [${version}] - `)),
    "Missing dated changelog entry",
  );
}
if (binary) {
  const reported = execFileSync(resolve(binary), ["--version"], { encoding: "utf8" }).replaceAll(
    "\r\n",
    "\n",
  );
  assert.equal(
    reported,
    "opentp v" +
      version +
      " (spec " +
      spec +
      ")\nSchemas: https://opentp.dev/schemas/" +
      spec +
      `\nDevelopment build with draft ${draft} support\n`,
  );
}
console.log("Verified opentp", version, "and spec", spec);
