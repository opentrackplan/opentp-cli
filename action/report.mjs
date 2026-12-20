// Plan text, raw reports, examples and process diagnostics never become logs.
import { requireThat } from "./runtime.mjs";
const malformed = "OpenTP returned an incomplete or inconsistent report.";
const count = (n) => Number.isSafeInteger(n) && n >= 0;
function parse(result, stage) {
  requireThat(
    [0, 1].includes(result.code),
    stage === "validate"
      ? "Validation unavailable. Check the plan root, settings, CLI range and offline dependencies."
      : "Comparison unavailable. Check the plan directory, CLI ranges and files on both sides.",
  );
  let data;
  try {
    data = JSON.parse(result.stdout);
  } catch {}
  requireThat(data && typeof data === "object", malformed);
  return data;
}
export function validation(result) {
  const data = parse(result, "validate");
  const { events, errors, warnings, skippedChecks, complete, localValid, success } = data;
  requireThat(
    count(events) &&
      Array.isArray(errors) &&
      Array.isArray(warnings) &&
      Array.isArray(skippedChecks) &&
      errors.every((r) => r?.severity === "error" && typeof r.code === "string") &&
      warnings.every((r) => r?.severity === "warning" && typeof r.code === "string") &&
      complete === (skippedChecks.length === 0) &&
      localValid === (errors.length === 0) &&
      success === (complete && localValid) &&
      success === (result.code === 0),
    malformed,
  );
  return data;
}
export function comparison(result, base, policy) {
  const data = parse(result, "diff");
  const { summary: s, changes, newOverlaps, failedPolicies, changedIntersections } = data;
  requireThat(
    data.base?.commit === base &&
      s &&
      Array.isArray(changes) &&
      Array.isArray(newOverlaps) &&
      Array.isArray(changedIntersections) &&
      Array.isArray(failedPolicies) &&
      [
        s.changes,
        s.breaking,
        s.review,
        s.documentation,
        s.newKeyPairs,
        s.newVersionPairs,
        s.changedIntersections,
      ].every(count) &&
      s.changes === changes.length &&
      s.newVersionPairs === newOverlaps.length &&
      s.newKeyPairs <= s.newVersionPairs &&
      s.changedIntersections === changedIntersections.length &&
      s.newKeyPairs <= new Set(newOverlaps.map((p) => JSON.stringify(p.keys))).size &&
      newOverlaps.every(
        (p) => Array.isArray(p?.keys) && p.keys.length === 2 && p.keys.every((k) => typeof k === "string"),
      ) &&
      ["breaking", "review", "documentation"].every(
        (category) => s[category] === changes.filter((c) => c?.category === category).length,
      ) &&
      changes.every((c) =>
        ["breaking", "review", "documentation", "compatible", "declaration"].includes(c?.category),
      ),
    malformed,
  );
  const failures = policy.filter((p) => (p === "breaking" ? s.breaking : s.newVersionPairs));
  requireThat(
    JSON.stringify(failures) === JSON.stringify(failedPolicies) &&
      failures.length > 0 === (result.code === 1),
    malformed,
  );
  return data;
}

const safeKey = (s) =>
  typeof s === "string" && /^[\p{L}\p{N}_.:-]{1,80}$/u.test(s) && !s.includes(":::") ? s : "[event]";
const reasons = new Map([
  ["overlap", "Overlapping event definitions"],
  ["unmatchedEventPath", "Unmatched event path"],
  ["unknownCheck", "Unknown check"],
  ["membership", "Invalid field restriction"],
  ["historyAlias", "Invalid event history"],
  ["settings", "Check CLI settings"],
  ["configuration", "Check plan configuration"],
  ["dictionary", "Check dictionary"],
  ["eventFile", "Check event file"],
]);
const property = (s) =>
  s
    .replaceAll("%", "%25")
    .replaceAll("\r", "%0D")
    .replaceAll("\n", "%0A")
    .replaceAll(",", "%2C")
    .replaceAll(":", "%3A");
