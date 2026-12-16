/**
 * `opentp import`: one YAML file with several event documents (separated by `---`) -> one file per
 * event at the path of the events template. Every document is validated against the plan (and the
 * other documents) first; with any error, nothing is written.
 */

import * as fs from "node:fs";
import * as path from "node:path";
import { draftTemplateProblems, isEventRelativePath, loadEventDraft } from "../core/draft";
import { errorsOnly, loadIssuesToErrors, warningsOnly } from "../core/validator";
import type { PlanSnapshot } from "../mcp/plan";
import type { ResolvedEvent, ValidationError } from "../types";
import { isYamlMapping } from "../util";
import { applyPattern, extractVariables, parsePattern } from "../util/pattern";
import { parseYaml } from "../util/yaml";

export interface ImportDocument {
  /** 1-based number of the document in the file */
  index: number;
  /** 1-based line where the document starts */
  line: number;
  text: string;
}

export interface ImportedEvent {
  document: number;
  key: string;
  /** Relative to the project root, e.g. "events/crm/open.yaml" */
  file: string;
  text: string;
  /** A file of the plan is at this path */
  replaces: boolean;
}

export interface ImportProblem {
  /** 1-based document number, or 0 for a problem in the plan itself */
  document: number;
  key?: string;
  path: string;
  message: string;
}

export interface ImportPlan {
  documents: number;
  events: ImportedEvent[];
  errors: ImportProblem[];
  warnings: ImportProblem[];
}

const SEPARATOR = /^---(\s.*)?$/;
const END = /^\.\.\.\s*$/;

/** Splits on `---` lines (and drops `...` lines); documents with only blanks or comments are left out */
export function splitDocuments(source: string): ImportDocument[] {
  const documents: ImportDocument[] = [];
  let lines: string[] = [];
  let start = 1;
  const flush = () => {
    const text = lines.join("\n");
    const meaningful = lines.some((line) => line.trim() !== "" && !line.trim().startsWith("#"));
    if (meaningful)
      documents.push({
        index: documents.length + 1,
        line: start,
        text: `${text.replace(/\n+$/, "")}\n`,
      });
    lines = [];
  };
  source.split(/\r?\n/).forEach((line, i) => {
    if (SEPARATOR.test(line)) {
      flush();
      start = i + 2;
    } else if (!END.test(line)) {
      lines.push(line);
    }
  });
  flush();
  return documents;
}

function pathVariables(template: string): string[] {
  return parsePattern(template)
    .filter((part) => part.type === "variable")
    .map((part) => part.value);
}

/** Path field values: taxonomy values written in the document, then the parts of the key (keygen) */
function placeValues(
  plan: PlanSnapshot,
  key: string,
  taxonomy: Record<string, unknown>,
): Record<string, string> {
  const fromKey = plan.keygen ? (extractVariables(key, plan.keygen.template) ?? {}) : {};
  const values: Record<string, string> = { ...fromKey };
  for (const [name, value] of Object.entries(taxonomy)) {
    if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
      values[name] = String(value);
    }
  }
  return values;
}

function problem(
  document: number,
  key: string | undefined,
  at: string,
  message: string,
): ImportProblem {
  return { document, ...(key === undefined ? {} : { key }), path: at, message };
}

export interface ImportOptions {
  /** Replace event files that are already at the path of an imported event */
  force?: boolean;
}

/** Probe an existing plan file without creating anything, including during --dry-run. */
function ignoresCase(configPath: string): boolean {
  const upper = path.join(path.dirname(configPath), path.basename(configPath).toUpperCase());
  const other = fs.statSync(upper, { bigint: true, throwIfNoEntry: false });
  if (!other) return false;
  const config = fs.statSync(configPath, { bigint: true });
  return other.dev === config.dev && other.ino === config.ino;
}

/** Existing files can have multiple names. New files can share a parent via a directory link. */
function destinationOf(file: string, foldCase: boolean): { id: string; exists: boolean } {
  let parent = file;
  let stat = fs.statSync(parent, { bigint: true, throwIfNoEntry: false });
  while (!stat && path.dirname(parent) !== parent) {
    parent = path.dirname(parent);
    stat = fs.statSync(parent, { bigint: true, throwIfNoEntry: false });
  }
  const prefix = stat ? `${stat.dev}:${stat.ino}` : parent;
  let suffix = path.relative(parent, file);
  if (foldCase) suffix = suffix.toLowerCase();
  if (process.platform === "darwin") suffix = suffix.normalize("NFC");
  return { id: `${prefix}/${suffix}`, exists: parent === file && !!stat };
}

