import type { TrackerFieldBinding, TrackerTargetBinding } from "../../cliconfig/tracker";
import { getDictValues } from "../../core/dict";
import { targetIds } from "../../core/fields";
import { isAlwaysPresent } from "../../core/overlap";
import { BaseFieldCache } from "../../core/payload";
import type { ArrayItems, Field, ResolvedEvent, ScalarValue } from "../../types";
import type {
  EffectiveTargetPayload,
  GeneratorContext,
  GeneratorDefinition,
  GeneratorResult,
} from "../types";
import { exportName, propertyKey } from "./names";

/**
 * TypeScript generator: one self-contained module per target. Every event becomes a function that
 * calls the tracker of the target with the payload already laid out by the tracker binding of
 * opentp.cli.yaml; the module imports nothing. The application passes in the tracker functions
 * (structurally typed), and `createAnalytics(tracker)` returns every event as a method nested by
 * the folders of its event file.
 *
 * Tracker types: `snowplow` (self-describing events with `tracker.event`, structured events with
 * `tracker.structured`) and `generic` (an injected `send(key, payload)`; also the binding without a
 * `tracker` section). Other types stop the generator.
 *
 * Options:
 *   --target <id>    The target (default: the only target of the plan)
 *   --output <path>  Output file path (default: stdout)
 */
export const tsGenerator: GeneratorDefinition = {
  name: "ts",
  description: "TypeScript module: one typed tracking function per event, calling the tracker",

  generate(context: GeneratorContext): GeneratorResult {
    const target = pickTarget(context);
    const content = renderModule(context, target);
    if (context.options.output) {
      return { files: [{ path: context.options.output as string, content }] };
    }
    return { stdout: content };
  },
};

export function pickTarget(context: GeneratorContext): string {
  const targets = targetIds(context.config);
  const wanted = context.options.target;
  if (wanted !== undefined) {
    if (typeof wanted !== "string" || !targets.includes(wanted)) {
      throw new Error(
        `Unknown target '${String(wanted)}' (targets: ${targets.join(", ") || "none"})`,
      );
    }
    return wanted;
  }
  if (targets.length === 1) return targets[0];
  throw new Error(
    targets.length === 0
      ? "The plan has no targets (spec.events.payload.targets.all)"
      : `The plan has several targets: choose one with --target (${targets.join(", ")})`,
  );
}

// --- Types ---------------------------------------------------------------------------------------

type Values = readonly ScalarValue[];

export function lookupValues(
  source: { enum?: ScalarValue[]; dict?: string },
  context: GeneratorContext,
): Values | null {
  if (Array.isArray(source.enum) && source.enum.length > 0) return source.enum;
  if (typeof source.dict === "string") {
    const values = getDictValues(source.dict, context.dictionaries);
    if (values !== null && values.length > 0) return values;
  }
  return null;
}

function literal(value: ScalarValue): string {
  if (typeof value === "number" && !Number.isFinite(value)) return "number";
  return JSON.stringify(value);
}

function union(values: Values): string {
  return [...new Set(values.map(literal))].join(" | ");
}

function scalarType(type: string | undefined): string {
  switch (type) {
    case "string":
      return "string";
    case "number":
    case "integer":
      return "number";
    case "boolean":
      return "boolean";
    default:
      return "string | number | boolean";
  }
}

/** The TypeScript type of a field (enum and dict values of this field only) */
export function fieldType(field: Field, context: GeneratorContext): string {
  if (field.type === "array") {
    const items: ArrayItems = field.items ?? {};
    const values = lookupValues(items, context);
    const item = values !== null ? union(values) : scalarType(items.type);
    return item.includes(" | ") ? `(${item})[]` : `${item}[]`;
  }
  const values = lookupValues(field, context);
  return values !== null ? union(values) : scalarType(field.type);
}

/** Whether every value of the field is a string (its type, or its enum and dict values) */
function isStringField(field: Field, context: GeneratorContext): boolean {
  if (field.type === "string") return true;
  const values = lookupValues(field, context);
  return values?.every((value) => typeof value === "string") ?? false;
}

function isNumberField(field: Field, context: GeneratorContext): boolean {
  if (field.type === "number" || field.type === "integer") return true;
  const values = lookupValues(field, context);
  return values?.every((value) => typeof value === "number") ?? false;
}

// --- Comments ------------------------------------------------------------------------------------

