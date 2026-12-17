// Only the second pass (with the Rust CLI) uses these assertions. Run the
// unmodified suite first. A changed fixture or title must fail this adapter.
import assert from "node:assert/strict";

function assertions(source, title, first, replacement) {
  const pos = source.indexOf(`it("${title}"`);
  assert.ok(pos >= 0, title);
  const indent = source.slice(source.lastIndexOf("\n", pos) + 1, pos);
  const end = source.indexOf(`\n${indent}});`, pos);
  const begin = source.indexOf(first, pos);
  assert.ok(begin > pos && end > begin, title);
  return source.slice(0, begin) + replacement + source.slice(end);
}

export function redirectChanges(source, id) {
  source = source
    .replaceAll("a built-in or plugin check", "a built-in check")
    .replaceAll(
      "(custom steps: keygen.plugins in opentp.cli.yaml, or --external-transforms)",
      "(available: lower, upper, trim, replace, collapse, keep, to-camel-case, to-kebab, to-snake-case, to-underscore, transliterate, truncate)",
    )
    .replace(" (opentp mcp does not load generate.plugins)", "");

  // The reference fixture explicitly exercises the accepted conversion. The
  // default refusal, unchanged files and detailed preview have native tests.
  if (id.endsWith("/migrate/migrate.spec.ts")) {
    source = source.replace(
      "return migrate({ root, mode, cliConfig });",
      "return migrate({ root, mode, cliConfig, acceptRequiredValues: true });",
    );
  }
  if (id.endsWith("/migrate/command.spec.ts")) {
    source = source
      .replace(
        'main(["migrate", "--root", root])',
        'main(["migrate", "--root", root, "--accept-required-values"])',
      )
      .replace(
        '["changed", "created", "warnings", "manual", "summary"]',
        '["changed", "created", "warnings", "presenceChanges", "manual", "summary"]',
      );
  }
  if (id.endsWith("/cli.spec.ts")) {
    // The removed option itself now fails before generate.run path checks.
    source = source.replace(
      'for (const args of [[], ["--allow-plugins"]])',
      "for (const args of [[]])",
    );
    source = assertions(
      source,
      "exits 2 for a missing --external-* directory",
      "expect(stderr[0])",
      `expect(stderr[0]).toContain("Option '--external-rules' was removed");`,
    );
    source = assertions(
      source,
      "loads external rules from a relative directory",
      "expect(await main(",
      `expect(await main(["--json", "--root", root, "--external-rules", rulesDir])).toBe(EXIT_USAGE);
       expect(stderr[0]).toContain("Option '--external-rules' was removed");
       expect(stdout).toEqual([]);`,
    );
    source = assertions(
      source,
      "are not loaded without consent: one warning, and the run continues",
      "expect(await main(",
      `expect(await main(["--json", "--root", root])).toBe(EXIT_USAGE);
       expect(stderr.join(" ")).toContain("keygen.plugins");
       expect(stderr.join(" ")).toContain("checks.plugins");
       expect(stdout).toEqual([]);`,
    );
    source = assertions(
      source,
      "load with --allow-plugins or OPENTP_ALLOW_PLUGINS=1 (relative to the file)",
      "expect(await main(",
      `expect(await main(["--root", root, "--allow-plugins"])).toBe(EXIT_USAGE);
       expect(stderr[0]).toContain("Option '--allow-plugins' was removed");
       stderr.length = 0;
       process.env.OPENTP_ALLOW_PLUGINS = "1";
       expect(await main(["--root", root])).toBe(EXIT_USAGE);
       expect(stderr[0]).toContain("Unset OPENTP_ALLOW_PLUGINS");
       expect(stdout).toEqual([]);`,
    );
    source = assertions(
      source,
      "a missing plugin directory exits 2 when plugins are allowed",
      "expect(await main(",
      `expect(await main(["--root", root])).toBe(EXIT_USAGE);
       expect(stderr[0]).toContain("checks.plugins");
       expect(stderr[0]).toContain("JavaScript plugins are no longer supported");`,
    );
  }
  if (id.endsWith("/application.spec.ts")) {
    source = assertions(
      source,
      "never runs plugins named by the plan repository",
      "expect(await main(",
      `for (const args of [["validate"], ["generate", "json"]]) {
         expect(await main([...args, "--root", app])).toBe(EXIT_USAGE);
         expect(stderr.join(" ")).toContain("of the plan '../tracker'");
         expect(fs.readdirSync(markers)).toEqual([]);
       }
       expect(await main(["validate", "--root", plan])).toBe(EXIT_USAGE);
       expect(fs.readdirSync(markers)).toEqual([]);`,
    );
  }
  if (id.endsWith("/semantics.spec.ts")) {
    source = assertions(
      source,
      "is an unknownCheck with its own message that names the plugin gating",
      "const message =",
      `const root = writePlan(files);
       expect(await main(["validate", "--root", root])).toBe(EXIT_USAGE);
       expect(stderr.join(" ")).toContain("checks.plugins");
       expect(stdout).toEqual([]);
       files.cli = files.cli.replace("  plugins: [plugins/rules]\\n", "");
       expect(await main(["validate", "--root", writePlan(files)])).toBe(EXIT_USAGE);
       expect(stderr.join(" ")).toContain("checks.bindings.mine.rule: unknown rule 'my-rule'");
       expect(stdout).toEqual([]);`,
    );
  }
  if (id.endsWith("/fixtures.spec.ts")) {
    // The throwing rule is now unknown. Still check the complete diagnostic
    // set and severity overrides, including the additional unknown check.
    source = source
      .replace(
        / {2}\[\n {4}"auth\/1\/false\/check_throws.yaml",\n {4}"taxonomy.ticket",\n {4}"check throwing-check failed: lookup service unavailable",\n {2}\],\n/,
        "",
      )
      .replace(
        "const COVERAGE_INVALID_WARNINGS: ErrorTuple[] = [",
        `$&\n  ["opentp.yaml", "spec.events.taxonomy.ticket.checks.throwing-check", UNKNOWN_CHECK("throwing-check")],`,
      )
      .replace(
        'warning.rule === "unknownCheck")).toHaveLength(2)',
        'warning.rule === "unknownCheck")).toHaveLength(3)',
      )
      .replace(
        '      "spec.events.taxonomy.custom_id.checks.unknown-check",\n    ]);',
        '      "spec.events.taxonomy.custom_id.checks.unknown-check",\n      "spec.events.taxonomy.ticket.checks.throwing-check",\n    ]);',
      );
  }
  return source;
}
