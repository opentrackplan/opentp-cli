/**
 * Event drafts: a document that is not a file of the plan (yet), loaded as if it were the event
 * file at a path under the events root. Used by the MCP draft tools and by `opentp import`.
 */

import * as path from "node:path";
import type { KeygenConfig, OpenTPConfig } from "../types";
import { getMatchTemplateProblems } from "../util";
import {
  createEventLoadContext,
  type EventDocumentResult,
  type EventLoadIssue,
  loadEventDocument,
} from "./event";

/** What loading a draft needs of the plan */
export interface DraftPlan {
  config: OpenTPConfig;
  /** `spec.paths.events.template` */
  eventsTemplate: string;
  keygen: KeygenConfig | null | undefined;
  /** Absolute path of the events root */
  eventsPath: string;
}

/** Problems that make the events template unusable (no event can be loaded or placed) */
export function draftTemplateProblems(plan: Pick<DraftPlan, "eventsTemplate">): string[] {
  return getMatchTemplateProblems(plan.eventsTemplate);
}

/** Whether a path relative to the events root stays inside it (not empty, absolute or with `..`) */
export function isEventRelativePath(relativePath: string): boolean {
  return !(
    relativePath === "" ||
    path.isAbsolute(relativePath) ||
    /^[A-Za-z]:/.test(relativePath) ||
    relativePath.split("/").some((segment) => segment === "..")
  );
}

/**
 * Loads `readDocument()` as the event file at `relativePath` (relative to the events root; callers
 * check it with isEventRelativePath and the template with draftTemplateProblems first).
 */
export function loadEventDraft(
  plan: DraftPlan,
  relativePath: string,
  readDocument: () => unknown,
): { result: EventDocumentResult; keygenConfigured: boolean } {
  const contextIssues: EventLoadIssue[] = [];
  const context = createEventLoadContext(
    plan.config,
    plan.eventsTemplate,
    plan.keygen,
    contextIssues,
  );
  const result = loadEventDocument(
    context,
    relativePath,
    path.join(plan.eventsPath, relativePath),
    readDocument,
  );
  return { result, keygenConfigured: context.keygen !== null };
}
