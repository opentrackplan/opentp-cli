import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PlanStore } from "../mcp/plan";
import { planImport, splitDocuments, writeImport } from "./index";

const OPENTP = `opentp: 2026-09
info: { title: Import, version: 1.0.0 }
spec:
  paths:
    events: { root: /events, template: "{area}/{event}.yaml" }
  events:
    taxonomy:
      area: { title: Area, type: string, required: true }
      event: { title: Event, type: string, required: true }
      description: { title: Description, type: string }
    payload:
      targets: { all: [web] }
      schema:
        event_action: { type: string }
        filter_name: { type: string }
        page_size: { type: integer }
`;

const event = (key: string, schema: string, taxonomy = "{}") => `opentp: 2026-09
event:
  key: ${key}
  taxonomy: ${taxonomy}
  payload:
    schema:
${schema
  .split("\n")
  .map((line) => `      ${line}`)
  .join("\n")}
`;

const dirs: string[] = [];

function makePlan(files: Record<string, string> = {}): string {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "opentp-import-"));
  dirs.push(root);
  fs.writeFileSync(path.join(root, "opentp.yaml"), OPENTP);
  fs.writeFileSync(
    path.join(root, "opentp.cli.yaml"),
    'opentp: 2026-09\nkeygen:\n  template: "{area}::{event}"\n',
  );
  fs.mkdirSync(path.join(root, "events"));
  for (const [file, text] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(root, "events", file)), { recursive: true });
    fs.writeFileSync(path.join(root, "events", file), text);
  }
  return root;
}

afterEach(() => {
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});

describe("splitDocuments", () => {
  it("splits on --- lines, keeps each text as written and skips empty documents", () => {
    const one = event("a::x", "event_action: { value: Open }");
    const two = event("a::y", "event_action: { value: Close }");
    expect(splitDocuments(`---\n${one}---\n\n---\n${two}...\n`)).toEqual([
      { index: 1, line: 2, text: one },
      { index: 2, line: 2 + one.split("\n").length + 2, text: two },
    ]);
  });
});

describe("planImport", () => {
  it("places every event at the path of its key and validates it", async () => {
    const root = makePlan();
    const plan = await new PlanStore(root).current();
    const source = [
      event(
        "catalog::apply_filters",
        'filter_name: { title: "Filter", required: true }',
        '{ description: "Apply" }',
      ),
      event("crm::open", "event_action: { value: Open }"),
    ].join("---\n");
    const result = await planImport(plan, source);
    expect(result.errors).toEqual([]);
    expect(result.events.map(({ key, file, replaces }) => ({ key, file, replaces }))).toEqual([
      { key: "catalog::apply_filters", file: "events/catalog/apply_filters.yaml", replaces: false },
      { key: "crm::open", file: "events/crm/open.yaml", replaces: false },
    ]);

    writeImport(plan, result.events);
    expect(fs.readFileSync(path.join(root, "events/crm/open.yaml"), "utf8")).toBe(
      event("crm::open", "event_action: { value: Open }"),
    );
    expect((await new PlanStore(root).current()).events).toHaveLength(2);
  });

  it("reports the errors of every document and plans no file when one is invalid", async () => {
    const plan = await new PlanStore(makePlan()).current();
    const source = [
      event("crm::open", "event_action: { value: Open }"),
      event("crm::bad", 'page_size: { value: "10" }\nfilterName: { title: X }'),
      "opentp: 2026-09\nevent:\n  taxonomy: {}\n",
      event("crm::open", "event_action: { value: Close }"),
    ].join("---\n");
    const result = await planImport(plan, source);
    expect(result.events).toEqual([]);
    expect(result.errors).toEqual([
      {
        document: 2,
        key: "crm::bad",
        path: "payload.web.schema.page_size.value",
        message: "Expected integer value, got string",
      },
      {
        document: 2,
        key: "crm::bad",
        path: "payload.web.schema.filterName",
        message: expect.stringMatching(
          /^Unknown field 'filterName'.*Did you mean 'filter_name'\?$/,
        ),
      },
      { document: 3, path: "event.key", message: "No event.key: the key gives the file path" },
      {
        document: 4,
        key: "crm::open",
        path: "event.key",
        message: "Duplicate event key: also in document 1",
      },
    ]);
  });

  it("replaces a file of the plan only with force, and marks it", async () => {
    const root = makePlan({ "crm/open.yaml": event("crm::open", "event_action: { value: Open }") });
    const plan = await new PlanStore(root).current();
    const source = event("crm::open", "event_action: { value: Opened }");
    const refused = await planImport(plan, source);
    expect(refused.events).toEqual([]);
    expect(refused.errors).toEqual([
      {
        document: 1,
        key: "crm::open",
        path: "",
        message: "events/crm/open.yaml already exists: run with --force to replace it",
      },
    ]);
    const result = await planImport(plan, source, { force: true });
    expect(result.errors).toEqual([]);
    expect(result.events.map((imported) => imported.replaces)).toEqual([true]);
  });

  it("refuses a path that would leave the events root", async () => {
    const root = makePlan();
    const plan = await new PlanStore(root).current();
    const result = await planImport(
      plan,
      event("x::open", "event_action: { value: Open }", "{ area: '..', event: open }"),
    );
    expect(result.errors).toEqual([
      {
        document: 1,
        key: "x::open",
        path: "event.taxonomy",
        message: "The path '../open.yaml' would leave the events root",
      },
    ]);
  });

  it("needs keygen or the path fields in taxonomy to place an event", async () => {
    const root = makePlan();
    fs.writeFileSync(path.join(root, "opentp.cli.yaml"), "opentp: 2026-09\n");
    const plan = await new PlanStore(root).current();
    const placed = await planImport(
      plan,
      event("crm::open", "event_action: { value: Open }", "{ area: crm, event: open }"),
    );
    expect(placed.errors).toEqual([]);
    expect(placed.events[0].file).toBe("events/crm/open.yaml");

    const unplaced = await planImport(plan, event("crm::open", "event_action: { value: Open }"));
    expect(unplaced.errors).toEqual([
      {
        document: 1,
        key: "crm::open",
        path: "event.taxonomy",
        message:
          "Cannot place the event: the path needs area, event (from event.taxonomy, or from the key with keygen in opentp.cli.yaml)",
      },
    ]);
  });
});