/** Comment text: never closes the comment early */
function commentLines(text: string): string[] {
  return text
    .replaceAll("*/", "*\\/")
    .split(/\r?\n/)
    .map((line) => line.trimEnd());
}

function jsdoc(lines: string[], indent: string): string {
  while (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
  if (lines.length === 0) return "";
  if (lines.length === 1) return `${indent}/** ${lines[0]} */\n`;
  const body = lines.map((line) => (line === "" ? `${indent} *` : `${indent} * ${line}`));
  return `${indent}/**\n${body.join("\n")}\n${indent} */\n`;
}

function fieldDoc(field: Field, indent: string): string {
  const lines: string[] = [];
  if (typeof field.title === "string" && field.title !== "")
    lines.push(...commentLines(field.title));
  if (typeof field.description === "string" && field.description !== "") {
    if (lines.length > 0) lines.push("");
    lines.push(...commentLines(field.description));
  }
  if (field.example !== undefined) {
    if (lines.length > 0) lines.push("");
    lines.push(...commentLines(`@example ${JSON.stringify(field.example)}`));
  }
  return jsdoc(lines, indent);
}

function taxonomyText(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value);
}

function eventDoc(event: ResolvedEvent, context: GeneratorContext, indent = ""): string {
  const lines = [`\`${event.key}\``];
  const taxonomy = context.config.spec.events.taxonomy ?? {};
  const entries = Object.entries(event.taxonomy ?? {}).filter(
    ([, value]) => value !== undefined && value !== null && value !== "",
  );
  if (entries.length > 0) {
    lines.push("");
    for (const [name, value] of entries) {
      const title = Object.hasOwn(taxonomy, name) ? taxonomy[name]?.title : undefined;
      const [first, ...rest] = commentLines(taxonomyText(value));
      lines.push(`- ${title || name}: ${first}`, ...rest.map((line) => `  ${line}`));
    }
  }
  const lifecycle = event.lifecycle;
  if (lifecycle?.status === "deprecated") {
    const parts = [
      lifecycle.deprecatedReason,
      lifecycle.replacedBy && `Use ${lifecycle.replacedBy}`,
    ]
      .filter((part): part is string => typeof part === "string" && part !== "")
      .join(". ");
    lines.push("", ...commentLines(`@deprecated${parts ? ` ${parts}` : ""}`));
  }
  return jsdoc(lines, indent);
}

// --- Binding -------------------------------------------------------------------------------------

/** The binding of the target, or the generic one (every field under its own name) */
export function targetBinding(context: GeneratorContext, target: string): TrackerTargetBinding {
  const resolved = context.tracker?.[target];
  if (resolved) return resolved;
  const lookup = (dict: string) => getDictValues(dict, context.dictionaries);
  const base = new BaseFieldCache(context.config, lookup).forTarget(target);
  const fields: TrackerTargetBinding["fields"] = {};
  for (const name of base.keys()) {
    Object.defineProperty(fields, name, {
      value: { path: name, segments: [name] },
      enumerable: true,
      writable: true,
      configurable: true,
    });
  }
  return { type: "generic", contexts: {}, fields };
}

const SUPPORTED = ["snowplow", "generic"];

/** Structured Snowplow events: the columns they carry, and the two that must always be sent */
const STRUCT_COLUMNS: Record<string, { property: string; kind: "string" | "number" }> = {
  se_category: { property: "category", kind: "string" },
  se_action: { property: "action", kind: "string" },
  se_label: { property: "label", kind: "string" },
  se_property: { property: "property", kind: "string" },
  se_value: { property: "value", kind: "number" },
};
const STRUCT_REQUIRED = ["se_category", "se_action"] as const;

// --- Payload expressions -------------------------------------------------------------------------

/** A nested object literal: segment -> expression or nested object */
type Tree = Map<string, string | Tree>;

function place(tree: Tree, segments: readonly string[], expression: string, where: string): void {
  let level = tree;
  for (const [index, segment] of segments.entries()) {
    const last = index === segments.length - 1;
    const node = level.get(segment);
    if (last) {
      if (node !== undefined) throw new Error(`${where}: two fields at the same path`);
      level.set(segment, expression);
      return;
    }
    if (typeof node === "string") throw new Error(`${where}: a field path lies inside another`);
    let next = node;
    if (next === undefined) {
      next = new Map();
      level.set(segment, next);
    }
    level = next;
  }
}

