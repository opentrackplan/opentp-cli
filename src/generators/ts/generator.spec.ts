import ts from "typescript";
import { describe, expect, it } from "vitest";
import { type CliTracker, resolveTrackerBinding } from "../../cliconfig/tracker";
import type { EventPayload, Field, OpenTPConfig, ResolvedEvent } from "../../types";
import { createEffectiveResolver } from "../effective";
import { getGenerator } from "../index";
import type { GeneratorContext } from "../types";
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

/** An event whose file is the key with `::` as folders (`auth::login` -> `auth/login.yaml`) */
function event(
  key: string,
  payload: EventPayload,
  extra: Partial<ResolvedEvent> = {},
): ResolvedEvent {
  const relativePath = `${key.replaceAll("::", "/")}.yaml`;
  return {
    filePath: `/events/${relativePath}`,
    relativePath,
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

/**
 * tsc on the module plus `usage` (a file that imports it from "./events"), with the strictest
 * options an application may use; the diagnostics as text. The module must need nothing else.
 */
function compile(module: string, usage = ""): string[] {
  const files = new Map<string, string>([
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
    noUnusedLocals: true,
    noImplicitReturns: true,
    skipLibCheck: false,
    types: [],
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

/** The module's exports, transpiled to CommonJS and evaluated */
function load(module: string): Record<string, any> {
  const js = ts.transpileModule(module, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const exports: Record<string, unknown> = {};
  new Function("exports", js)(exports);
  return exports as Record<string, any>;
}

/** A tracker that records every call: [method, ...arguments] */
function recorder(): { calls: unknown[][]; tracker: Record<string, (...args: unknown[]) => void> } {
  const calls: unknown[][] = [];
  const method =
    (name: string) =>
    (...args: unknown[]) =>
      calls.push([name, ...args]);
  return {
    calls,
    tracker: {
      trackSelfDescribingEvent: method("trackSelfDescribingEvent"),
      trackStructEvent: method("trackStructEvent"),
      send: method("send"),
    },
  };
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
    ["app-fields", "appFields"],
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

// --- Snowplow self-describing --------------------------------------------------------------------

describe("ts generator", () => {
  it("is registered as a built-in generator", () => {
    expect(getGenerator("ts")).toBe(tsGenerator);
  });

  describe("Snowplow self-describing events", () => {
    const config = plan(
      {
        auth_method: { type: "string", enum: ["email", "google", "github"], title: "Method" },
        dimension_1: { type: "string", title: "Org", description: "Line 1\nLine 2", example: "x" },
        dimension_3: str,
        step: { type: "integer" },
      },
      { application_id: { type: "string", required: true }, event_name: str, user_id: str },
    );
    const events = [
      event(
        "auth::login",
        {
          schema: {
            event_name: { value: "login" },
            auth_method: { enum: ["email", "google"] },
            dimension_1: {},
            dimension_3: {},
          },
        },
        { taxonomy: { area: "auth", trigger: "Login */ button" } },
      ),
      event("onboarding::step", {
        schema: { event_name: { value: "step" }, step: { required: true } },
      }),
    ];
    const tracker = {
      type: "snowplow",
      event: "iglu:com.acme/event/jsonschema/1-0-0",
      contexts: {
        dims: "iglu:com.acme/dims/jsonschema/1-0-0",
        "x-extra": "iglu:com.acme/extra/jsonschema/1-0-0",
      },
      map: {
        dimension_1: "contexts.dims",
        dimension_3: "contexts.x-extra.slot.3",
        application_id: "atomic.app_id",
      },
      setBy: { app: ["application_id", "user_id"] },
    };

    it("writes a module that imports nothing: tracker type, functions, analytics object", async () => {
      const out = await generate(context(config, events, tracker));
      expect(out).toMatchInlineSnapshot(`
        "// Generated by \`opentp generate ts\` from Plan 1.0.0, target web.
        // Do not edit: change the tracking plan and generate again.

        export type SelfDescribingJson = { schema: string; data: Record<string, unknown> };
        export type SelfDescribingEvent = { event: SelfDescribingJson; context?: SelfDescribingJson[] };

        /**
         * The Snowplow function this module calls. The functions of \`@snowplow/browser-tracker\` fit as
         * they are; with the JavaScript tag, wrap it:
         * \`{ trackSelfDescribingEvent: (event) => window.snowplow("trackSelfDescribingEvent", event) }\`
         */
        export interface Tracker {
          trackSelfDescribingEvent(event: SelfDescribingEvent): void;
        }

        /** Fields the application sets once in the tracker (setBy.app in opentp.cli.yaml); no tracking function takes them */
        export type AppFields = {
          application_id: string;
          user_id?: string;
        };

        const EVENT = "iglu:com.acme/event/jsonschema/1-0-0";

        const CONTEXTS = {
          dims: "iglu:com.acme/dims/jsonschema/1-0-0",
          "x-extra": "iglu:com.acme/extra/jsonschema/1-0-0",
        } as const;

        /** Drops undefined values and the objects they leave empty */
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

        /** The contexts that carry a value */
        function contexts(list: SelfDescribingJson[]): SelfDescribingJson[] | undefined {
          const kept: SelfDescribingJson[] = [];
          for (const { schema, data } of list) {
            const value = compact(data);
            if (value !== undefined) kept.push({ schema, data: value });
          }
          return kept.length > 0 ? kept : undefined;
        }

        function selfDescribing(
          data: Record<string, unknown>,
          list: SelfDescribingJson[],
        ): SelfDescribingEvent {
          const event: SelfDescribingEvent = { event: { schema: EVENT, data: compact(data) ?? {} } };
          const context = contexts(list);
          if (context !== undefined) event.context = context;
          return event;
        }

        export type AuthLoginParams = {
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
          dimension_3?: string;
        };

        /**
         * \`auth::login\`
         *
         * - Area: auth
         * - Trigger: Login *\\/ button
         */
        export function trackAuthLogin(tracker: Tracker, params: AuthLoginParams = {}): void {
          tracker.trackSelfDescribingEvent(selfDescribing({
            event_name: "login",
            auth_method: params.authMethod,
          }, [
            { schema: CONTEXTS.dims, data: {
              dimension_1: params.dimension_1,
            } },
            { schema: CONTEXTS["x-extra"], data: {
              slot: {
                "3": params.dimension_3,
              },
            } },
          ]));
        }

        export type OnboardingStepParams = {
          step: number;
        };

        /** \`onboarding::step\` */
        export function trackOnboardingStep(tracker: Tracker, params: OnboardingStepParams): void {
          tracker.trackSelfDescribingEvent(selfDescribing({
            event_name: "step",
            step: params.step,
          }, []));
        }

        /**
         * Every event as a method, nested by the folders of its event file:
         * \`analytics.<folder>.<file>(params)\`. Using it keeps every event of the module in the bundle;
         * import single \`track*\` functions to keep only those.
         */
        export function createAnalytics(tracker: Tracker) {
          return {
            auth: {
              /**
               * \`auth::login\`
               *
               * - Area: auth
               * - Trigger: Login *\\/ button
               */
              login: (params?: AuthLoginParams) => trackAuthLogin(tracker, params),
            },
            onboarding: {
              /** \`onboarding::step\` */
              step: (params: OnboardingStepParams) => trackOnboardingStep(tracker, params),
            },
          };
        }
        "
      `);
    });

    it("compiles under the strictest options, also with the tracker functions of an app", async () => {
      const out = await generate(context(config, events, tracker));
      const usage = `
import { createAnalytics, trackAuthLogin, type Tracker } from "./events";
type SelfDescribingJson = { schema: string; data: Record<string, unknown> };
// The shape of @snowplow/browser-tracker's function
declare function trackSelfDescribingEvent(
  event: { event: SelfDescribingJson } & { context?: Array<SelfDescribingJson> | null; timestamp?: number | null },
  trackers?: Array<string>,
): void;
const tracker: Tracker = { trackSelfDescribingEvent };
trackAuthLogin(tracker, { authMethod: "email" });
trackAuthLogin(tracker);
const analytics = createAnalytics(tracker);
analytics.auth.login({ dimension_1: "x" });
analytics.onboarding.step({ step: 2 });
// @ts-expect-error: not a value of this event
analytics.auth.login({ authMethod: "github" });
// @ts-expect-error: step is required
analytics.onboarding.step({});
`;
      expect(compile(out, usage)).toEqual([]);
    });

    it("lays out the payload: event data, contexts, nothing for undefined params", async () => {
      const { trackAuthLogin, createAnalytics } = load(
        await generate(context(config, events, tracker)),
      );
      const { calls, tracker: fake } = recorder();
      trackAuthLogin(fake, { authMethod: "google", dimension_1: "org", dimension_3: "z" });
      trackAuthLogin(fake);
      createAnalytics(fake).onboarding.step({ step: 3 });
      expect(calls).toEqual([
        [
          "trackSelfDescribingEvent",
          {
            event: {
              schema: "iglu:com.acme/event/jsonschema/1-0-0",
              data: { event_name: "login", auth_method: "google" },
            },
            context: [
              { schema: "iglu:com.acme/dims/jsonschema/1-0-0", data: { dimension_1: "org" } },
              {
                schema: "iglu:com.acme/extra/jsonschema/1-0-0",
                data: { slot: { "3": "z" } },
              },
            ],
          },
        ],
        [
          "trackSelfDescribingEvent",
          {
            event: {
              schema: "iglu:com.acme/event/jsonschema/1-0-0",
              data: { event_name: "login" },
            },
          },
        ],
        [
          "trackSelfDescribingEvent",
          {
            event: {
              schema: "iglu:com.acme/event/jsonschema/1-0-0",
              data: { event_name: "step", step: 3 },
            },
          },
        ],
      ]);
    });

    it("refuses an atomic column that a call would set per event", async () => {
      await expect(
        generate(context(config, events, { ...tracker, setBy: { app: ["user_id"] } })),
      ).rejects.toThrow(
        "Event 'auth::login' on target web: field 'application_id' travels in atomic.app_id, which a tracking call cannot set per event (mark it setBy in the tracker binding of opentp.cli.yaml)",
      );
    });

    it("refuses a Snowplow binding with neither an event schema nor structured", async () => {
      await expect(
        generate(context(config, [], { type: "snowplow", map: tracker.map })),
      ).rejects.toThrow(/needs tracker\.event .* or tracker\.structured: true/);
    });
  });

  // --- Params --------------------------------------------------------------------------------------

  it("types params per event: unions of this event's values, dicts, arrays, presence", async () => {
    const config = plan({
      sort: { type: "string", enum: ["asc", "desc", "none"] },
      country: { type: "string", dict: "countries" },
      tags: { type: "array", items: { type: "string", enum: ["a", "b"] } },
      ids: { type: "array", items: { type: "integer" } },
      price: { type: "number" },
      flag: { type: "boolean" },
      any_value: {},
      page_size: { type: "integer", policy: "restricted" },
    });
    const out = await generate(
      context(
        config,
        [
          event("list::sort", {
            schema: {
              sort: { enum: ["asc", "desc"], required: true },
              country: {},
              tags: {},
              ids: {},
              price: {},
              flag: {},
              any_value: {},
              page_size: { enum: [10, 20] },
            },
          }),
          event("list::other", { schema: { sort: {} } }),
        ],
        null,
        {},
        new Map([["countries", ["RU", "KZ"]]]),
      ),
    );
    expect(out).toContain(`export type ListSortParams = {
  sort: "asc" | "desc";
  country?: "RU" | "KZ";
  tags?: ("a" | "b")[];
  ids?: number[];
  price?: number;
  flag?: boolean;
  anyValue?: string | number | boolean;
  pageSize: 10 | 20;
};`);
    expect(out).toContain(`export type ListOtherParams = {
  sort?: "asc" | "desc" | "none";
};`);
    expect(out).toContain(
      "export function trackListSort(tracker: Tracker, params: ListSortParams): void {",
    );
    expect(out).toContain(
      "export function trackListOther(tracker: Tracker, params: ListOtherParams = {}): void {",
    );
    expect(compile(out)).toEqual([]);
  });

  it("uses the current version of a versioned payload, and marks deprecated events", async () => {
    const config = plan({ old_field: str, new_field: str });
    const out = await generate(
      context(
        config,
        [
          event(
            "a::versioned",
            {
              current: "2",
              "1": { schema: { old_field: { required: true } } },
              "2": { schema: { new_field: { required: true } } },
            } as unknown as EventPayload,
            {
              lifecycle: {
                status: "deprecated",
                deprecatedReason: "Merged",
                replacedBy: "a::other",
              },
            },
          ),
        ],
        null,
      ),
    );
    expect(out).toContain("export type AVersionedParams = {\n  newField: string;\n};");
    expect(out).not.toContain("oldField");
    expect(out).toContain(" * @deprecated Merged. Use a::other\n");
    expect(compile(out)).toEqual([]);
  });

  it("names params in camelCase and keeps the plan names in the payload", async () => {
    const config = plan({ "Item Name": str, auth_method: str, __proto__x: str });
    const out = await generate(
      context(
        config,
        [event("a::b", { schema: { "Item Name": {}, auth_method: {}, __proto__x: {} } })],
        null,
      ),
    );
    const { trackAB } = load(out);
    const { calls, tracker } = recorder();
    trackAB(tracker, { itemName: "x", authMethod: "y" });
    expect(calls).toEqual([["send", "a::b", { "Item Name": "x", auth_method: "y" }]]);
    expect(compile(out)).toEqual([]);
  });

  it("refuses two fields of one event with the same param name", async () => {
    const config = plan({ auth_method: str, authMethod: str });
    await expect(
      generate(
        context(config, [event("a::b", { schema: { auth_method: {}, authMethod: {} } })], null),
      ),
    ).rejects.toThrow(
      "Event 'a::b': fields 'auth_method' and 'authMethod' are both the param 'authMethod'",
    );
  });

  // --- Structured Snowplow events ------------------------------------------------------------------

  describe("structured Snowplow events", () => {
    const config = plan({
      event_category: str,
      event_action: { type: "string", enum: ["open", "close"] },
      event_label: { type: "integer" },
      event_value: { type: "string" },
      dimension_3: str,
    });
    const structured = {
      type: "snowplow",
      structured: true,
      contexts: { cd: "iglu:com.acme/cd/jsonschema/1-0-0" },
      map: {
        event_category: "atomic.se_category",
        event_action: "atomic.se_action",
        event_label: "atomic.se_label",
        event_value: "atomic.se_value",
        "dimension_*": "contexts.cd.*",
      },
    };

    it("calls trackStructEvent with the se_* columns (converted) and contexts", async () => {
      const out = await generate(
        context(
          config,
          [
            event("catalog::sort", {
              schema: {
                event_category: { value: "Catalog" },
                event_action: { required: true },
                event_label: {},
                event_value: {},
                dimension_3: {},
              },
            }),
          ],
          structured,
        ),
      );
      expect(out).toMatchInlineSnapshot(`
        "// Generated by \`opentp generate ts\` from Plan 1.0.0, target web.
        // Do not edit: change the tracking plan and generate again.

        export type SelfDescribingJson = { schema: string; data: Record<string, unknown> };
        export type StructuredEvent = {
          category: string;
          action: string;
          label?: string;
          property?: string;
          value?: number;
          context?: SelfDescribingJson[];
        };

        /**
         * The Snowplow function this module calls. The functions of \`@snowplow/browser-tracker\` fit as
         * they are; with the JavaScript tag, wrap it:
         * \`{ trackStructEvent: (event) => window.snowplow("trackStructEvent", event) }\`
         */
        export interface Tracker {
          trackStructEvent(event: StructuredEvent): void;
        }

        const CONTEXTS = {
          cd: "iglu:com.acme/cd/jsonschema/1-0-0",
        } as const;

        /** Drops undefined values and the objects they leave empty */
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

        /** The contexts that carry a value */
        function contexts(list: SelfDescribingJson[]): SelfDescribingJson[] | undefined {
          const kept: SelfDescribingJson[] = [];
          for (const { schema, data } of list) {
            const value = compact(data);
            if (value !== undefined) kept.push({ schema, data: value });
          }
          return kept.length > 0 ? kept : undefined;
        }

        function structured(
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

        export type CatalogSortParams = {
          eventAction: "open" | "close";
          eventLabel?: number;
          eventValue?: string;
          dimension_3?: string;
        };

        /** \`catalog::sort\` */
        export function trackCatalogSort(tracker: Tracker, params: CatalogSortParams): void {
          tracker.trackStructEvent(structured({
            category: "Catalog",
            action: params.eventAction,
            label: params.eventLabel === undefined ? undefined : String(params.eventLabel),
            value: params.eventValue === undefined ? undefined : Number(params.eventValue),
          }, [
            { schema: CONTEXTS.cd, data: {
              "3": params.dimension_3,
            } },
          ]));
        }

        /**
         * Every event as a method, nested by the folders of its event file:
         * \`analytics.<folder>.<file>(params)\`. Using it keeps every event of the module in the bundle;
         * import single \`track*\` functions to keep only those.
         */
        export function createAnalytics(tracker: Tracker) {
          return {
            catalog: {
              /** \`catalog::sort\` */
              sort: (params: CatalogSortParams) => trackCatalogSort(tracker, params),
            },
          };
        }
        "
      `);
      expect(compile(out)).toEqual([]);
      const { trackCatalogSort } = load(out);
      const { calls, tracker } = recorder();
      trackCatalogSort(tracker, {
        eventAction: "open",
        eventLabel: 7,
        eventValue: "2.5",
        dimension_3: "d",
      });
      trackCatalogSort(tracker, { eventAction: "close" });
      expect(calls).toEqual([
        [
          "trackStructEvent",
          {
            category: "Catalog",
            action: "open",
            label: "7",
            value: 2.5,
            context: [{ schema: "iglu:com.acme/cd/jsonschema/1-0-0", data: { "3": "d" } }],
          },
        ],
        ["trackStructEvent", { category: "Catalog", action: "close" }],
      ]);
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
  });

  // --- Generic -------------------------------------------------------------------------------------

  describe("generic", () => {
    const config = plan({ page: str, step: { type: "integer" } }, { user_id: str, platform: str });
    const events = [event("a::view", { schema: { page: { value: "home" }, step: {} } })];

    it("without a tracker section: send(key, payload) with every field under its own name", async () => {
      const out = await generate(context(config, events, null));
      expect(out).toMatchInlineSnapshot(`
        "// Generated by \`opentp generate ts\` from Plan 1.0.0, target web.
        // Do not edit: change the tracking plan and generate again.

        /** Sends one event: its key and its payload, laid out by the tracker binding of opentp.cli.yaml */
        export interface Tracker {
          send(key: string, payload: Record<string, unknown>): void;
        }

        /** Drops undefined values and the objects they leave empty */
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

        export type AViewParams = {
          userId?: string;
          platform?: string;
          step?: number;
        };

        /** \`a::view\` */
        export function trackAView(tracker: Tracker, params: AViewParams = {}): void {
          tracker.send("a::view", compact({
            user_id: params.userId,
            platform: params.platform,
            page: "home",
            step: params.step,
          }) ?? {});
        }

        /**
         * Every event as a method, nested by the folders of its event file:
         * \`analytics.<folder>.<file>(params)\`. Using it keeps every event of the module in the bundle;
         * import single \`track*\` functions to keep only those.
         */
        export function createAnalytics(tracker: Tracker) {
          return {
            a: {
              /** \`a::view\` */
              view: (params?: AViewParams) => trackAView(tracker, params),
            },
          };
        }
        "
      `);
      expect(compile(out)).toEqual([]);
      const { calls, tracker } = recorder();
      load(out).trackAView(tracker, { step: 2, userId: "u" });
      expect(calls).toEqual([["send", "a::view", { page: "home", step: 2, user_id: "u" }]]);
    });

    it("nests the payload by the paths of a generic binding and leaves setBy fields out", async () => {
      const out = await generate(
        context(config, events, {
          type: "generic",
          map: { page: "ctx.page", step: "ctx.flow.step" },
          setBy: { app: ["user_id"], tracker: ["platform"] },
        }),
      );
      expect(out).toContain("export type AppFields = {\n  user_id?: string;\n};");
      expect(out).not.toContain("userId");
      expect(compile(out)).toEqual([]);
      const { calls, tracker } = recorder();
      load(out).trackAView(tracker, { step: 1 });
      load(out).trackAView(tracker);
      expect(calls).toEqual([
        ["send", "a::view", { ctx: { page: "home", flow: { step: 1 } } }],
        ["send", "a::view", { ctx: { page: "home" } }],
      ]);
    });

    it("places the fields of one event by tracker.events", async () => {
      const out = await generate(
        context(
          config,
          [event("a::view", { schema: { page: {} } }), event("a::other", { schema: { page: {} } })],
          { type: "generic", map: { page: "p" }, events: { "a::view": { map: { page: "q" } } } },
        ),
      );
      const { calls, tracker } = recorder();
      const module = load(out);
      module.trackAView(tracker, { page: "x" });
      module.trackAOther(tracker, { page: "x" });
      expect(calls).toEqual([
        ["send", "a::view", { q: "x" }],
        ["send", "a::other", { p: "x" }],
      ]);
    });
  });

  it.each(["ga4", "amplitude", "segment"])("refuses tracker type %s for now", async (type) => {
    const config = plan({ page: str });
    await expect(
      generate(context(config, [event("a::view", { schema: { page: {} } })], { type })),
    ).rejects.toThrow(
      `Tracker type ${type} is not supported by the ts generator yet (supported: snowplow, generic)`,
    );
  });

  // --- Targets -------------------------------------------------------------------------------------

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
      expect(ios).toContain("export function trackABoth(");
      expect(ios).not.toContain("trackAWebOnly");
      expect(ios).toContain("target ios.");
      const web = await generate(context(config, events, null, { target: "web" }));
      expect(web).toContain("export function trackAWebOnly(");
    });

    it("writes a file with --output", async () => {
      const result = await tsGenerator.generate(
        context(config, events, null, { target: "web", output: "src/events.gen.ts" }),
      );
      expect(result.stdout).toBeUndefined();
      expect(result.files?.[0].path).toBe("src/events.gen.ts");
    });
  });

  // --- Analytics object ----------------------------------------------------------------------------

  describe("analytics object", () => {
    const config = plan({ page: str });

    it("nests methods by the folders of the event files, whatever the key looks like", async () => {
      const out = await generate(
        context(
          config,
          [
            event(
              "Open CRM",
              { schema: { page: {} } },
              { relativePath: "web/crm/open-panel.yaml" },
            ),
            event("crm.close", { schema: {} }, { relativePath: "web/crm/close.yml" }),
            event("home", { schema: {} }, { relativePath: "home.yaml" }),
          ],
          null,
        ),
      );
      expect(out).toContain(`export function createAnalytics(tracker: Tracker) {
  return {
    web: {
      crm: {
        /** \`Open CRM\` */
        openPanel: (params?: OpenCRMParams) => trackOpenCRM(tracker, params),
        /** \`crm.close\` */
        close: () => trackCrmClose(tracker),
      },
    },
    /** \`home\` */
    home: () => trackHome(tracker),
  };
}`);
      expect(
        compile(
          out,
          'import { createAnalytics } from "./events";\ncreateAnalytics({ send() {} }).web.crm.close();\n',
        ),
      ).toEqual([]);
    });

    it("refuses a name that is both a method and a group", async () => {
      await expect(
        generate(
          context(
            config,
            [
              event("a", { schema: {} }, { relativePath: "crm.yaml" }),
              event("b", { schema: {} }, { relativePath: "crm/open.yaml" }),
            ],
            null,
          ),
        ),
      ).rejects.toThrow(
        "Event files 'crm.yaml' and 'crm/open.yaml': 'crm' is both a method and a group of the analytics object",
      );
    });

    it("refuses two events with the same function name, naming both keys", async () => {
      await expect(
        generate(
          context(
            config,
            [
              event("a::b_c", { schema: {} }),
              event("a::bC", { schema: {} }, { relativePath: "x/y.yaml" }),
            ],
            null,
          ),
        ),
      ).rejects.toThrow("Events 'a::b_c' and 'a::bC' are both the function 'trackABC'");
    });
  });
});
