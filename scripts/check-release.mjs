// Check the Cargo package, executable and public schema coordinates.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { checkBanner, checkBundle, checkCandidate, checkInvocation, checkNotes, checkSpecTag } from "./release-guards.mjs";

const read = (file) => readFileSync(file, "utf8");
const json = (file) => JSON.parse(read(file));
const [, , tag, binary, repo, commit] = process.argv;
const release = checkInvocation(process.env.GITHUB_REF, tag, binary, repo);
const cargo = JSON.parse(
  execFileSync("cargo", ["metadata", "--locked", "--no-deps", "--format-version", "1"]),
);
assert.equal(cargo.packages.length, 1);
const pkg = cargo.packages[0];
const { version } = pkg;
const ui = json("ui/package.json");
const lock = json("ui/package-lock.json");
assert.equal(ui.private, true);
assert.equal(ui.version, version);
assert.equal(lock.version, version);
assert.equal(lock.packages[""].version, version);
for (const [installer, pin] of [
  ["install/install.sh", `OPENTP_VERSION=${version} bash`],
  ["install/install.ps1", `$env:OPENTP_VERSION = "${version}"`],
]) {
  for (const file of ["README.md", "docs/getting-started.md", installer]) {
    assert.ok(read(file).includes(pin), `${file} must show the current installer pin: ${pin}`);
  }
}
assert.ok(read("action.yml").includes(`default: '${version}'`));
assert.ok(read("examples/ci/github.yml").includes(`uses: opentrackplan/opentp-cli@v${version}`));
assert.ok(read("examples/ci/gitlab/job.yml").includes(`OPENTP_VERSION: "${version}"`));
assert.ok(read("examples/ci/gitlab/review-tracking-plan.sh").includes(`version=${version}\n`));
const skill = "skills/opentp-tracking-plan";
const agentGuide = read("docs/agents.md");
assert.ok(agentGuide.includes(`opentp-cli-${version}/skills/opentp-tracking-plan`));
assert.ok(agentGuide.includes(`/tree/v${version}/skills/opentp-tracking-plan`));
assert.ok(read(`${skill}/SKILL.md`).includes(`CLI ${version.split(".").slice(0, 2).join(".")}.x`));
for (const workflow of ["start", "import", "change"]) {
  assert.ok(read(`${skill}/references/${workflow}.md`).includes("opentp "));
}
const previous = json("schemas/spec/version.schema.json").const;
const november = json("schemas/spec-2026-11/version.schema.json").const;
const spec = json("schemas/spec-2026-12/version.schema.json").const;
assert.equal(previous, "2026-09");
assert.equal(november, "2026-11");
assert.equal(spec, "2026-12");
const help = read("src/cli/help.txt");
assert.ok(help.includes(`Also reads: ${november}, ${previous}`));
assert.doesNotMatch(help, /development build|working draft|draft \d{4}-\d{2}/i);
assert.ok(read("src/lib.rs").includes(`pub const SPEC_VERSION: &str = "${spec}";`));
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
assert.deepEqual(readdirSync(`schemas/spec-${november}`).sort(), files);
const current = files.map(name=>name.replace("dict.", "type.")).sort();
assert.deepEqual(readdirSync(`schemas/spec-${spec}`).sort(), current);
for (const name of current) {
  assert.equal(json(`schemas/spec-${spec}/${name}`).$id, `https://opentp.dev/schemas/${spec}/${name}`);
}
for (const name of files) {
  assert.equal(
    json(`schemas/spec-${november}/${name}`).$id,
    `https://opentp.dev/schemas/${november}/${name}`,
  );
  assert.equal(json(`schemas/spec/${name}`).$id, `https://opentp.dev/schemas/${previous}/${name}`);
}
assert.equal(
  json("schemas/opentp.cli.schema.json").$id,
  "https://opentp.dev/schemas/cli/opentp.cli.schema.json",
);
if (release) {
  assert.equal(tag, `v${version}`, "Use a new matching version for a new immutable tag");
  checkNotes(read("CHANGELOG.md"), version);
} else {
  checkCandidate(read("CHANGELOG.md"), version, process.env.GITHUB_REF);
}
if (binary) {
  const reported = execFileSync(resolve(binary), ["--version"], { encoding: "utf8" });
  checkBanner(reported, version, spec, [november, previous].join(", "));
}
if (repo || commit) {
  assert.ok(repo && commit, "Pass both the specification checkout and its reviewed commit");
  const git = (...args) => execFileSync("git", ["-C", repo, ...args], { encoding: "utf8" });
  assert.equal(git("rev-parse", "HEAD").trim(), commit, "Unexpected specification checkout");
  checkBundle(repo, `schemas/spec-${spec}`, `tests/data/spec-${spec}.json`);
  const refs = git(
    "for-each-ref",
    "--format=%(refname) %(objecttype) %(*objectname)",
    `refs/tags/${spec}`,
  );
  const published = checkSpecTag(spec, commit, refs, release);
  if (published) {
    checkNotes(read(resolve(repo, "CHANGELOG.md")), spec);
    console.log("Verified annotated spec tag", spec, "at", commit);
  } else {
    console.log("Rehearsing the reviewed spec commit before publication", commit);
  }
}
console.log("Verified opentp", version, "and specs", spec, november, previous);