/** Validates the documents and works out the file of each event; writes nothing */
export async function planImport(
  plan: PlanSnapshot,
  source: string,
  options: ImportOptions = {},
): Promise<ImportPlan> {
  const documents = splitDocuments(source);
  const errors: ImportProblem[] = [];
  const warnings: ImportProblem[] = [];
  const templateProblems = draftTemplateProblems(plan);
  if (templateProblems.length > 0) {
    return {
      documents: documents.length,
      events: [],
      errors: [
        problem(
          0,
          undefined,
          "spec.paths.events.template",
          `The events template of opentp.yaml is unusable (${templateProblems.join("; ")})`,
        ),
      ],
      warnings: [],
    };
  }
  const candidates: Array<ImportedEvent & { draft: ResolvedEvent }> = [];
  const byKey = new Map<string, number>();
  const destinations = new Map<string, ImportedEvent>();
  const foldCase = ignoresCase(plan.configPath);
  const fields = pathVariables(plan.eventsTemplate);

  for (const document of documents) {
    let parsed: unknown;
    try {
      parsed = parseYaml(document.text);
    } catch (error) {
      errors.push(
        problem(
          document.index,
          undefined,
          "",
          error instanceof Error ? error.message : String(error),
        ),
      );
      continue;
    }
    const event = isYamlMapping(parsed) && isYamlMapping(parsed.event) ? parsed.event : null;
    const key = event && typeof event.key === "string" && event.key !== "" ? event.key : undefined;
    if (key === undefined) {
      errors.push(
        problem(
          document.index,
          undefined,
          "event.key",
          "No event.key: the key gives the file path",
        ),
      );
      continue;
    }
    const first = byKey.get(key);
    if (first !== undefined) {
      errors.push(
        problem(document.index, key, "event.key", `Duplicate event key: also in document ${first}`),
      );
      continue;
    }
    byKey.set(key, document.index);

    const taxonomy = event && isYamlMapping(event.taxonomy) ? event.taxonomy : {};
    const values = placeValues(plan, key, taxonomy);
    if (fields.some((field) => values[field] === undefined || values[field] === "")) {
      errors.push(
        problem(
          document.index,
          key,
          "event.taxonomy",
          `Cannot place the event: the path needs ${fields.join(", ")} (from event.taxonomy, or from the key with keygen in opentp.cli.yaml)`,
        ),
      );
      continue;
    }
    const relativePath = applyPattern(plan.eventsTemplate, values, {});
    if (!isEventRelativePath(relativePath)) {
      errors.push(
        problem(
          document.index,
          key,
          "event.taxonomy",
          `The path '${relativePath}' would leave the events root`,
        ),
      );
      continue;
    }
    const { result } = loadEventDraft(plan, relativePath, () => parsed);
    if (result.status === "unmatched") {
      errors.push(
        problem(
          document.index,
          key,
          "",
          `The path '${relativePath}' does not match the events template`,
        ),
      );
      continue;
    }
    if (result.status === "failed") {
      errors.push(problem(document.index, key, result.issue.path, result.issue.message));
      continue;
    }
    const file = plan.eventsRoot ? `${plan.eventsRoot}/${relativePath}` : relativePath;
    // Key generation is optional. Two distinct keys can name the same output through taxonomy.
    // --force only replaces files on disk, never another document of this batch.
    const destination = destinationOf(result.event.filePath, foldCase);
    const firstAtPath = destinations.get(destination.id);
    if (firstAtPath) {
      errors.push(
        problem(
          document.index,
          key,
          "event.taxonomy",
          `${file} is also the destination of document ${firstAtPath.document} (${firstAtPath.key})`,
        ),
      );
      continue;
    }
    const existing = plan.events.find((planned) => planned.relativePath === relativePath);
    const elsewhere = plan.events.find(
      (planned) => planned.key === key && planned.relativePath !== relativePath,
    );
    if (elsewhere) {
      errors.push(
        problem(
          document.index,
          key,
          "event.key",
          `Duplicate event key: also used by ${plan.projectPath(elsewhere.filePath)}`,
        ),
      );
      continue;
    }
    const replaces = existing !== undefined || destination.exists;
    if (replaces && !options.force) {
      errors.push(
        problem(document.index, key, "", `${file} already exists: run with --force to replace it`),
      );
      continue;
    }
    const candidate = {
      document: document.index,
      key,
      file,
      text: document.text,
      replaces,
      draft: result.event,
    };
    destinations.set(destination.id, candidate);
    candidates.push(candidate);
  }

  const drafts = candidates.map((candidate) => candidate.draft);
  const results = loadIssuesToErrors(plan.dictIssues, []);
  if (drafts.length > 0) results.push(...(await plan.validateDrafts(drafts)).results);
  for (const draft of drafts) results.push(...plan.draftOverlaps(draft));
  const byPath = new Map(candidates.map((candidate) => [candidate.draft.relativePath, candidate]));
  const report = (list: ValidationError[], out: ImportProblem[]) => {
    for (const entry of list) {
      const candidate = byPath.get(entry.event);
      if (candidate) {
        out.push(problem(candidate.document, candidate.key, entry.path, entry.message));
      } else {
        const path = entry.path ? `${entry.event}.${entry.path}` : entry.event;
        out.push(problem(0, undefined, path, entry.message));
      }
    }
  };
  report(errorsOnly(results), errors);
  report(warningsOnly(results), warnings);

  const order = (a: ImportProblem, b: ImportProblem) => a.document - b.document;
  errors.sort(order);
  warnings.sort(order);
  return {
    documents: documents.length,
    events: errors.length > 0 ? [] : candidates.map(({ draft: _draft, ...imported }) => imported),
    errors,
    warnings,
  };
}

/** Writes the planned files (creating folders); returns their absolute paths */
export function writeImport(plan: PlanSnapshot, events: ImportedEvent[]): string[] {
  return events.map((event) => {
    const target = path.join(plan.root, event.file);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, event.text, { flag: event.replaces ? "w" : "wx" });
    return target;
  });
}
