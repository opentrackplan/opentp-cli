import type { TrackerTargetBinding } from "../../cliconfig/tracker";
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
 * TypeScript generator: one module per target for @opentp/sdk (the contract is
 * docs/generated-code.md of opentp-sdk).
 *
 * The module exports `AppFields` (the setBy.app fields), `binding` (where every field travels on
 * the target) and one `EventDefinition` per event: its key, its fixed values and, as a type, its
 * params (the other fields without setBy).
 *
 * Options:
 *   --target <id>    The target (default: the only target of the plan)
 *   --output <path>  Output file path (default: stdout)
 */
export const tsGenerator: GeneratorDefinition = {
  name: "ts",
  description: "TypeScript module for @opentp/sdk: one typed definition per event",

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

function valueLiteral(value: unknown): string {
  return JSON.stringify(value);
}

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
  const body = lines.length > 0 ? `{\n${lines.join("\n")}\n}` : "Record<string, never>";
  return `/** Fields the application sets once (setBy.app in opentp.cli.yaml) */\nexport type AppFields = ${body};\n`;
}

function renderBinding(target: string, binding: TrackerTargetBinding, planVersion: string): string {
  const lines = [
    `  target: ${JSON.stringify(target)},`,
    `  planVersion: ${JSON.stringify(planVersion)},`,
    `  type: ${JSON.stringify(binding.type)},`,
  ];
  if (binding.event !== undefined) lines.push(`  event: ${JSON.stringify(binding.event)},`);
  if (binding.structured === true) lines.push("  structured: true,");
  const contexts = Object.entries(binding.contexts);
  lines.push(
    contexts.length === 0
      ? "  contexts: {},"
      : `  contexts: {\n${contexts
          .map(([alias, uri]) => `    ${propertyKey(alias, true)}: ${JSON.stringify(uri)},`)
          .join("\n")}\n  },`,
  );
  const fields = Object.entries(binding.fields).map(([name, entry]) => {
    const setBy = entry.setBy ? `, setBy: ${JSON.stringify(entry.setBy)}` : "";
    return `    ${propertyKey(name, true)}: { path: [${entry.segments.map((segment) => JSON.stringify(segment)).join(", ")}]${setBy} },`;
  });
  lines.push(fields.length === 0 ? "  fields: {}," : `  fields: {\n${fields.join("\n")}\n  },`);
  return `/** Where every field travels on target ${target} (tracker binding of opentp.cli.yaml) */\nexport const binding: Binding<AppFields> = {\n${lines.join("\n")}\n};\n`;
}

/** Structured Snowplow events: category and action must always be sent */
const STRUCT_REQUIRED = ["se_category", "se_action"] as const;

/** A param of an event: its plan field and the name the analytics object takes it by */
interface Param {
  field: string;
  name: string;
  definition: Field;
  required: boolean;
  type: string;
}

interface RenderedEvent {
  code: string;
  params: Param[];
}

function renderEvent(
  event: ResolvedEvent,
  effective: EffectiveTargetPayload,
  name: string,
  target: string,
  binding: TrackerTargetBinding,
  context: GeneratorContext,
): RenderedEvent {
  const placed =
    binding.events && Object.hasOwn(binding.events, event.key)
      ? binding.events[event.key]
      : undefined;
  const fields = effective?.fields ?? {};
  const version = effective?.current;
  const deprecatedVersion =
    version !== undefined && effective?.versions?.[version]?.deprecated === true;

  const values: string[] = [];
  const params: string[] = [];
  const paramInfo: Param[] = [];
  const names = new Map<string, string>();
  const present = new Set<string>();
  for (const [field, definition] of Object.entries(fields)) {
    const entry =
      placed && Object.hasOwn(placed, field)
        ? placed[field]
        : Object.hasOwn(binding.fields, field)
          ? binding.fields[field]
          : undefined;
    if (entry?.setBy) continue;
    const column = entry?.segments[0] === "atomic" ? entry.segments[1] : undefined;
    if (definition.value !== undefined) {
      values.push(`    ${propertyKey(field, true)}: ${valueLiteral(definition.value)},`);
      if (column !== undefined) present.add(column);
      continue;
    }
    const required = isAlwaysPresent(definition, deprecatedVersion);
    if (required && column !== undefined) present.add(column);
    const type = fieldType(definition, context);
    params.push(
      `${fieldDoc(definition, "  ")}  ${propertyKey(field)}${required ? "" : "?"}: ${type};`,
    );
    const paramName = exportName(field) ?? field;
    const other = names.get(paramName);
    if (other !== undefined) {
      throw new Error(
        `Event '${event.key}': fields '${other}' and '${field}' are both '${paramName}' in the analytics object`,
      );
    }
    names.set(paramName, field);
    paramInfo.push({ field, name: paramName, definition, required, type });
  }

  if (binding.structured === true) {
    const missing = STRUCT_REQUIRED.filter((column) => !present.has(column));
    if (missing.length > 0) {
      throw new Error(
        `Event '${event.key}' on target ${target}: a structured Snowplow event (tracker.structured) needs a field always sent to ${missing.map((column) => `atomic.${column}`).join(" and ")}`,
      );
    }
  }

  const paramsType = params.length > 0 ? `{\n${params.join("\n")}\n}` : "Record<string, never>";
  const body = [`  key: ${JSON.stringify(event.key)},`];
  if (version !== undefined) body.push(`  version: ${JSON.stringify(version)},`);
  body.push(values.length > 0 ? `  values: {\n${values.join("\n")}\n  },` : "  values: {},");
  const own = Object.entries(placed ?? {}).filter(([field]) => Object.hasOwn(fields, field));
  if (own.length > 0) {
    const lines = own.map(
      ([field, entry]) =>
        `    ${propertyKey(field, true)}: { path: [${entry.segments.map((segment) => JSON.stringify(segment)).join(", ")}] },`,
    );
    body.push(`  fields: {\n${lines.join("\n")}\n  },`);
  }
  return {
    code: `${eventDoc(event, context)}export const ${name}: EventDefinition<${paramsType}> = {\n${body.join("\n")}\n};\n`,
    params: paramInfo,
  };
}

