import ts from "typescript";
import { describe, expect, it } from "vitest";
import { type CliTracker, resolveTrackerBinding } from "../../cliconfig/tracker";
import type { EventPayload, Field, OpenTPConfig, ResolvedEvent } from "../../types";
import { createEffectiveResolver } from "../effective";
import { getGenerator } from "../index";
import type { GeneratorContext } from "../types";
import { tsChecksGenerator } from "./checks";
import { tsGenerator } from "./index";
import { exportName, propertyKey } from "./names";

// --- Helpers -------------------------------------------------------------------------------------

const str: Field = { type: "string" };

function plan(
  catalog: Record<string, Field>,
  common: Record<string, Field> = {},
  targets: string[] = ["web"],
): OpenTPConfig {
  return {
    opentp: "2026-09",
    info: { title: "Plan", version: "1.0.0" },
    spec: {
      paths: { events: { root: "/events", template: "{area}/{event}.yaml" } },
      targets: { all: { schema: common } },
      events: {
        taxonomy: {
          area: { title: "Area", type: "string" },
          trigger: { title: "Trigger", type: "string" },
        },
        payload: { targets: { all: targets }, schema: catalog },
      },
    },
  };
}

function event(
  key: string,
  payload: EventPayload,
  extra: Partial<ResolvedEvent> = {},
): ResolvedEvent {
  return {
    filePath: `/events/${key}.yaml`,
    relativePath: `${key}.yaml`,
    key,
    expectedKey: null,
    taxonomy: {},
    ignore: [],
    payload,
    ...extra,
  };
}

function context(
  config: OpenTPConfig,
  events: ResolvedEvent[],
  tracker: Record<string, unknown> | null,
  options: Record<string, unknown> = {},
  dictionaries = new Map<string, (string | number | boolean)[]>(),
): GeneratorContext {
  const resolve = createEffectiveResolver(config, dictionaries);
  return {
    config,
    events,
    dictionaries,
    options,
    tracker:
      tracker === null ? null : resolveTrackerBinding(tracker as unknown as CliTracker, config),
    effective: resolve,
  };
}

async function generate(input: GeneratorContext): Promise<string> {
  const result = await tsGenerator.generate(input);
  return result.stdout as string;
}

/** The SDK types the module imports, as small as the contract needs */
const SDK_TYPES = `
export type FieldBinding = { path: readonly string[]; setBy?: "app" | "tracker" };
export type Binding<App = Record<string, unknown>> = {
  target: string;
  planVersion: string;
  type: "snowplow" | "ga4" | "amplitude" | "segment" | "generic";
  event?: string;
  structured?: true;
  contexts: Record<string, string>;
  fields: Record<string, FieldBinding>;
  readonly __app?: App;
};
export type EventDefinition<Params> = {
  key: string;
  version?: string;
  values: Record<string, unknown>;
  fields?: Record<string, { path: readonly string[] }>;
  readonly __params?: Params;
};
export type TrackOptions = { once?: boolean | string };
export type ParamsOf<D> = D extends EventDefinition<infer P> ? P : never;
export type Tracker<App> = {
  track<P>(definition: EventDefinition<P>, params: NoInfer<P>, options?: TrackOptions): void;
  readonly __app?: App;
};
export declare function track<P>(definition: EventDefinition<P>, params: NoInfer<P>): void;
`;

/** The rule types of @opentp/sdk/validate */
const VALIDATE_TYPES = `
type Scalar = string | number | boolean;
type ScalarRule = {
  readonly type?: "string" | "number" | "integer" | "boolean";
  readonly enum?: readonly Scalar[];
  readonly minLength?: number;
  readonly maxLength?: number;
  readonly pattern?: string;
  readonly format?: string;
  readonly minimum?: number;
  readonly maximum?: number;
  readonly exclusiveMinimum?: number;
  readonly exclusiveMaximum?: number;
  readonly multipleOf?: number;
};
type FieldRule = Omit<ScalarRule, "type"> & {
  readonly type?: ScalarRule["type"] | "array";
  readonly items?: ScalarRule;
  readonly minItems?: number;
  readonly maxItems?: number;
  readonly uniqueItems?: boolean;
  readonly value?: unknown;
  readonly required?: true;
};
export type EventRules = Readonly<Record<string, { readonly fields: Readonly<Record<string, FieldRule>> }>>;
`;