function renderTree(tree: Tree, indent: string): string {
  if (tree.size === 0) return "{}";
  const lines = [...tree].map(([segment, node]) => {
    const value = typeof node === "string" ? node : renderTree(node, `${indent}  `);
    return `${indent}  ${propertyKey(segment, true)}: ${value},`;
  });
  return `{\n${lines.join("\n")}\n${indent}}`;
}

function constantKey(name: string): string {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name) ? `.${name}` : `[${JSON.stringify(name)}]`;
}

// --- Events --------------------------------------------------------------------------------------

/** A param of an event: its plan field and the name the function takes it by */
interface Param {
  field: string;
  name: string;
  definition: Field;
  required: boolean;
  type: string;
}

interface RenderedEvent {
  event: ResolvedEvent;
  /** `track<Name>` */
  fn: string;
  /** `<Name>Params`, or null without params */
  paramsType: string | null;
  params: Param[];
  code: string;
}

/** Helpers the module needs, emitted once */
interface Needs {
  compact: boolean;
  contexts: boolean;
  selfDescribing: boolean;
  structured: boolean;
}

function capitalize(name: string): string {
  return name.charAt(0).toUpperCase() + name.slice(1);
}

function fieldEntry(
  binding: TrackerTargetBinding,
  placed: Record<string, TrackerFieldBinding> | undefined,
  field: string,
): TrackerFieldBinding | undefined {
  if (placed && Object.hasOwn(placed, field)) return placed[field];
  return Object.hasOwn(binding.fields, field) ? binding.fields[field] : undefined;
}

function renderEvent(
  event: ResolvedEvent,
  effective: EffectiveTargetPayload,
  name: string,
  target: string,
  binding: TrackerTargetBinding,
  context: GeneratorContext,
  needs: Needs,
): RenderedEvent {
  const where = `Event '${event.key}' on target ${target}`;
  const placed =
    binding.events && Object.hasOwn(binding.events, event.key)
      ? binding.events[event.key]
      : undefined;
  const fields = effective?.fields ?? {};
  const version = effective?.current;
  const deprecatedVersion =
    version !== undefined && effective?.versions?.[version]?.deprecated === true;

  const params: Param[] = [];
  const names = new Map<string, string>();
  const data: Tree = new Map();
  const contexts = new Map<string, Tree>();
  const struct = new Map<string, string>();
  const present = new Set<string>();

  for (const [field, definition] of Object.entries(fields)) {
    const entry = fieldEntry(binding, placed, field);
    if (entry === undefined) throw new Error(`${where}: field '${field}' has no tracker path`);
    if (entry.setBy) continue;

    const fixed = definition.value !== undefined;
    const required = fixed || isAlwaysPresent(definition, deprecatedVersion);
    let expression: string;
    if (fixed) {
      expression = JSON.stringify(definition.value);
    } else {
      const paramName = exportName(field) ?? field;
      const other = names.get(paramName);
      if (other !== undefined) {
        throw new Error(
          `Event '${event.key}': fields '${other}' and '${field}' are both the param '${paramName}'`,
        );
      }
      names.set(paramName, field);
      params.push({
        field,
        name: paramName,
        definition,
        required,
        type: fieldType(definition, context),
      });
      expression = `params.${paramName}`;
    }

    const segments = entry.segments;
    if (binding.type === "generic") {
      place(data, segments, expression, where);
      continue;
    }

    // Snowplow
    const [root, second, ...rest] = segments;
    if (root === "atomic") {
      const column = STRUCT_COLUMNS[second ?? ""];
      if (binding.structured !== true || column === undefined) {
        throw new Error(
          `${where}: field '${field}' travels in atomic.${second}, which a tracking call cannot set per event (mark it setBy in the tracker binding of opentp.cli.yaml)`,
        );
      }
      if (required) present.add(second);
      struct.set(column.property, convert(expression, definition, column.kind, fixed, context));
    } else if (root === "contexts") {
      let tree = contexts.get(second);
      if (tree === undefined) {
        tree = new Map();
        contexts.set(second, tree);
      }
      place(tree, rest, expression, where);
    } else if (root === "event") {
      if (binding.structured === true) {
        throw new Error(
          `${where}: field '${field}' travels in event.*, which structured events (tracker.structured) do not have`,
        );
      }
      place(data, segments.slice(1), expression, where);
    } else {
      throw new Error(`${where}: field '${field}' has an unknown Snowplow path '${entry.path}'`);
    }
  }

  if (binding.structured === true) {
    const missing = STRUCT_REQUIRED.filter((column) => !present.has(column));
    if (missing.length > 0) {
      throw new Error(
        `${where}: a structured Snowplow event (tracker.structured) needs a field always sent to ${missing.map((column) => `atomic.${column}`).join(" and ")}`,
      );
    }
  }

  const fn = `track${capitalize(name)}`;
  const paramsType = params.length > 0 ? `${capitalize(name)}Params` : null;
  const lines: string[] = [];
  if (paramsType !== null) {
    const members = params.map(
      (param) =>
        `${fieldDoc(param.definition, "  ")}  ${propertyKey(param.name)}${param.required ? "" : "?"}: ${param.type};`,
    );
    lines.push(`export type ${paramsType} = {\n${members.join("\n")}\n};\n\n`);
  }
  const optional = params.every((param) => !param.required) ? " = {}" : "";
  const signature =
    paramsType !== null ? `tracker: Tracker, params: ${paramsType}${optional}` : "tracker: Tracker";

  const contextList = [...contexts].map(
    ([alias, tree]) =>
      `    { schema: CONTEXTS${constantKey(alias)}, data: ${renderTree(tree, "    ")} },`,
  );
  const contextArg = contextList.length > 0 ? `[\n${contextList.join("\n")}\n  ]` : "[]";
  if (contextList.length > 0) needs.contexts = true;

  let call: string;
  if (binding.type === "generic") {
    needs.compact = true;
    call = `  tracker.send(${JSON.stringify(event.key)}, compact(${renderTree(data, "  ")}) ?? {});`;
  } else if (binding.structured === true) {
    needs.structured = true;
    const members = [...struct].map(([property, value]) => `    ${property}: ${value},`);
    call = `  tracker.trackStructEvent(structured({\n${members.join("\n")}\n  }, ${contextArg}));`;
  } else {
    needs.selfDescribing = true;
    call = `  tracker.trackSelfDescribingEvent(selfDescribing(${renderTree(data, "  ")}, ${contextArg}));`;
  }

  lines.push(
    `${eventDoc(event, context)}export function ${fn}(${signature}): void {\n${call}\n}\n`,
  );
  return { event, fn, paramsType, params, code: lines.join("") };
}

