import assert from "node:assert/strict";
import { test } from "node:test";
import { checkBanner, checkNotes, checkSpecTag } from "./release-guards.mjs";

const version = "0.12.2";
const spec = "2026-11";
const commit = "a".repeat(40);
const ref = `refs/tags/${spec}`;
const tag = `${ref} tag ${commit}`;

test("a rehearsal may use the reviewed commit before publication", () => {
  assert.equal(checkSpecTag(spec, commit, "", false), false);
  assert.throws(() => checkSpecTag(spec, commit, "", true), /Missing required/);
  for (const other of [`refs/heads/${spec}`, `${ref}-rc`, "refs/tags/2026-12"]) {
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
    for (const pin of ["main", "ci/spec-2026-11", commit.slice(0, 7)]) {
      assert.throws(() => checkSpecTag(spec, pin, tag, release), /full reviewed/);
    }
  }
});

test("a matching package version cannot hide a development banner or an old schema URL", () => {
  const expected = `opentp v${version} (spec ${spec})\nSchemas: https://opentp.dev/schemas/${spec}\nAlso reads: 2026-09\n`;
  const check = (text) => checkBanner(text, version, spec, "2026-09");
  check(expected);
  check(expected.replaceAll("\n", "\r\n"));
  for (const wrong of [
    `${expected}Development build with draft ${spec} support\n`,
    expected.replace(`/schemas/${spec}`, "/schemas/2026-09"),
    expected.replace("Also reads: 2026-09\n", ""),
    expected.replace(version, "0.12.1"),
  ]) {
    assert.throws(() => check(wrong), /development banner/);
  }
});

test("release notes require one dated section with its own content", () => {
  const section = `## [${version}] - 2026-12-17\n`;
  const next = "## [0.12.1] - 2026-12-17\nPrevious changes\n";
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
