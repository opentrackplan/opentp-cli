// Release-specific changes to the immutable 0.11 corpus. Keep the inputs,
// results and checksums from capture intact. Only adjust named cases.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

const root = new URL("../../", import.meta.url);
const read = (file) => readFileSync(new URL(file, root), "utf8");
export const [, version] = read("Cargo.toml").match(/^version = "([^"]+)"/m);
const range = ">=0.12 <0.13";
const oldRange = ">=0.11 <0.12";
const checksum = (data) => createHash("sha256").update(data).digest("hex");

// Independently specified from the January fixture, including the deprecated
// logout version and the platform constant inherited on mobile only.
function presenceChanges() {
  const all = ["web", "ios", "android"];
  const mobile = ["ios", "android"];
  const rows = [];
  function add(event, prefix, targets, ...fields) {
    for (const field of fields) {
      rows.push({
        file: `events/${event}.yaml`,
        path: `payload.${prefix}schema.${field}`,
        field,
        targets,
      });
    }
  }
  add("auth/login", "", all, "event_label", "event_name");
  add("auth/login", "", mobile, "platform");
  add("auth/login", "", all, "schema_version");
  for (const version of ["1.0.0", "2.0.0"]) {
    const prefix = `all.${version}.`;
    if (version === "2.0.0") add("auth/logout", prefix, all, "event_name");
    add("auth/logout", prefix, mobile, "platform");
    add("auth/logout", prefix, all, "schema_version");
  }
  add(
    "checkout/purchase",
    "mobile.",
    mobile,
    "event_name",
    "platform",
    "quantity",
    "schema_version",
  );
  add("checkout/purchase", "web.", ["web"], "event_label", "event_name", "price", "schema_version");
  return rows;
}

export function applyReleaseChanges(suite) {
  const settings = "tests/data/migrate-2026-01.expected/opentp.cli.yaml";
  const oldSettings = suite.inputs[settings];
  const updated = oldSettings.replace(oldRange, range);
  assert.notEqual(updated, oldSettings);
  assert.equal(updated, read(settings));
  suite.inputs[settings] = updated;

  for (const test of suite.cases) {
    const expected = test.expected;
    switch (test.id) {
      case "version":
      case "help":
        expected.stdout = expected.stdout
          .replace("v0.11.0", `v${version}`)
          .replace("(spec 2026-09)", "(spec 2026-11)");
        if (test.id === "version") {
          expected.stdout =
            expected.stdout.replace("/schemas/2026-09", "/schemas/2026-11") +
            "Also reads: 2026-09\n";
        } else {
          expected.stdout = expected.stdout
            .replace("(spec 2026-11)\n", "$&Also reads: 2026-09\n")
            .replace(
              "Upgrade a 2026-01 tracking plan to 2026-09 (rewrites only what changes;\n                         plan repositories only)",
              "Upgrade 2026-01 to 2026-09 by default. Use --to 2026-11 for the latest\n                         format (plan repositories only)",
            )
            .replace(
              "  --dry-run                        Write nothing; show what would change\n",
              "$&  --to 2026-11                     Upgrade a 2026-01 or 2026-09 plan after checking all proposed changes\n  --accept-required-values         Accept making all reported optional constants required\n",
            )
            .replace(
              /^ {2}--(?:allow-plugins|external-[a-z]+).*\n|^ {2}OPENTP_ALLOW_PLUGINS.*\n/gm,
              "",
            )
            .replace(/^Plugin directories given.*\n.*\n.*\n/m, "")
            .replace("its plugins and webhook bindings", "its webhook bindings")
            .replace(
              "Report these tool rules as errors: overlap, unknownCheck",
              "Report these tool rules as errors:\n                                   overlap, unknownCheck, unmatchedEventPath",
            );
        }
        break;
      case "unsupported-plan-version":
        expected.stderr = expected.stderr.replace(
          'opentp 0.11.0 reads 2026-09. Run "opentp migrate" to upgrade it',
          `opentp ${version} reads 2026-09 and 2026-11. Run "opentp migrate" for 2026-09 or "opentp migrate --to 2026-11" for 2026-11`,
        );
        break;
      case "example-extensions":
      case "invalid":
        expected.stdout = expected.stdout.replaceAll(
          "not a built-in or plugin check",
          "not a built-in check",
        );
        break;
      case "external-rule": {
        const usage = suite.cases.find((entry) => entry.id === "usage").expected.stderr;
        expected.exit = 2;
        expected.stdout = "";
        expected.stderr = usage.replace(
          "Unknown command 'valdiate'",
          "Option '--external-rules' was removed in opentp 0.12. JavaScript plugins are no longer supported. Remove plugin settings and flags. Use built-in checks, transforms or generators, or compile a custom Rust build.",
        );
        break;
      }
      case "migration-check":
      case "migration-dry":
      case "migration-write": {
        const { manual, summary, ...report } = JSON.parse(expected.stdout.replace(oldRange, range));
        expected.stdout = `${JSON.stringify({ ...report, presenceChanges: presenceChanges(), manual, summary }, null, 2)}\n`;
        if (test.id === "migration-write") {
          test.args.push("--accept-required-values");
          const file = settings.replace(".expected/", "/");
          assert.equal(expected.fileChanges[file], checksum(oldSettings));
          expected.fileChanges[file] = checksum(updated);
        }
        break;
      }
      case "mcp-smoke":
        assert.deepEqual(test.args.splice(3), [
          "--external-transforms",
          "tests/data/mcp-noisy-plugins/transforms",
          "--external-rules",
          "tests/data/mcp-noisy-plugins/rules",
        ]);
        break;
    }
  }
}
