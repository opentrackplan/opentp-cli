import { basename, dirname } from "node:path";
import { call } from "./generators.mjs";

const snapshots = new WeakMap();

export function loadEvents(path, template, config, options = {}) {
  const local = structuredClone(config);
  const root = options.skipFiles ? path : dirname(path);
  local.spec.paths.events = { root: options.skipFiles ? "/" : `/${basename(path)}`, template };
  const input = { root, config: local, settings: { keygen: options.keygen } };
  const result = call({ op: "loadEvents", ...input });
  snapshots.set(result.events, input);
  return result;
}
export function validateEvents(events) {
  const input = snapshots.get(events);
  if (!input) throw Error("Missing load snapshot");
  return call({ op: "validateEvents", ...input, events });
}
export function fixture(root, config, cli, options) {
  const settings = structuredClone(cli?.config ?? {});
  settings.checks ??= {};
  settings.checks.severity = { ...settings.checks.severity, ...options.severities };
  return call({ op: "fixture", root, config, settings, rules: options.externalRules });
}
export const splitDocuments = (source) => call({ op: "splitDocuments", source });
export const planImport = (plan, source, options = {}) =>
  call({ op: "planImport", root: plan.root, source, force: options.force });
export const migrate = (options) => call({ op: "migrate", ...options });
export const cliRange = (version) => call({ op: "cliRange", version });
export const normalizeText = (name) => call({ op: "normalizeText", name });
export const words = (name) => call({ op: "words", name });
export const trigrams = (name) => call({ op: "trigrams", name });
export const eventDocument = (event) => call({ op: "eventDocument", event });
export class TrigramIndex {
  constructor(documents) {
    this.documents = documents;
  }
  search(name, limit) {
    return call({ op: "search", documents: this.documents, name, limit });
  }
}
