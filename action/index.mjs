// Called directly by the Actions runner with its own Node runtime.
import { appendFileSync, mkdtempSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { acquire, environment, exact, execute, Failure, requireThat } from "./runtime.mjs";
import { repository } from "./repository.mjs";
import { comparison, render, validation } from "./report.mjs";

const modes = ["auto", "compare", "validate", "install"];
export function options(env) {
  const input = (key, fallback = "") => (env["INPUT_" + key] ?? fallback).trim();
  const version = exact(input("VERSION", "0.18.0"));
  const mode = input("MODE", "auto");
  const base = input("BASE");
  const policy = input("FAIL-ON", "breaking,new-overlap")
    .split(",")
    .map((s) => s.trim());
  const report = input("REPORT", "summary");
  const event = env.GITHUB_EVENT_NAME;
  requireThat(event !== "pull_request_target", "Use pull_request with read-only permissions.");
  requireThat(modes.includes(mode), "Unknown OpenTP mode.");
  requireThat(
    mode !== "auto" || ["push", "pull_request", "workflow_dispatch"].includes(event),
    "For this trigger, choose validate or compare explicitly.",
  );
  requireThat(
    (mode === "compare") === Boolean(base),
    "Only compare mode accepts and requires a full base commit.",
  );
  requireThat(
    policy.every((p) => ["breaking", "new-overlap"].includes(p)) && new Set(policy).size === policy.length,
    "Choose distinct supported diff policies.",
  );
  requireThat(["summary", "counts"].includes(report), "Choose summary or counts.");
  return {
    version,
    mode,
    base,
    policy,
    counts: report === "counts",
    root: input("ROOT", "."),
    compare: mode === "compare" || (mode === "auto" && event === "pull_request"),
  };
}

// Tests inject bytes at the network boundary. Production always resolves a
// fixed GitHub Releases URL and verifies the checksum and CLI banner.
export async function review(env, request = fetch) {
  const outputs = { validation: "skipped", comparison: "skipped" };
  const report = { outputs, code: 2, counts: true };
  let home,
    repo,
    keep = false;
  try {
    const o = options(env);
    report.counts = o.counts;
    if (o.mode !== "install") outputs.validation = "unavailable";
    if (o.compare) outputs.comparison = "unavailable";
    requireThat(env.RUNNER_TEMP && !/[\r\n]/.test(env.RUNNER_TEMP), "A runner temp directory is required.");
    home = mkdtempSync(join(env.RUNNER_TEMP, "opentp-"));
    const tools = environment(home);
    const exe = await acquire(o.version, home, request);
    const run = (args, cwd = home) => execute(exe, args, { cwd, env: tools.env });
    const banner = await run(["--version"]);
    requireThat(
      banner.code === 0 && banner.stdout.split(/\r?\n/)[0] === `opentp v${o.version} (spec 2026-12)`,
      "OpenTP version mismatch.",
    );
    outputs.version = o.version;
    if (o.mode === "install") {
      appendFileSync(env.GITHUB_PATH, home + "\n");
      keep = true;
      report.code = 0;
    } else {
      repo = repository(env, o.root, tools);
      if (o.compare) outputs.base = await repo.base(o.mode, o.base);
      const v = validation(
        await run(["validate", "--root", repo.plan, "--offline", "--json", "--locations"]),
      );
      report.validation = v;
      outputs.warnings = v.warnings.length;
      outputs.validation = !v.complete ? "incomplete" : v.success ? "passed" : "failed";
      if (!v.success) {
        report.code = 1;
        outputs.comparison = "skipped";
      } else if (o.compare) {
        const result = await run([
          "diff",
          "--root",
          repo.plan,
          "--base",
          outputs.base,
          "--fail-on",
          o.policy.join(","),
          "--json",
          "--locations",
        ]);
        const d = comparison(result, outputs.base, o.policy);
        report.diff = d;
        outputs.comparison = result.code === 0 ? "passed" : "failed";
        outputs.breaking = d.summary.breaking;
        outputs.review = d.summary.review;
        outputs["new-pairs"] = d.summary.newKeyPairs;
        report.code = result.code;
      } else report.code = 0;
    }
  } catch (error) {
    // Network exceptions can contain signed URLs. Never echo exceptions from
    // Git, the filesystem or a plan-controlled argument.
    report.problem =
      error instanceof Failure
        ? error.message
        : "OpenTP setup or execution failed. Verify the pinned release and runner checkout.";
  } finally {
    if (home && !keep) rmSync(home, { force: true, recursive: true, maxRetries: 3 });
  }
  const { summary, annotations } = await render(report, repo);
  return { code: report.code, outputs, summary, annotations };
}
export function publish(result, env, log = console.log) {
  for (const [key, value] of Object.entries(result.outputs))
    appendFileSync(env.GITHUB_OUTPUT, `${key}=${value}\n`);
  appendFileSync(env.GITHUB_STEP_SUMMARY, result.summary);
  for (const line of result.annotations) log(line);
  if (result.code)
    log(
      "::error title=OpenTP::" +
        (result.code === 1 ? "Review the tracking plan." : "Could not complete the required checks.") +
        " See the step summary.",
    );
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const result = await review(process.env);
    publish(result, process.env);
    process.exitCode = result.code;
  } catch {
    console.log("::error title=OpenTP::Failed to complete the OpenTP step or publish its result.");
    process.exitCode = 2;
  }
}
