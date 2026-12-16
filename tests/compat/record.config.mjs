// Use the original test factories and independent quadratic oracle directly.
// Write only disposable inputs and results. The reference files stay untouched.
import { defineConfig } from "vitest/config";

const capture = `
function capture(row) {
  fs.appendFileSync(process.env.OPENTP_REFERENCE_FILE, JSON.stringify(row, (_, v) =>
    v instanceof Map ? Object.fromEntries(v) : v instanceof Set ? [...v] : v) + "\\n")
}
function comparePlan(events, config, options = {}) {
  const result = findOverlaps(events, config, options)
  capture({ events, config, dictionaries: options.dictionaries ?? {},
    expected: overlapResults(result, "warning") })
  return result
}
`;

export default defineConfig({
  plugins: [
    {
      name: "capture-overlap-cases",
      enforce: "pre",
      transform(source, id) {
        if (!id.endsWith("/src/core/overlap.spec.ts")) return;
        return (
          source.replaceAll("findOverlaps(", "comparePlan(").replace(
            "expect(actual).toEqual(reference.results);",
            `
          expect(actual).toEqual(reference.results);
          capture({events, config: GENERATED_CONFIG, dictionaries: GENERATED_DICTIONARIES,
            pairs: reference.results, comparisons: reference.comparisons});
        `,
          ) + capture
        );
      },
    },
  ],
  test: { include: ["src/core/overlap.spec.ts"], globals: true },
});
