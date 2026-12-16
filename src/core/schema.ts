import Ajv, { type ErrorObject } from "ajv";
import dict from "../../schemas/spec/dict.schema.json";
import event from "../../schemas/spec/event.schema.json";
import field from "../../schemas/spec/field.schema.json";
import opentp from "../../schemas/spec/opentp.schema.json";
import version from "../../schemas/spec/version.schema.json";
import type { DocumentIssue } from "../types";
import { isYamlMapping } from "../util";
import { matchesFormat } from "./constraints";
import { eventCheckPath } from "./document";

// Immutable copies from the supported spec tag. Compile on first use and resolve every $ref
// locally, including in the standalone binary. Validation must never coerce or edit a plan.
const files = { opentp, event, dict };
let validator: Ajv | undefined;

function schemaValidator() {
  validator ??= new Ajv({
    schemas: [opentp, event, dict, field, version],
    formats: { date: (value: string) => matchesFormat("date", value) },
    strictTypes: false,
    allowMatchingProperties: true,
    ownProperties: true,
    inlineRefs: false,
    allErrors: true,
    verbose: true,
  });
  return validator;
}

/** JSON Pointer -> CLI path. Only array indices use brackets: a numeric version is a map key. */
function issuePath(document: unknown, error: ErrorObject): string | null {
  let path = "";
  let node = document;
  let parent: unknown;
  for (const token of error.instancePath.split("/").slice(1)) {
    const key = token.replaceAll("~1", "/").replaceAll("~0", "~");
    path += Array.isArray(node) ? `[${key}]` : path ? `.${key}` : key;
    if (!Array.isArray(node)) parent = node;
    node = (node as Record<string, unknown>)[key];
  }
  // The field, item and dictionary unions discriminate on type. Keep a value error only
  // from the matching branch, e.g. a number in a string dictionary, once at dict.values[i].
  if (
    error.schemaPath.includes("/oneOf/") &&
    (error.keyword !== "type" || !isYamlMapping(parent) || parent.type !== error.params.type)
  ) {
    return null;
  }
  const property = error.params.missingProperty ?? error.params.additionalProperty;
  return property === undefined ? path : path ? `${path}.${property}` : property;
}

/**
 * Ajv lists the failures of every alternative in a failed union. In particular a bad field in
 * payload.schema makes it try "schema" as a target id and every field as a version. Retain the
 * actual field errors and the outer union as a fallback, never those speculative diagnostics.
 */
function irrelevantAlternative(error: ErrorObject): boolean {
  const { parentSchema, schemaPath, data } = error;
  const { target, payloadVersion, versionedTarget } = event.definitions;
  if (parentSchema === payloadVersion)
    return !isYamlMapping(data) || !Object.hasOwn(data, "schema");
  if (
    parentSchema === target ||
    parentSchema === versionedTarget ||
    parentSchema === versionedTarget.allOf[0] ||
    schemaPath.startsWith("#/additionalProperties/anyOf")
  )
    return true;
  return /\/anyOf\/\d+\//.test(schemaPath);
}

function message(error: ErrorObject, path: string): string {
  switch (error.keyword) {
    case "required":
      return `Missing required field: ${path}`;
    case "additionalProperties":
      return `Unknown key '${error.params.additionalProperty}'`;
    case "enum":
      return `Expected one of: ${error.params.allowedValues.join(", ")}`;
    case "const":
      return `Expected ${JSON.stringify(error.params.allowedValue)}`;
    case "type": {
      const actual =
        error.data === null ? "null" : Array.isArray(error.data) ? "array" : typeof error.data;
      return `Expected ${error.params.type}, got ${actual}`;
    }
    case "oneOf":
    case "anyOf":
    case "not":
      return "Invalid value or combination of keywords for this schema";
    default:
      return `Value ${error.message}`;
  }
}

function containsPath(parent: string, child: string): boolean {
  return child === parent || child.startsWith(`${parent}.`) || child.startsWith(`${parent}[`);
}

/** Prefer a specific diagnostic from the document walk or semantic checks for the same problem. */
export function newSchemaIssues(
  issues: DocumentIssue[],
  known: { path: string }[],
): DocumentIssue[] {
  return issues.filter(
    ({ path }) =>
      !known.some((issue) => containsPath(path, issue.path) || containsPath(issue.path, path)),
  );
}

export function schemaIssues(file: keyof typeof files, document: unknown): DocumentIssue[] {
  const check = schemaValidator().getSchema(files[file].$id);
  if (!check) throw new Error(`Missing bundled schema: ${files[file].$id}`);
  if (check(document)) return [];

  const errors = check.errors ?? [];
  const issues = new Map<string, DocumentIssue>();
  const fallback = new Map<string, DocumentIssue>();
  for (const error of errors) {
    if (irrelevantAlternative(error)) continue;
    const { keyword } = error;
    const raw = issuePath(document, error);
    if (raw === null) continue;
    const path = file === "event" ? eventCheckPath(raw) : raw;
    const output = ["oneOf", "anyOf", "not"].includes(keyword) ? fallback : issues;
    if (!output.has(path)) output.set(path, { path, message: message(error, path) });
  }
  // Ajv reports children before their enclosing anyOf/oneOf. Prefer the most precise path.
  const results = [...issues.values()];
  for (const issue of fallback.values()) results.push(...newSchemaIssues([issue], results));
  // Diagnostic filtering must never turn a failed schema check into a successful one.
  return results.length ? results : [{ path: "", message: `Invalid ${file} document` }];
}