/** An expression of the kind a structured event column takes (string or number) */
function convert(
  expression: string,
  field: Field,
  kind: "string" | "number",
  fixed: boolean,
  context: GeneratorContext,
): string {
  if (fixed) {
    const value = field.value;
    if (kind === "string") return JSON.stringify(String(value));
    const number = Number(value);
    if (!Number.isFinite(number)) {
      throw new Error(`The fixed value ${JSON.stringify(value)} of atomic.se_value is no number`);
    }
    return String(number);
  }
  if (kind === "string" && isStringField(field, context)) return expression;
  if (kind === "number" && isNumberField(field, context)) return expression;
  const cast = kind === "string" ? "String" : "Number";
  return `${expression} === undefined ? undefined : ${cast}(${expression})`;
}

// --- Analytics object ----------------------------------------------------------------------------

/** A method of the analytics object, or a group of them */
type AnalyticsNode =
  | { kind: "method"; file: string; rendered: RenderedEvent }
  | { kind: "group"; file: string; children: Map<string, AnalyticsNode> };

/** The segments of an event's method: the folders of its event file, then the file name */
function methodSegments(event: ResolvedEvent): string[] {
  const parts = event.relativePath.replace(/\.ya?ml$/i, "").split("/");
  return parts.map((part) => {
    const name = exportName(part);
    if (name === null) {
      throw new Error(
        `Event '${event.key}': '${part}' in ${event.relativePath} has no letter or digit to name a method`,
      );
    }
    return name;
  });
}

function analyticsTree(rendered: readonly RenderedEvent[]): Map<string, AnalyticsNode> {
  const root = new Map<string, AnalyticsNode>();
  for (const item of rendered) {
    const segments = methodSegments(item.event);
    const file = item.event.relativePath;
    let level = root;
    for (const [index, segment] of segments.entries()) {
      const node = level.get(segment);
      const last = index === segments.length - 1;
      if (node === undefined) {
        const created: AnalyticsNode = last
          ? { kind: "method", file, rendered: item }
          : { kind: "group", file, children: new Map() };
        level.set(segment, created);
        if (created.kind === "group") level = created.children;
        continue;
      }
      if (last || node.kind === "method") {
        throw new Error(
          `Event files '${node.file}' and '${file}': '${segments.slice(0, index + 1).join(".")}' is both a method and a group of the analytics object`,
        );
      }
      level = node.children;
    }
  }
  return root;
}