const quantity = (n, label) => n + " " + label + (n === 1 ? "" : "s");
function* details(validation, diff) {
  // Put policy failures before ordinary warnings in the bounded report.
  if (diff) {
    for (const change of diff.changes)
      if (change.category === "breaking") yield ["error", "Breaking change", [change.afterLocation]];
    for (const pair of diff.newOverlaps)
      yield [
        "warning",
        pair.reason === "newlyCurrent" ? "Overlap now affects both current versions" : "New overlap",
        [pair.locations?.[0], pair.locations?.[1]],
        pair.keys.map(safeKey),
      ];
  }
  if (validation)
    for (const rows of [validation.errors, validation.warnings]) {
      for (const row of rows)
        yield [row.severity, reasons.get(row.code) ?? "Check tracking plan", [row.location]];
    }
  if (diff)
    for (const change of diff.changes)
      if (change.category === "review") yield ["notice", "Review change", [change.afterLocation]];
}
export async function render(report, repo) {
  const { outputs: o, validation: v, diff, counts, problem } = report;
  const lines = [
    "## OpenTP | " + (problem ? "Check unavailable" : report.code ? "Changes requested" : "Passed"),
    "",
    "Validation **" + o.validation + "** · Comparison **" + o.comparison + "**",
    "",
  ];
  if (o.version) lines.push("OpenTP " + o.version + (o.base ? " · Compared with `" + o.base + "`" : ""), "");
  if (v)
    lines.push(
      "- " +
        [
          quantity(v.events, "event"),
          quantity(v.errors.length, "error"),
          quantity(o.warnings, "warning"),
          quantity(v.skippedChecks.length, "skipped check"),
        ].join(" · "),
    );
  if (diff) {
    const declarations = diff.changes.filter((c) => c.category === "declaration").length;
    lines.push(
      "- " +
        [
          quantity(o.breaking, "breaking change"),
          quantity(o.review, "review item"),
          ...(declarations ? [quantity(declarations, "declaration change")] : []),
          quantity(o["new-pairs"], "new key pair"),
          quantity(diff.newOverlaps.length, "new version pair"),
        ].join(" · "),
    );
  }
  if (problem) lines.push("", problem);
  if (v && !v.complete)
    lines.push("Required external checks were skipped offline. Review them in a trusted environment.");
  const annotations = [];
  if (!counts) {
    lines.push("");
    const seen = new Set();
    let omitted = 0;
    for (const [severity, label, locations, keys] of details(v, diff)) {
      const token = JSON.stringify([severity, label, locations.map((loc) => [loc?.file, loc?.line]), keys]);
      if (seen.has(token)) continue;
      if (seen.size >= 20) {
        omitted++;
        continue;
      }
      seen.add(token);
      const positions = new Set();
      for (const location of locations) {
        const found = location && (await repo.checked(location));
        if (!found) continue;
        const { path, line } = found;
        const related = keys ? " · related event" : "";
        const command = `::${severity} file=${property(path)},line=${line},title=OpenTP::${label}${related}`;
        if (annotations.length < 10 && !annotations.includes(command)) annotations.push(command);
        if (/^[\p{L}\p{N}._ /-]{1,240}$/u.test(path) && Buffer.byteLength(path) <= 300)
          positions.add("`" + path + "#L" + line + "`");
      }
      const where = positions.size ? [...positions].join(" · ") : "See the local report";
      const names = keys ? " (`" + keys.join("` and `") + "`)" : "";
      lines.push(`- ${label}${names} · ${where}`);
    }
    if (omitted) lines.push(`${omitted} further ${omitted === 1 ? "entry" : "entries"} omitted.`);
  }
  if (report.code)
    lines.push("", "Run `opentp validate --offline` locally and review the comparison with the same base.");
  const summary = lines.join("\n") + "\n";
  requireThat(Buffer.byteLength(summary) <= 32768, "Summary size limit exceeded.");
  return { summary, annotations };
}