/** tsc --strict on the module plus `usage` (a file that imports it); the diagnostics as text */
function compile(module: string, usage = ""): string[] {
  const files = new Map<string, string>([
    ["/sdk.d.ts", SDK_TYPES],
    ["/validate.d.ts", VALIDATE_TYPES],
    ["/events.ts", module],
    ["/usage.ts", usage],
  ]);
  const options: ts.CompilerOptions = {
    strict: true,
    noEmit: true,
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    exactOptionalPropertyTypes: true,
    noUncheckedIndexedAccess: true,
    skipLibCheck: false,
    types: [],
    paths: { "@opentp/sdk": ["/sdk.d.ts"], "@opentp/sdk/validate": ["/validate.d.ts"] },
    lib: ["lib.es2022.d.ts"],
  };
  const host = ts.createCompilerHost(options);
  const original = { getSourceFile: host.getSourceFile, fileExists: host.fileExists };
  host.getSourceFile = (name, version) => {
    const text = files.get(name);
    return text !== undefined
      ? ts.createSourceFile(name, text, version)
      : original.getSourceFile(name, version);
  };
  host.fileExists = (name) => files.has(name) || original.fileExists(name);
  host.readFile = (name) => files.get(name) ?? ts.sys.readFile(name);
  host.getCurrentDirectory = () => "/";
  const program = ts.createProgram(["/events.ts", "/usage.ts"], options, host);
  return ts
    .getPreEmitDiagnostics(program)
    .map(
      (diagnostic) =>
        `${diagnostic.file?.fileName ?? ""}: ${ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")}`,
    );
}

// --- Names ---------------------------------------------------------------------------------------

describe("ts generator names", () => {
  it.each([
    ["auth::login", "authLogin"],
    ["app::catalog::sort_column::v2", "appCatalogSortColumnV2"],
    ["a::step_9_or_10", "aStep_9Or_10"],
    ["a::step_9_or10", "aStep_9Or10"],
    ["fz161::view", "fz161View"],
    ["Catalog::SortColumn", "catalogSortColumn"],
    ["каталог::сортировка", "каталогСортировка"],
    ["3d::view", "_3dView"],
    ["delete", "delete_"],
    ["binding", "binding_"],
    ["app-fields", "appFields"],
    ["AppFields", "appFields"],
    ["a.b c/d", "aBCD"],
  ])("%s -> %s", (key, name) => {
    expect(exportName(key)).toBe(name);
  });

  it("returns null for a key without letters or digits", () => {
    expect(exportName("::")).toBeNull();
  });

  it("quotes property keys that are not identifiers, and __proto__ in literals", () => {
    expect(propertyKey("dimension_1")).toBe("dimension_1");
    expect(propertyKey("Item Name")).toBe('"Item Name"');
    expect(propertyKey("3")).toBe('"3"');
    expect(propertyKey("__proto__")).toBe("__proto__");
    expect(propertyKey("__proto__", true)).toBe('["__proto__"]');
  });
});

// --- Module --------------------------------------------------------------------------------------