function renderNodes(
  nodes: Map<string, AnalyticsNode>,
  indent: string,
  context: GeneratorContext,
): string {
  return [...nodes]
    .map(([segment, node]) => {
      const property = propertyKey(segment, true);
      if (node.kind === "group") {
        return `${indent}${property}: {\n${renderNodes(node.children, `${indent}  `, context)}${indent}},\n`;
      }
      const { event, fn, paramsType, params } = node.rendered;
      const doc = eventDoc(event, context, indent);
      if (paramsType === null) return `${doc}${indent}${property}: () => ${fn}(tracker),\n`;
      const optional = params.every((param) => !param.required) ? "?" : "";
      return `${doc}${indent}${property}: (params${optional}: ${paramsType}) => ${fn}(tracker, params),\n`;
    })
    .join("");
}

// --- Module --------------------------------------------------------------------------------------

function trackerInterface(binding: TrackerTargetBinding): string {
  if (binding.type === "generic") {
    return `/** Sends one event: its key and its payload, laid out by the tracker binding of opentp.cli.yaml */
export interface Tracker {
  send(key: string, payload: Record<string, unknown>): void;
}
`;
  }
  const method =
    binding.structured === true
      ? "trackStructEvent(event: StructuredEvent): void;"
      : "trackSelfDescribingEvent(event: SelfDescribingEvent): void;";
  return `export type SelfDescribingJson = { schema: string; data: Record<string, unknown> };
${
  binding.structured === true
    ? `export type StructuredEvent = {
  category: string;
  action: string;
  label?: string;
  property?: string;
  value?: number;
  context?: SelfDescribingJson[];
};`
    : "export type SelfDescribingEvent = { event: SelfDescribingJson; context?: SelfDescribingJson[] };"
}

/**
 * The Snowplow function this module calls. The functions of \`@snowplow/browser-tracker\` fit as
 * they are; with the JavaScript tag, wrap it:
 * \`{ ${binding.structured === true ? 'trackStructEvent: (event) => window.snowplow("trackStructEvent", event)' : 'trackSelfDescribingEvent: (event) => window.snowplow("trackSelfDescribingEvent", event)'} }\`
 */
export interface Tracker {
  ${method}
}
`;
}

function renderHelpers(needs: Needs): string {
  const parts: string[] = [];
  if (needs.compact || needs.contexts || needs.selfDescribing || needs.structured) {
    parts.push(`/** Drops undefined values and the objects they leave empty */
function compact(value: Record<string, unknown>): Record<string, unknown> | undefined {
  const out: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value)) {
    const kept =
      item !== null && typeof item === "object" && !Array.isArray(item)
        ? compact(item as Record<string, unknown>)
        : item;
    if (kept !== undefined) out[key] = kept;
  }
  return Object.keys(out).length > 0 ? out : undefined;
}
`);
  }
  if (needs.contexts || needs.selfDescribing || needs.structured) {
    parts.push(`/** The contexts that carry a value */
function contexts(list: SelfDescribingJson[]): SelfDescribingJson[] | undefined {
  const kept: SelfDescribingJson[] = [];
  for (const { schema, data } of list) {
    const value = compact(data);
    if (value !== undefined) kept.push({ schema, data: value });
  }
  return kept.length > 0 ? kept : undefined;
}
`);
  }
  if (needs.selfDescribing) {
    parts.push(`function selfDescribing(
  data: Record<string, unknown>,
  list: SelfDescribingJson[],
): SelfDescribingEvent {
  const event: SelfDescribingEvent = { event: { schema: EVENT, data: compact(data) ?? {} } };
  const context = contexts(list);
  if (context !== undefined) event.context = context;
  return event;
}
`);
  }
  if (needs.structured) {
    parts.push(`function structured(
  fields: {
    category: string;
    action: string;
    label?: string | undefined;
    property?: string | undefined;
    value?: number | undefined;
  },
  list: SelfDescribingJson[],
): StructuredEvent {
  const event: StructuredEvent = { category: fields.category, action: fields.action };
  if (fields.label !== undefined) event.label = fields.label;
  if (fields.property !== undefined) event.property = fields.property;
  if (fields.value !== undefined) event.value = fields.value;
  const context = contexts(list);
  if (context !== undefined) event.context = context;
  return event;
}
`);
  }
  return parts.join("\n");
}