/** A method of the analytics object, or a group of them */
type AnalyticsNode =
  | { kind: "method"; key: string; event: ResolvedEvent; name: string; params: Param[] }
  | { kind: "group"; key: string; children: Map<string, AnalyticsNode> };

function analyticsTree(
  entries: ReadonlyArray<{ event: ResolvedEvent; name: string; params: Param[] }>,
): Map<string, AnalyticsNode> {
  const root = new Map<string, AnalyticsNode>();
  for (const { event, name, params } of entries) {
    const segments = event.key.split("::").map((segment) => exportName(segment));
    if (segments.some((segment) => segment === null)) {
      throw new Error(`Event '${event.key}': a key segment has no letter or digit to name it`);
    }
    let level = root;
    for (const [index, segment] of (segments as string[]).entries()) {
      const node = level.get(segment);
      const last = index === segments.length - 1;
      if (node === undefined) {
        const created: AnalyticsNode = last
          ? { kind: "method", key: event.key, event, name, params }
          : { kind: "group", key: event.key, children: new Map() };
        level.set(segment, created);
        if (created.kind === "group") level = created.children;
        continue;
      }
      if (last || node.kind === "method") {
        throw new Error(
          `Events '${node.key}' and '${event.key}': '${segments.slice(0, index + 1).join(".")}' is both a method and a group of the analytics object`,
        );
      }
      level = node.children;
    }
  }
  return root;
}

function renderMethod(
  node: Extract<AnalyticsNode, { kind: "method" }>,
  property: string,
  indent: string,
  context: GeneratorContext,
): string {
  const doc = eventDoc(node.event, context, indent);
  if (node.params.length === 0) {
    return `${doc}${indent}${property}: (params?: Record<string, never>, options?: TrackOptions) =>\n${indent}  tracker.track(${node.name}, {}, options),\n`;
  }
  const inner = `${indent}  `;
  const args = `${indent}    `;
  const lines = node.params.map(
    (param) =>
      `${fieldDoc(param.definition, `${inner}  `)}${inner}  ${propertyKey(param.name)}${param.required ? "" : "?"}: ${param.type};`,
  );
  const optional = node.params.every((param) => !param.required) ? " = {}" : "";
  const renamed = node.params
    .map((param) => `${propertyKey(param.field, true)}: params.${param.name}`)
    .join(", ");
  return [
    `${doc}${indent}${property}: (`,
    `${inner}params: {`,
    ...lines,
    `${inner}}${optional},`,
    `${inner}options?: TrackOptions,`,
    `${indent}) =>`,
    `${inner}tracker.track(`,
    `${args}${node.name},`,
    `${args}{ ${renamed} } as ParamsOf<typeof ${node.name}>,`,
    `${args}options,`,
    `${inner}),`,
    "",
  ].join("\n");
}

function renderNodes(
  nodes: Map<string, AnalyticsNode>,
  indent: string,
  context: GeneratorContext,
): string {
  return [...nodes]
    .map(([segment, node]) => {
      const property = propertyKey(segment, true);
      if (node.kind === "method") return renderMethod(node, property, indent, context);
      return `${indent}${property}: {\n${renderNodes(node.children, `${indent}  `, context)}${indent}},\n`;
    })
    .join("");
}

function renderAnalytics(tree: Map<string, AnalyticsNode>, context: GeneratorContext): string {
  return `/** Every event as a method: \`analytics.<segment>.<segment>(params, options)\` */\nexport function createAnalytics(tracker: Tracker<AppFields>) {\n  return {\n${renderNodes(tree, "    ", context)}  };\n}\n`;
}

function renderModule(context: GeneratorContext, target: string): string {
  const binding = targetBinding(context, target);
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
      problems.push(`Event '${event.key}': the key has no letter or digit to name its export`);
      continue;
    }
    const other = names.get(name);
    if (other !== undefined) {
      problems.push(`Events '${other}' and '${event.key}' both export '${name}'`);
      continue;
    }
    names.set(name, event.key);
    events.push({ event, effective: payload[target], name });
  }
  if (problems.length > 0) throw new Error(problems.join("; "));

  const rendered = events.map(({ event, effective, name }) => ({
    event,
    name,
    ...renderEvent(event, effective, name, target, binding, context),
  }));
  const tree = analyticsTree(rendered);
  const imports = ["Binding", "EventDefinition"];
  if (rendered.some(({ params }) => params.length > 0)) imports.push("ParamsOf");
  imports.push("Tracker");
  if (rendered.length > 0) imports.push("TrackOptions");
  const parts = [
    "// Generated by `opentp generate ts`. Do not edit: change the tracking plan and generate again.\n",
    `import type { ${imports.join(", ")} } from "@opentp/sdk";\n`,
    renderAppFields(context, target, binding),
    renderBinding(target, binding, String(context.config.info.version)),
    ...rendered.map(({ code }) => code),
    renderAnalytics(tree, context),
  ];
  return parts.join("\n");
}