describe("ts generator", () => {
  it("is registered as a built-in generator", () => {
    expect(getGenerator("ts")).toBe(tsGenerator);
  });

  it("writes the module of the target: app fields, binding, events (Snowplow self-describing)", async () => {
    const config = plan(
      {
        auth_method: { type: "string", enum: ["email", "google", "github"], title: "Method" },
        dimension_1: { type: "string", title: "Org", description: "Line 1\nLine 2", example: "x" },
        step: { type: "integer" },
      },
      { application_id: { type: "string", required: true }, event_name: str, user_id: str },
    );
    const out = await generate(
      context(
        config,
        [
          event(
            "auth::login",
            {
              schema: {
                event_name: { value: "login" },
                auth_method: { enum: ["email", "google"] },
                dimension_1: {},
              },
            },
            { taxonomy: { area: "auth", trigger: "Login */ button" } },
          ),
          event("onboarding::step", { schema: { step: { required: true } } }),
        ],
        {
          type: "snowplow",
          event: "iglu:com.acme/event/jsonschema/1-0-0",
          contexts: { dims: "iglu:com.acme/dims/jsonschema/1-0-0" },
          map: { "dimension_*": "contexts.dims", application_id: "atomic.app_id" },
          setBy: { app: ["application_id", "user_id"] },
        },
      ),
    );
    expect(
      out,
    ).toBe(`// Generated by \`opentp generate ts\`. Do not edit: change the tracking plan and generate again.

import type { Binding, EventDefinition, ParamsOf, Tracker, TrackOptions } from "@opentp/sdk";

/** Fields the application sets once (setBy.app in opentp.cli.yaml) */
export type AppFields = {
  application_id: string;
  user_id?: string;
};

/** Where every field travels on target web (tracker binding of opentp.cli.yaml) */
export const binding: Binding<AppFields> = {
  target: "web",
  planVersion: "1.0.0",
  type: "snowplow",
  event: "iglu:com.acme/event/jsonschema/1-0-0",
  contexts: {
    dims: "iglu:com.acme/dims/jsonschema/1-0-0",
  },
  fields: {
    application_id: { path: ["atomic", "app_id"], setBy: "app" },
    auth_method: { path: ["event", "auth_method"] },
    dimension_1: { path: ["contexts", "dims", "dimension_1"] },
    event_name: { path: ["event", "event_name"] },
    step: { path: ["event", "step"] },
    user_id: { path: ["event", "user_id"], setBy: "app" },
  },
};

/**
 * \`auth::login\`
 *
 * - Area: auth
 * - Trigger: Login *\\/ button
 */
export const authLogin: EventDefinition<{
  /** Method */
  auth_method?: "email" | "google";
  /**
   * Org
   *
   * Line 1
   * Line 2
   *
   * @example "x"
   */
  dimension_1?: string;
}> = {
  key: "auth::login",
  values: {
    event_name: "login",
  },
};

/** \`onboarding::step\` */
export const onboardingStep: EventDefinition<{
  event_name?: string;
  step: number;
}> = {
  key: "onboarding::step",
  values: {},
};

/** Every event as a method: \`analytics.<segment>.<segment>(params, options)\` */
export function createAnalytics(tracker: Tracker<AppFields>) {
  return {
    auth: {
      /**
       * \`auth::login\`
       *
       * - Area: auth
       * - Trigger: Login *\\/ button
       */
      login: (
        params: {
          /** Method */
          authMethod?: "email" | "google";
          /**
           * Org
           *
           * Line 1
           * Line 2
           *
           * @example "x"
           */
          dimension_1?: string;
        } = {},
        options?: TrackOptions,
      ) =>
        tracker.track(
          authLogin,
          { auth_method: params.authMethod, dimension_1: params.dimension_1 } as ParamsOf<typeof authLogin>,
          options,
        ),
    },
    onboarding: {
      /** \`onboarding::step\` */
      step: (
        params: {
          eventName?: string;
          step: number;
        },
        options?: TrackOptions,
      ) =>
        tracker.track(
          onboardingStep,
          { event_name: params.eventName, step: params.step } as ParamsOf<typeof onboardingStep>,
          options,
        ),
    },
  };
}
`);
    expect(compile(out)).toEqual([]);
  });

  it("types params per event: enums are never shared, required and optional follow presence", async () => {
    const config = plan({ dimension_1: str, kind: { type: "string", policy: "restricted" } });
    const out = await generate(
      context(
        config,
        [
          event("a::sort", { schema: { dimension_1: { enum: ["asc", "desc"], required: true } } }),
          event("a::tooltip", { schema: { dimension_1: { enum: ["info", "cell"] } } }),
          event("a::kind", { schema: { kind: { enum: ["x"] } } }),
        ],
        null,
      ),
    );
    expect(out).toContain('dimension_1: "asc" | "desc";');
    expect(out).toContain('dimension_1?: "info" | "cell";');
    // A restricted policy makes the field always present
    expect(out).toContain('kind: "x";');
    const usage = `import { track } from "@opentp/sdk";
import { aSort, aTooltip } from "./events";
track(aSort, { dimension_1: "asc" });
track(aTooltip, {});
track(aSort, { dimension_1: "info" });
track(aSort, {});
track(aTooltip, { dimension_1: "cell", extra: 1 });
`;
    const errors = compile(out, usage);
    expect(errors).toHaveLength(3);
    expect(errors.every((error) => error.startsWith("/usage.ts"))).toBe(true);
  });

  it("maps types: dict, arrays, numbers, booleans, untyped; fixed array values", async () => {
    const config = plan({
      plan_tier: { type: "string", dict: "tiers" },
      tags: { type: "array", items: { type: "string", enum: ["a", "b"] } },
      ids: { type: "array", items: { type: "integer" } },
      price: { type: "number" },
      flag: { type: "boolean" },
      raw: {},
      fixed: { type: "array", items: { type: "string" } },
    });
    const out = await generate(
      context(
        config,
        [
          event("shop::buy", {
            schema: {
              plan_tier: {},
              tags: {},
              ids: {},
              price: {},
              flag: {},
              raw: {},
              fixed: { value: ["x", "y"] },
            },
          }),
        ],
        null,
        {},
        new Map([["tiers", ["free", "pro", 3]]]),
      ),
    );
    expect(out).toContain('plan_tier?: "free" | "pro" | 3;');
    expect(out).toContain('tags?: ("a" | "b")[];');
    expect(out).toContain("ids?: number[];");
    expect(out).toContain("price?: number;");
    expect(out).toContain("flag?: boolean;");
    expect(out).toContain("raw?: string | number | boolean;");
    expect(out).toContain('fixed: ["x","y"],');
    expect(compile(out)).toEqual([]);
  });

  it("leaves setBy fields out of params and values", async () => {
    const config = plan({ dimension_1: str }, { user_id: str, platform: str });
    const out = await generate(
      context(
        config,
        [
          event("a::b", {
            schema: { dimension_1: {}, user_id: { required: true }, platform: { value: "web" } },
          }),
        ],
        { type: "generic", setBy: { app: ["user_id"], tracker: ["platform"] } },
      ),
    );
    expect(out).toContain("export const aB: EventDefinition<{\n  dimension_1?: string;\n}>");
    expect(out).toContain("  values: {},");
    expect(out).toContain('platform: { path: ["platform"], setBy: "tracker" },');
  });

  it("uses the current version of a versioned payload, and marks deprecated events", async () => {
    const config = plan({ step: { type: "integer" }, label: str });
    const out = await generate(
      context(
        config,
        [
          event(
            "a::step",
            {
              current: "stable",
              stable: "2.0.0",
              "1.0.0": { schema: { step: {} } },
              "2.0.0": { $ref: "1.0.0", schema: { label: { required: true } } },
            } as unknown as EventPayload,
            {
              lifecycle: {
                status: "deprecated",
                deprecatedReason: "Old flow",
                replacedBy: "a::step_v2",
              },
            },
          ),
        ],
        null,
      ),
    );
    expect(out).toContain('  version: "2.0.0",');
    expect(out).toContain("step?: number;");
    expect(out).toContain("label: string;");
    expect(out).toContain(" * @deprecated Old flow. Use a::step_v2\n");
    expect(compile(out)).toEqual([]);
  });

  it("quotes field names that are not identifiers", async () => {
    const config = plan(
      JSON.parse('{"Item Name": {"type":"string"}, "__proto__": {"type":"string"}}'),
    );
    const out = await generate(
      context(
        config,
        [
          event(
            "a::b",
            JSON.parse(
              '{"schema": {"Item Name": {}, "__proto__": {"value": "p"}}}',
            ) as EventPayload,
          ),
        ],
        null,
      ),
    );
    expect(out).toContain('"Item Name"?: string;');
    expect(out).toContain('["__proto__"]: "p",');
    expect(out).toContain('["__proto__"]: { path: ["__proto__"] },');
    expect(compile(out)).toEqual([]);
  });

  describe("tracker types", () => {
    const config = plan(
      { event_type: str, page: str, dimension_1: str },
      { user_id: str, device_id: str },
    );
    const events = [
      event("a::view", { schema: { event_type: { value: "view" }, page: {}, dimension_1: {} } }),
    ];

    it.each([
      [
        "ga4",
        { type: "ga4", map: { event_type: "name", user_id: "user_id", device_id: "client_id" } },
        [
          'device_id: { path: ["client_id"] },',
          'dimension_1: { path: ["params", "dimension_1"] },',
          'event_type: { path: ["name"] },',
          'page: { path: ["params", "page"] },',
          'user_id: { path: ["user_id"] },',
        ],
      ],
      [
        "amplitude",
        {
          type: "amplitude",
          map: {
            event_type: "event_type",
            user_id: "user_id",
            device_id: "device_id",
            "dimension_*": "user_properties",
          },
        },
        [
          'dimension_1: { path: ["user_properties", "dimension_1"] },',
          'event_type: { path: ["event_type"] },',
          'page: { path: ["event_properties", "page"] },',
        ],
      ],
      [
        "segment",
        {
          type: "segment",
          map: { event_type: "event", user_id: "userId", device_id: "anonymousId" },
        },
        [
          'device_id: { path: ["anonymousId"] },',
          'event_type: { path: ["event"] },',
          'page: { path: ["properties", "page"] },',
          'user_id: { path: ["userId"] },',
        ],
      ],
      [
        "generic",
        { type: "generic", map: { page: "ctx.page" } },
        ['page: { path: ["ctx", "page"] },'],
      ],
    ])("%s: paths of the binding", async (type, tracker, lines) => {
      const out = await generate(context(config, events, tracker));
      expect(out).toContain(`  type: "${type}",\n  contexts: {},`);
      for (const line of lines) expect(out).toContain(`    ${line}`);
      expect(out).toContain('values: {\n    event_type: "view",\n  },');
      expect(compile(out)).toEqual([]);
    });

    it("without a tracker section: generic, every field under its own name", async () => {
      const out = await generate(context(config, events, null));
      expect(out).toContain('  type: "generic",');
      expect(out).toContain('    page: { path: ["page"] },');
      expect(out).toContain("export type AppFields = Record<string, never>;");
      expect(compile(out)).toEqual([]);
    });
  });

  describe("structured Snowplow events", () => {
    const config = plan({ event_category: str, event_action: str, dimension_3: str });
    const structured = {
      type: "snowplow",
      structured: true,
      contexts: { cd: "iglu:com.acme/cd/jsonschema/1-0-0" },
      map: {
        event_category: "atomic.se_category",
        event_action: "atomic.se_action",
        dimension_3: "contexts.cd.3",
      },
    };

    it("writes the binding with structured: true and digit context keys", async () => {
      const out = await generate(
        context(
          config,
          [
            event("catalog::sort", {
              schema: {
                event_category: { value: "Catalog" },
                event_action: { required: true },
                dimension_3: {},
              },
            }),
          ],
          structured,
        ),
      );
      expect(out).toContain("  structured: true,\n");
      expect(out).toContain('    dimension_3: { path: ["contexts", "cd", "3"] },');
      expect(out).toContain("  event_action: string;");
      expect(compile(out)).toEqual([]);
    });

    it("refuses an event that may not send category or action", async () => {
      await expect(
        generate(
          context(
            config,
            [event("catalog::sort", { schema: { event_category: { value: "Catalog" } } })],
            structured,
          ),
        ),
      ).rejects.toThrow(
        "Event 'catalog::sort' on target web: a structured Snowplow event (tracker.structured) needs a field always sent to atomic.se_action",
      );
    });

    it("refuses a Snowplow binding with neither an event schema nor structured", async () => {
      await expect(
        generate(context(config, [], { type: "snowplow", map: structured.map })),
      ).rejects.toThrow(/needs tracker\.event .* or tracker\.structured: true/);
    });
  });

  describe("targets", () => {
    const config = plan({ page: str }, {}, ["web", "ios"]);
    const events = [
      event("a::web_only", { web: { schema: { page: {} } } } as unknown as EventPayload),
      event("a::both", { schema: { page: {} } }),
    ];

    it("needs --target when the plan has several targets", async () => {
      await expect(generate(context(config, events, null))).rejects.toThrow(
        "The plan has several targets: choose one with --target (web, ios)",
      );
      await expect(generate(context(config, events, null, { target: "tv" }))).rejects.toThrow(
        "Unknown target 'tv' (targets: web, ios)",
      );
    });

    it("writes only the events that cover the target", async () => {
      const ios = await generate(context(config, events, null, { target: "ios" }));
      expect(ios).toContain("export const aBoth");
      expect(ios).not.toContain("aWebOnly");
      expect(ios).toContain('  target: "ios",');
      const web = await generate(context(config, events, null, { target: "web" }));
      expect(web).toContain("export const aWebOnly");
    });

    it("writes a file with --output", async () => {
      const result = await tsGenerator.generate(
        context(config, events, null, { target: "web", output: "src/events.gen.ts" }),
      );
      expect(result.stdout).toBeUndefined();
      expect(result.files?.[0].path).toBe("src/events.gen.ts");
    });
  });

  it("places the fields of one event by tracker.events and writes the analytics object", async () => {
    const config = plan(
      {
        category: str,
        chart_name: { type: "string", title: "Chart" },
        flag: { type: "boolean" },
      },
      { user_name: str },
    );
    const out = await generate(
      context(
        config,
        [
          event("crm::panel_toggle", {
            schema: { category: { value: "CRM" }, chart_name: { required: true }, flag: {} },
          }),
          event("crm::view", { schema: { category: { value: "CRM" } } }),
          event("events_catalog::open", { schema: { chart_name: {} } }),
        ],
        {
          type: "generic",
          map: { chart_name: "dims.chart" },
          setBy: { app: ["user_name"] },
          events: { "crm::panel_toggle": { map: { chart_name: "dims.3" } } },
        },
      ),
    );
    expect(out).toContain(`export const crmPanelToggle: EventDefinition<{
  /** Chart */
  chart_name: string;
  flag?: boolean;
}> = {
  key: "crm::panel_toggle",
  values: {
    category: "CRM",
  },
  fields: {
    chart_name: { path: ["dims", "3"] },
  },
};
`);
    expect(out).toContain(`export const crmView: EventDefinition<Record<string, never>> = {
  key: "crm::view",
  values: {
    category: "CRM",
  },
};
`);
    expect(
      out,
    ).toContain(`/** Every event as a method: \`analytics.<segment>.<segment>(params, options)\` */
export function createAnalytics(tracker: Tracker<AppFields>) {
  return {
    crm: {
      /** \`crm::panel_toggle\` */
      panelToggle: (
        params: {
          /** Chart */
          chartName: string;
          flag?: boolean;
        },
        options?: TrackOptions,
      ) =>
        tracker.track(
          crmPanelToggle,
          { chart_name: params.chartName, flag: params.flag } as ParamsOf<typeof crmPanelToggle>,
          options,
        ),
      /** \`crm::view\` */
      view: (params?: Record<string, never>, options?: TrackOptions) =>
        tracker.track(crmView, {}, options),
    },
    eventsCatalog: {
      /** \`events_catalog::open\` */
      open: (
        params: {
          /** Chart */
          chartName?: string;
        } = {},
        options?: TrackOptions,
      ) =>
        tracker.track(
          eventsCatalogOpen,
          { chart_name: params.chartName } as ParamsOf<typeof eventsCatalogOpen>,
          options,
        ),
    },
  };
}
`);
    expect(
      compile(
        out,
        `import { createAnalytics } from "./events";
import type { Tracker } from "@opentp/sdk";
import type { AppFields } from "./events";
declare const tracker: Tracker<AppFields>;
const analytics = createAnalytics(tracker);
analytics.crm.panelToggle({ chartName: "x", flag: true });
analytics.crm.panelToggle({ chartName: "x" }, { once: true });
analytics.crm.view();
analytics.eventsCatalog.open();
analytics.eventsCatalog.open({}, { once: "mount" });
// @ts-expect-error chartName is required
analytics.crm.panelToggle({});
// @ts-expect-error params take camelCase names
analytics.crm.panelToggle({ chart_name: "x" });
`,
      ),
    ).toEqual([]);

    const js = ts.transpileModule(out, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    }).outputText;
    const exported: Record<string, unknown> = {};
    new Function("exports", "require", js)(exported, () => ({}));
    const calls: unknown[] = [];
    const analytics = (exported.createAnalytics as (t: unknown) => any)({
      track: (...args: unknown[]) => calls.push(args),
    });
    analytics.crm.panelToggle({ chartName: "x" }, { once: true });
    analytics.crm.view();
    analytics.eventsCatalog.open();
    expect(calls).toEqual([
      [exported.crmPanelToggle, { chart_name: "x", flag: undefined }, { once: true }],
      [exported.crmView, {}, undefined],
      [exported.eventsCatalogOpen, { chart_name: undefined }, undefined],
    ]);
  });

  it("refuses names of the analytics object that collide", async () => {
    const config = plan({ chart_name: str, chartName: str });
    await expect(
      generate(
        context(config, [event("crm::view", { schema: { chart_name: {}, chartName: {} } })], null),
      ),
    ).rejects.toThrow(
      "Event 'crm::view': fields 'chart_name' and 'chartName' are both 'chartName' in the analytics object",
    );
    await expect(
      generate(
        context(
          plan({ a: str }),
          [event("crm", { schema: { a: {} } }), event("crm::view", { schema: { a: {} } })],
          null,
        ),
      ),
    ).rejects.toThrow(
      "Events 'crm' and 'crm::view': 'crm' is both a method and a group of the analytics object",
    );
  });

  it("refuses two events with the same export name, naming both keys", async () => {
    const config = plan({ page: str });
    await expect(
      generate(
        context(
          config,
          [event("a::b_c", { schema: { page: {} } }), event("a::b::c", { schema: { page: {} } })],
          null,
        ),
      ),
    ).rejects.toThrow("Events 'a::b_c' and 'a::b::c' both export 'aBC'");
  });
});

