import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { checkBanner, checkBundle, checkCandidate, checkInvocation, checkNotes, checkSpecTag } from "./release-guards.mjs";

const version = "0.18.0";
const spec = "2026-12";
const commit = "a".repeat(40);
const ref = `refs/tags/${spec}`;
const tag = `${ref} tag ${commit}`;

test("a rehearsal may use the reviewed commit before publication", () => {
  assert.equal(checkSpecTag(spec, commit, "", false), false);
  assert.throws(() => checkSpecTag(spec, commit, "", true), /Missing required/);
  for (const other of [`refs/heads/${spec}`, `${ref}-rc`, "refs/tags/2026-11"]) {
    assert.throws(
      () => checkSpecTag(spec, commit, `${other} tag ${commit}`, true),
      /Missing required/,
    );
  }
});

test("only an annotated tag on the full reviewed commit is accepted", () => {
  for (const release of [false, true]) {
    assert.equal(checkSpecTag(spec, commit, `${tag}\n`, release), true);
    assert.throws(() => checkSpecTag(spec, commit, `${ref} commit `, release), /annotated/);
    assert.throws(() => checkSpecTag(spec, "b".repeat(40), tag, release), /reviewed/);
    for (const pin of ["main", "ci/2026-12", commit.slice(0, 7)]) {
      assert.throws(() => checkSpecTag(spec, pin, tag, release), /full reviewed/);
    }
  }
});

test("a matching package version cannot hide a development banner or an old schema URL", () => {
  const expected = `opentp v${version} (spec ${spec})\nSchemas: https://opentp.dev/schemas/${spec}\nAlso reads: 2026-11, 2026-09\n`;
  const check = (text) => checkBanner(text, version, spec, "2026-11, 2026-09");
  check(expected);
  check(expected.replaceAll("\n", "\r\n"));
  for (const wrong of [
    `${expected}Development build with draft ${spec} support\n`,
    expected.replace(`/schemas/${spec}`, "/schemas/2026-09"),
    expected.replace("Also reads: 2026-11, 2026-09\n", ""),
    expected.replace("2026-11, ", ""),
    expected.replace(version, "0.17.0"),
  ]) {
    assert.throws(() => check(wrong), /development banner/);
  }
});

test("release notes require one dated section with its own content", () => {
  const section = `## [${version}] - 2026-12-17\n`;
  const next = "## [0.17.0] - 2026-12-20\nPrevious changes\n";
  checkNotes(`${section}New changes\n${next}`, version);
  for (const notes of [
    next,
    `${section}\n${next}`,
    `${section}Text\n${section}`,
    `## [${version}]\nText`,
  ]) {
    assert.throws(() => checkNotes(notes, version));
  }
});

test("a tag cannot opt into rehearsal and a rehearsal cannot use another version's notes", () => {
  const branch = "refs/heads/ci/" + version;
  const published = "refs/tags/v" + version;
  const draft = `## [Unreleased]\n\nCandidate ${version} reviewed on 2026-12-20.\n\nNew features.\n`;
  assert.equal(checkInvocation(branch, "-", "bin", "repo"), false);
  assert.equal(checkInvocation(published, "v" + version, "bin", "repo"), true);
  assert.throws(() => checkInvocation(published, "-", "bin", "repo"), /rehearsal/);
  assert.throws(() => checkInvocation(published, "v" + version, "bin"), /checkout/);
  checkCandidate(draft, version, branch);
  checkCandidate(`## [${version}] - 2026-12-20\nNotes`, version, branch);
  assert.throws(() => checkCandidate(draft, "0.17.0", branch), /versions/);
  assert.throws(() => checkCandidate(draft.replace(version, "0.17.0"), version, branch), /dated/);
  assert.throws(() => checkCandidate(draft.replace("New features.", ""), version, branch), /Missing/);
  assert.throws(() => checkNotes(draft, version));
});

test("reject a changed schema, file list or corpus even with the reviewed commit checked out", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "opentp-guard-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const corpus = join(dir, "bundle.json");
  const schemas = join(dir, "schemas");
  const bundle = join(dir, "bundle");
  for (const folder of [schemas, bundle, join(dir, "conformance")]) mkdirSync(folder);
  for (const folder of [schemas, bundle]) writeFileSync(join(folder, "type.schema.json"), "{}\n");
  for (const path of [corpus, join(dir, "conformance/cases.json")]) writeFileSync(path, "[]\n");
  for (const id of ["orchard", "labels"]) {
    for (const folder of ["examples", "december"]) {
      mkdirSync(join(dir, folder, id, "types"), { recursive: true });
      writeFileSync(join(dir, folder, id, "types/Item.yaml"), "type: integer\n");
    }
    for (const folder of ["conformance", "december"]) {
      writeFileSync(join(dir, folder, id + ".json"), "[]\n");
    }
  }
  const verify = () => checkBundle(dir, bundle, corpus);
  verify();
  const type = join(dir, "december/orchard/types/Item.yaml");
  writeFileSync(type, "type: string\n");
  assert.throws(verify, /orchard example .*Item\.yaml/);
  writeFileSync(type, "type: integer\n");
  const hits = join(dir, "december/labels.json");
  writeFileSync(hits, "[{}]\n");
  assert.throws(verify, /labels hit expectations/);
  writeFileSync(hits, "[]\n");
  verify();
  writeFileSync(corpus, "[]");
  assert.throws(verify, /conformance/);
  writeFileSync(join(bundle, "type.schema.json"), "{}\r\n");
  assert.throws(verify, /type\.schema\.json/);
  writeFileSync(join(bundle, "dict.schema.json"), "{}\n");
  assert.throws(verify, /file sets/);
});
