// Deterministic plan, single-file export and diagnostic provenance costs.
import assert from "node:assert/strict";
import { spawnSync, spawn, execFileSync } from "node:child_process";
import { once } from "node:events";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { fileURLToPath } from "node:url";
import { render } from "../../action/report.mjs";
const name = (i) => "purchase_" + String(i).padStart(5, "0");
export function fixture(root, count, errors = 0) {
  mkdirSync(join(root, "events"), { recursive: true });
  writeFileSync(
    join(root, "opentp.yaml"),
    JSON.stringify({
      opentp: "2026-11",
      info: { title: "Review", version: "1" },
      spec: {
        paths: { events: { root: "/events", template: "{event}.yaml" } },
        events: {
          taxonomy: { event: { title: "Event", type: "string", required: true } },
          payload: {
            targets: { all: ["web"] },
            schema: {
              action: { type: "string" },
              price: { type: "integer", minimum: 0 },
              token: { type: "string" },
            },
          },
        },
      },
    }) + "\n",
  );
  for (let i = 0; i < count; i++) {
    const key = name(i);
    const schema = {
      action: { value: key },
      price: i < errors ? { value: -1 } : { required: true },
      token: {},
    };
    writeFileSync(
      join(root, "events", key + ".yaml"),
      JSON.stringify({ opentp: "2026-11", event: { key, payload: { schema } } }) + "\n",
    );
  }
}
function median(values) {
  return values.toSorted((a, b) => a - b)[Math.floor(values.length / 2)];
}
async function memory(exe, args, status) {
  if (process.platform === "win32") return null;
  let peak = 0;
  const child = spawn(exe, args, { stdio: "ignore" });
  const exit = once(child, "close");
  const poll = setInterval(() => {
    if (child.exitCode !== null) return;
    try {
      peak = Math.max(
        peak,
        Number(
          execFileSync("ps", ["-p", String(child.pid), "-o", "rss="], {
            stdio: ["ignore", "pipe", "ignore"],
          }),
        ),
      );
    } catch {}
  }, 5);
  try {
    assert.equal((await exit)[0], status);
    return peak || null;
  } finally {
    clearInterval(poll);
  }
}
async function benchmark(exe, output) {
  const root = mkdtempSync(join(tmpdir(), "opentp-bench-review-"));
  const file = join(root, "reference.html");
  const results = [];
  function run(args, status = 0) {
    const t = performance.now();
    const res = spawnSync(exe, args, { encoding: "utf8", timeout: 120000, maxBuffer: 32 * 1024 * 1024 });
    const ms = +(performance.now() - t).toFixed(3);
    assert.equal(res.status, status, res.stderr?.slice(0, 200));
    return { ms, stdout: res.stdout };
  }
  function record(data) {
    results.push(data);
    console.log(JSON.stringify(data));
  }
  try {
    for (const count of [100, 1000, 10000]) {
      fixture(root, count);
      const site = ["generate", "site", "--offline", "--root", root, "-o", file];
      run(site);
      const expected = readFileSync(file);
      const times = [];
      for (let i = 0; i < 5; i++) {
        times.push(run(site).ms);
        assert.ok(expected.equals(readFileSync(file)));
      }
      record({
        count,
        operation: "site",
        times,
        median: median(times),
        bytes: expected.length,
        sha256: createHash("sha256").update(expected).digest("hex"),
      });
      if (count === 100) continue;
      for (const errors of [0, 1, 1000]) {
        if (errors) fixture(root, errors, errors);
        const status = Number(errors !== 0);
        const base = ["validate", "--offline", "--json", "--root", root];
        const positions = [...base, "--locations"];
        const ordinary = JSON.parse(run(base, status).stdout);
        const located = JSON.parse(run(positions, status).stdout);
        assert.equal(ordinary.errors.length, errors);
        assert.ok(located.errors.every((row) => row.location?.line === 1));
        const values = [[], []];
        for (let i = 0; i < 5; i++)
          for (const index of i % 2 ? [1, 0] : [0, 1]) {
            values[index].push(run(index ? positions : base, status).ms);
          }
        const t = performance.now();
        const { annotations, summary } = await render(
          {
            outputs: {
              validation: errors ? "failed" : "passed",
              comparison: "skipped",
              warnings: located.warnings.length,
            },
            code: status,
            validation: located,
          },
          { checked: async (loc) => ({ path: loc.file, line: loc.line }) },
        );
        const renderMs = +(performance.now() - t).toFixed(3);
        assert.ok(annotations.length <= 10 && summary.length < 32768);
        record({
          count,
          errors,
          operation: "validate",
          times: values,
          median: values.map(median),
          sampledKiB: [await memory(exe, base, status), await memory(exe, positions, status)],
          annotations: annotations.length,
          renderMs,
        });
      }
    }
    writeFileSync(output, JSON.stringify(results) + "\n");
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url))
  await benchmark(resolve(process.argv[2]), process.argv[3]);