describe("ts-checks generator", () => {
  async function checks(input: GeneratorContext): Promise<string> {
    return (await tsChecksGenerator.generate(input)).stdout as string;
  }

  it("is registered as a built-in generator", () => {
    expect(getGenerator("ts-checks")).toBe(tsChecksGenerator);
  });

  it("writes the rules of every field per event key, with dict values and constraints", async () => {
    const config = plan(
      {
        plan_tier: { type: "string", dict: "tiers" },
        name: { type: "string", minLength: 1, maxLength: 5, pattern: "^[a-z]+$", format: "email" },
        count: { type: "integer", minimum: 0, exclusiveMaximum: 10, multipleOf: 2 },
        tags: {
          type: "array",
          items: { type: "string", enum: ["a", "b"], maxLength: 3 },
          minItems: 1,
          maxItems: 2,
          uniqueItems: true,
        },
        "a b": { type: "boolean" },
        raw: {},
      },
      { app_id: str, platform: str },
    );
    const out = await checks(
      context(
        config,
        [
          event("shop::buy", {
            schema: {
              plan_tier: { required: true },
              name: {},
              count: {},
              tags: {},
              "a b": {},
              raw: { value: 3 },
            },
          }),
          event("shop::view", { schema: {} }),
        ],
        { type: "generic", setBy: { app: ["app_id"], tracker: ["platform"] } },
        {},
        new Map([["tiers", ["free", "pro", "free"]]]),
      ),
    );
    expect(
      out,
    ).toBe(`// Generated by \`opentp generate ts-checks\`. Do not edit: change the tracking plan and generate again.

import type { EventRules } from "@opentp/sdk/validate";

/** Field rules per event key on target web: import only in development builds */
export const rules: EventRules = {
  "shop::buy": {
    fields: {
      app_id: { type: "string" },
      plan_tier: { type: "string", enum: ["free", "pro"], required: true },
      name: { type: "string", minLength: 1, maxLength: 5, pattern: "^[a-z]+$", format: "email" },
      count: { type: "integer", minimum: 0, exclusiveMaximum: 10, multipleOf: 2 },
      tags: { type: "array", items: { type: "string", enum: ["a", "b"], maxLength: 3 }, minItems: 1, maxItems: 2, uniqueItems: true },
      "a b": { type: "boolean" },
      raw: { value: 3, required: true },
    },
  },
  "shop::view": {
    fields: {
      app_id: { type: "string" },
    },
  },
};
`);
    expect(compile(out)).toEqual([]);
  });

  it("follows the target, versions and deprecation like the ts generator", async () => {
    const config = plan({ step: { type: "integer" }, label: str }, {}, ["web", "ios"]);
    const events = [
      event(
        "a::step",
        {
          current: "2.0.0",
          "1.0.0": { schema: { step: {} } },
          "2.0.0": { $ref: "1.0.0", schema: { label: { required: true } } },
        } as unknown as EventPayload,
        { lifecycle: { status: "deprecated" } },
      ),
      event("a::ios_only", { ios: { schema: { step: {} } } } as unknown as EventPayload),
    ];
    const web = await checks(context(config, events, null, { target: "web" }));
    expect(web).toContain('      label: { type: "string", required: true },\n');
    expect(web).not.toContain("a::ios_only");
    const ios = await checks(context(config, events, null, { target: "ios", output: "c.ts" }));
    expect(ios).toBeUndefined();
    const file = await tsChecksGenerator.generate(
      context(config, events, null, { target: "ios", output: "c.ts" }),
    );
    expect(file.files?.[0].path).toBe("c.ts");
    expect(file.files?.[0].content).toContain('"a::ios_only"');
    await expect(checks(context(config, events, null))).rejects.toThrow("choose one with --target");
  });

  it("writes an empty rule set for a plan without events", async () => {
    const out = await checks(context(plan({}), [], null));
    expect(out).toContain("export const rules: EventRules = {};\n");
    expect(compile(out)).toEqual([]);
  });
});