function renderAppFields(
  context: GeneratorContext,
  target: string,
  binding: TrackerTargetBinding,
): string {
  const lookup = (dict: string) => getDictValues(dict, context.dictionaries);
  const base = new BaseFieldCache(context.config, lookup).forTarget(target);
  const lines: string[] = [];
  for (const [name, entry] of Object.entries(binding.fields)) {
    if (entry.setBy !== "app") continue;
    const field = base.get(name)?.field ?? {};
    const optional = isAlwaysPresent(field, false) ? "" : "?";
    lines.push(
      `${fieldDoc(field, "  ")}  ${propertyKey(name)}${optional}: ${fieldType(field, context)};`,
    );
  }
  if (lines.length === 0) return "";
  return `/** Fields the application sets once in the tracker (setBy.app in opentp.cli.yaml); no tracking function takes them */\nexport type AppFields = {\n${lines.join("\n")}\n};\n`;
}

function renderModule(context: GeneratorContext, target: string): string {
  const binding = targetBinding(context, target);
  if (!SUPPORTED.includes(binding.type)) {
    throw new Error(
      `Tracker type ${binding.type} is not supported by the ts generator yet (supported: ${SUPPORTED.join(", ")})`,
    );
  }
  if (binding.type === "snowplow" && binding.event === undefined && binding.structured !== true) {
    throw new Error(
      "A Snowplow binding needs tracker.event (self-describing events) or tracker.structured: true (structured events) in opentp.cli.yaml",
    );
  }

  const events: Array<{ event: ResolvedEvent; effective: EffectiveTargetPayload; name: string }> =
    [];
  const names = new Map<string, string>();
  const problems: string[] = [];
  for (const event of context.events) {
    const payload = context.effective(event);
    if (!Object.hasOwn(payload, target)) continue;
    const name = exportName(event.key);
    if (name === null) {
      problems.push(`Event '${event.key}': the key has no letter or digit to name its function`);
      continue;
    }
    const other = names.get(name);
    if (other !== undefined) {
      problems.push(
        `Events '${other}' and '${event.key}' are both the function 'track${capitalize(name)}'`,
      );
      continue;
    }
    names.set(name, event.key);
    events.push({ event, effective: payload[target], name });
  }
  if (problems.length > 0) throw new Error(problems.join("; "));

  const needs: Needs = {
    compact: false,
    contexts: false,
    selfDescribing: false,
    structured: false,
  };
  const rendered = events.map(({ event, effective, name }) =>
    renderEvent(event, effective, name, target, binding, context, needs),
  );
  const tree = analyticsTree(rendered);

  const info = context.config.info;
  const constants: string[] = [];
  if (needs.selfDescribing && binding.event !== undefined) {
    constants.push(`const EVENT = ${JSON.stringify(binding.event)};`);
  }
  if (needs.contexts) {
    const entries = Object.entries(binding.contexts).map(
      ([alias, uri]) => `  ${propertyKey(alias, true)}: ${JSON.stringify(uri)},`,
    );
    constants.push(`const CONTEXTS = {\n${entries.join("\n")}\n} as const;`);
  }

  const parts = [
    `// Generated by \`opentp generate ts\` from ${info.title} ${String(info.version)}, target ${target}.\n// Do not edit: change the tracking plan and generate again.\n`,
    trackerInterface(binding),
    renderAppFields(context, target, binding),
    constants.length > 0 ? `${constants.join("\n\n")}\n` : "",
    renderHelpers(needs),
    ...rendered.map(({ code }) => code),
    `/**\n * Every event as a method, nested by the folders of its event file:\n * \`analytics.<folder>.<file>(params)\`. Using it keeps every event of the module in the bundle;\n * import single \`track*\` functions to keep only those.\n */\nexport function createAnalytics(tracker: Tracker) {\n  return {\n${renderNodes(tree, "    ", context)}  };\n}\n`,
  ];
  return parts.filter((part) => part !== "").join("\n");
}
