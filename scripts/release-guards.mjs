// Keep the release checks independent of the executable and of mutable Git refs.
import assert from "node:assert/strict";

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
