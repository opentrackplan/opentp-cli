// Keep the release checks independent of the executable and of mutable Git refs.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";

export function checkInvocation(ref, tag, binary, repo) {
  const release = Boolean(tag && tag !== "-");
  if (ref?.startsWith("refs/tags/")) {
    assert.ok(release, "A tag cannot choose rehearsal mode");
    assert.equal(tag, ref.slice("refs/tags/".length));
    if (binary) assert.ok(repo, "A release build requires the specification checkout");
  }
  return release;
}

export function checkCandidate(changelog, version, ref) {
  const branch = ref?.match(/^refs\/heads\/ci\/(\d+\.\d+\.\d+)$/)?.[1];
  if (!branch) return;
  assert.equal(branch, version, "The rehearsal branch and package versions must agree");
  const notes = changelog.replaceAll("\r\n", "\n");
  const sections = notes.split(/^## /m).slice(1);
  if (sections.some((s) => s.startsWith(`[${version}]`))) return checkNotes(notes, version);
  const draft = sections.find((s) => s.startsWith("[Unreleased]\n"));
  const [candidate, ...lines] = draft?.slice("[Unreleased]".length).trim().split("\n") ?? [];
  const review = candidate?.match(/^Candidate (\S+) reviewed on (\d{4}-\d{2}-\d{2})\.$/);
  assert.equal(review?.[1], version, "Expected dated notes for the candidate version");
  assert.ok(lines.join("\n").trim(), "Missing candidate notes");
}

export function checkBundle(reviewed, bundle, corpus) {
  const schemas = join(reviewed, "schemas");
  const names = (dir) => readdirSync(dir).filter((file) => file.endsWith(".json")).sort();
  assert.deepEqual(names(bundle), names(schemas), "The schema file sets differ");
  for (const name of names(schemas)) {
    assert.ok(readFileSync(join(bundle, name)).equals(readFileSync(join(schemas, name))),
      `The bundled ${name} differs from the reviewed specification`);
  }
  assert.ok(readFileSync(corpus).equals(readFileSync(join(reviewed, "conformance/cases.json"))),
    "The bundled conformance cases differ from the reviewed specification");
  const examples = join(dirname(corpus), "december");
  for (const id of ["orchard", "labels"]) {
    assert.ok(readFileSync(join(examples, id + ".json")).equals(
      readFileSync(join(reviewed, "conformance", id + ".json"))),
      `The ${id} hit expectations differ from the reviewed specification`);
    const source = join(reviewed, "examples", id);
    const local = join(examples, id);
    const docs = (root) => readdirSync(root, {recursive: true}).filter((f) => /\.ya?ml$/.test(f)).sort();
    assert.deepEqual(docs(local), docs(source), `The ${id} example file sets differ`);
    for (const file of docs(source)) {
      assert.ok(readFileSync(join(local, file)).equals(readFileSync(join(source, file))),
        `The ${id} example ${file} differs from the reviewed specification`);
    }
  }
}

export function checkSpecTag(spec, commit, refs, release) {
  assert.match(spec, /^\d{4}-(0[1-9]|1[0-2])$/);
  assert.match(commit, /^[0-9a-f]{40}$/, "Pin the full reviewed specification commit");
  const name = `refs/tags/${spec}`;
  const row = refs.split(/\r?\n/).find((line) => line.startsWith(`${name} `));
  if (!row) {
    assert.ok(!release, `Missing required annotated specification tag ${name}`);
    return false;
  }
  const [, type, target] = row.split(" ");
  assert.equal(type, "tag", `${name} must be an annotated tag`);
  assert.equal(target, commit, `${name} must point to the reviewed specification commit`);
  return true;
}

export function checkBanner(reported, version, spec, previous) {
  assert.equal(
    reported.replaceAll("\r\n", "\n"),
    `opentp v${version} (spec ${spec})\nSchemas: https://opentp.dev/schemas/${spec}\nAlso reads: ${previous}\n`,
    "The binary must identify the released formats without a development banner",
  );
}

export function checkNotes(changelog, version) {
  const sections = changelog.replaceAll("\r\n", "\n").split(/^## /m).slice(1);
  const matches = sections.filter((s) => s.startsWith(`[${version}]`));
  assert.equal(matches.length, 1, `Expected one changelog entry for ${version}`);
  const [heading, ...lines] = matches[0].split("\n");
  assert.match(heading, / - \d{4}-\d{2}-\d{2}$/);
  assert.equal(heading, `[${version}] - ${heading.slice(-10)}`);
  assert.ok(lines.join("\n").trim(), "Missing release notes");
}
