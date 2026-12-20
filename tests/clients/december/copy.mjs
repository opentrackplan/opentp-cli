// Run the actual HTTP snippets in a separate consumer. No hand-coded imports
// of record or enum types can conceal a missing or incorrect import.
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { snippets } from "../copy.mjs";
import { write } from "../../compat/service.mjs";

export async function copied(binary, language, pkg = "opentp.generated") {
  const temp = mkdtempSync(join(tmpdir(), "opentp-copy-"));
  const target = {ts: "web", kotlin: "android", swift: "ios"}[language];
  try {
    const plan = join(temp, "orchard");
    cpSync(new URL("../../data/december/orchard", import.meta.url), plan, { recursive: true });
    if (language === "kotlin") {
      write(plan, "opentp.cli.yaml", {
        opentp: "2026-12", generate: {run: [{generator: "kotlin", package: pkg, target, output: "Analytics.kt"}]},
      });
    }
    const keys = ["auth::login", "auth::signup", "auth::social", "checkout::purchase", "profile::save"];
    const { calls, imports } = await snippets(binary, plan, language, target, keys);
    if (language === "kotlin") {
      return [
        "import " + pkg + ".Analytics",
        ...imports,
        "fun copied() {",
        "    val keys = mutableListOf<String>()",
        "    val analytics = Analytics { key, _ -> keys.add(key) }",
        ...calls.map(call => "    check(" + call + ")"),
        "    check(keys == listOf(" + keys.map(k => JSON.stringify(k)).join(", ") + "))",
        "}",
      ].join("\n");
    }
    if (language === "swift") {
      return [
        "import Orchard",
        ...imports,
        "func copied() {",
        "    var keys: [String] = []",
        "    let analytics = Analytics { key, _ in keys.append(key) }",
        ...calls.map(call => "    precondition(" + call + ")"),
        "    precondition(keys == " + JSON.stringify(keys) + ")",
        "}",
      ].join("\n");
    }
    const labels = join(temp, "labels");
    cpSync(new URL("../../data/december/labels", import.meta.url), labels, {recursive: true});
    const event = join(labels, "events/Open - Panel - Cart - Summary.yaml");
    writeFileSync(event, readFileSync(event, "utf8")
      .replace("label: {}", "label: {required: true}")
      .replace("labels: {}", "labels: {required: true, minItems: 1}")
      .replace("item: {}", "item: {required: true}"));
    const composite = await snippets(binary, labels, language, target, ["cart::open"]);
    return [
      'import {createAnalytics} from "./orchard.js"',
      'import {createAnalytics as labels} from "./labels.js"',
      ...imports,
      ...composite.imports,
      "const hits: Record<string, unknown>[] = []",
      "const tracker = {send(key: string, data: Record<string, unknown>) { hits.push({key, ...data}) }}",
      "{ const analytics = createAnalytics(tracker)",
      ...calls,
      "}",
      "{ const analytics = labels(tracker)",
      ...composite.calls,
      "}",
      "console.log(JSON.stringify(hits))",
    ].join("\n");
  } finally {
    rmSync(temp, {recursive: true, force: true});
  }
}

if (import.meta.main) {
  const [, , binary, language, out] = process.argv;
  writeFileSync(out, await copied(binary, language));
}