describe("opentp import", () => {
  it("writes the events, refuses an invalid file and writes nothing on --dry-run", async () => {
    const { main, EXIT_FAILURE, EXIT_OK } = await import("../cli");
    const out: string[] = [];
    const log = (...args: unknown[]) => out.push(args.join(" "));
    const spies = [
      vi.spyOn(console, "log").mockImplementation(log),
      vi.spyOn(console, "error").mockImplementation(log),
    ];
    try {
      const root = makePlan();
      const file = path.join(root, "task.yaml");
      fs.writeFileSync(
        file,
        [
          event("crm::open", "event_action: { value: Open }"),
          event("crm::close", "event_action: { value: Close }"),
        ].join("---\n"),
      );

      expect(await main(["import", file, "--root", root, "--dry-run"])).toBe(EXIT_OK);
      expect(fs.existsSync(path.join(root, "events/crm/open.yaml"))).toBe(false);

      out.length = 0;
      expect(await main(["import", file, "--root", root])).toBe(EXIT_OK);
      expect(out).toEqual([
        "  + events/crm/open.yaml  crm::open",
        "  + events/crm/close.yaml  crm::close",
        "✓ Wrote 2 event(s): 2 new, 0 replaced",
      ]);

      fs.writeFileSync(
        file,
        event("crm::shut", 'event_action: { value: Shut }\npage_size: { value: "x" }'),
      );
      out.length = 0;
      expect(await main(["import", file, "--root", root])).toBe(EXIT_FAILURE);
      expect(out).toEqual([
        "  ✗ document 1 (crm::shut) payload.web.schema.page_size.value: Expected integer value, got string",
        "✗ Nothing imported: 1 error(s) in 1 of 1 document(s)",
      ]);
      expect(fs.existsSync(path.join(root, "events/crm/shut.yaml"))).toBe(false);

      fs.writeFileSync(file, event("crm::open", "event_action: { value: Opened }"));
      out.length = 0;
      expect(await main(["import", file, "--root", root])).toBe(EXIT_FAILURE);
      expect(out).toEqual([
        "  ✗ document 1 (crm::open): events/crm/open.yaml already exists: run with --force to replace it",
        "✗ Nothing imported: 1 error(s) in 1 of 1 document(s)",
      ]);
      out.length = 0;
      expect(await main(["import", file, "--root", root, "--force"])).toBe(EXIT_OK);
      expect(out).toEqual([
        "  ~ events/crm/open.yaml  crm::open",
        "✓ Wrote 1 event(s): 0 new, 1 replaced",
      ]);
      expect(fs.readFileSync(path.join(root, "events/crm/open.yaml"), "utf8")).toContain("Opened");
    } finally {
      for (const spy of spies) spy.mockRestore();
    }
  });
});
