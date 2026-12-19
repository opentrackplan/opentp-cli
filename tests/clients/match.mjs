// Map actual vendor calls back to the logical fields in this fixture. These
// projections are independent of the generators. They are not CLI adapters.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const [exe, ...clients] = process.argv.slice(2);
assert.ok(clients.length);
const read = (path) => JSON.parse(readFileSync(new URL(path, import.meta.url)));
const cases = read("cases.json");
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));

function logical(mode, call) {
  let fields, session;
  if (mode === "generic") {
    const { session: nested, ...payload } = call.payload;
    fields = payload;
    session = nested;
  } else {
    session = call.context?.[0]?.data;
    if (mode === "self") fields = { ...call.event.data };
    else if (call.category === "step_view") {
      assert.equal(String(Number(call.action)), call.action);
      fields = {
        event_name: call.category,
        step_index: Number(call.action),
        is_trial: session.trial,
        methods: session.methods,
      };
    } else fields = { event_name: call.category, auth_method: call.action };
  }
  if (session?.locale !== undefined) fields.locale = session.locale;
  if (session?.experiment !== undefined) fields.dimension_1 = session.experiment;
  return fields;
}

function check(hit, key, target, status = 0) {
  const run = spawnSync(
    resolve(exe),
    [
      "match",
      "-",
      "--root",
      "tests/clients/plan",
      "--target",
      target,
      "--current-only",
      "--expect",
      key,
      "--json",
    ],
    { env, encoding: "utf8", input: JSON.stringify(hit), timeout: 30000 },
  );
  if (run.error) throw run.error;
  assert.equal(run.status, status, run.stdout + run.stderr);
  const result = JSON.parse(run.stdout);
  assert.equal(result.expectationMet, status === 0);
  return result;
}

for (const client of clients) {
  const calls = read(`build/captures/${client}.json`);
  let total = 0;
  for (const mode of ["generic", "self", "structured"]) {
    assert.equal(calls[mode].length, cases.length);
    for (const [i, call] of calls[mode].entries()) {
      const { key, targets, logical: expected, version } = cases[i];
      const hit = logical(mode, call);
      assert.deepEqual(hit, expected);
      for (const target of targets) {
        const report = check(hit, key, target);
        assert.equal(report.outcome, "matched");
        assert.deepEqual(
          report.matches.map((m) => [m.key, m.version, m.current, m.extraCount, m.skippedChecks]),
          [[key, version, true, 0, []]],
        );
        total++;
      }
      if (key === "auth::login") check({ ...hit, auth_method: false }, key, "web", 1);
      else check(hit, key, "web", 1);
    }
  }
  console.log(
    `${client}: ${total} current matches and 9 counterexamples from captured calls passed`,
  );
}
