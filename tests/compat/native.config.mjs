import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";
import { redirectChanges } from "./redirect-changes.mjs";

const adapter = fileURLToPath(new URL("./native.mjs", import.meta.url));
const bridge = fileURLToPath(new URL("./generators.mjs", import.meta.url));
const load = JSON.stringify(fileURLToPath(new URL("./load.mjs", import.meta.url)));
const mcp = JSON.stringify(fileURLToPath(new URL("./mcp.mjs", import.meta.url)));
export default defineConfig({
  plugins: [
    {
      name: "use-native-cli",
      enforce: "pre",
      transform(source, id) {
        if (id.endsWith("/src/meta.ts")) {
          return source.replace(
            "VERSION: string = pkg.version",
            `VERSION: string = ${JSON.stringify(process.env.OPENTP_TEST_VERSION)}`,
          );
        }
        if (!id.endsWith(".spec.ts")) return;
        source = redirectChanges(source, id);
        if (id.endsWith("/mcp/server.spec.ts")) {
          return (
            source.replace(
              / {2}const \[clientTransport, serverTransport\][\s\S]*?await server.connect\(serverTransport\);/,
              "  const clientTransport = nativeTransport(root,tools);",
            ) +
            "\nimport { nativeTransport } from " +
            mcp +
            ";"
          );
        }
        if (id.endsWith("/mcp/tools.spec.ts")) {
          return source
            .replace('from "./plan";', `from ${mcp};`)
            .replace('from "./tools";', `from ${mcp};`);
        }
        if (id.endsWith("/application.spec.ts") || id.endsWith("/tracker.cli.spec.ts")) {
          source = source
            .replaceAll('from "../mcp/plan";', `from ${mcp};`)
            .replaceAll('from "../mcp/tools";', `from ${mcp};`);
        }
        if (id.endsWith("/mcp/search.spec.ts"))
          return source.replace('from "./search";', `from ${load};`);
        if (id.endsWith("/migrate.spec.ts")) {
          return source
            .replace(
              'import { type MigrateMode, migrate } from "./index";',
              `import { migrate, cliRange } from ${load};`,
            )
            .replace('import { cliRange } from "./cli-config";', "");
        }
        if (id.endsWith("/import.spec.ts")) {
          return source
            .replace(
              'import { planImport, splitDocuments, writeImport } from "./index";',
              "import { planImport, splitDocuments } from " +
                load +
                '; import {writeImport} from "./index";',
            )
            .replaceAll(
              'await import("../cli")',
              '{ ...await import("../cli"), main:(await import(' +
                JSON.stringify(adapter) +
                ")).main }",
            );
        }
        if (id.endsWith("/event.spec.ts")) {
          return source
            .replace(
              'import { loadEvents } from "./event";',
              `import { loadEvents, validateEvents } from ${load};`,
            )
            .replace("{ errorsOnly, validateEvents }", "{ errorsOnly }");
        }
        if (id.endsWith("/fixtures.spec.ts")) {
          return (
            source.replace(
              /const \{ events, issues \} = loadEvents[\s\S]+?\n\}\n/,
              "return fixture(root,config,cli,options);\n}\n",
            ) +
            "\nimport {fixture} from " +
            load +
            ";"
          );
        }
        if (id.endsWith("/application.spec.ts")) {
          const [before, after] = source.split('vi.stubGlobal("fetch", fetchMock);');
          if (!after) throw Error("Missing application webhook fixtures");
          const patched = after.replace(
            /url: ("https:\/\/(?:app|plan)\.example\.com\/[a-z]+")/g,
            "url: local($1)",
          );
          if (patched.split("url: local(").length !== 4)
            throw Error("Expected three local-only webhook fixtures");
          source =
            before +
            "const local = await loopback(fetchMock);" +
            patched +
            "\nimport { loopback } from " +
            JSON.stringify(adapter) +
            ";";
        }
        if (id.endsWith("/generator.spec.ts")) {
          return source.replace(
            /(import\s*\{[^}]*(?:(?:json|yaml|template|ts)Generator|exportName|getGenerator)[^}]*\}\s*from\s*)"\.{1,2}\/(?:index|names)";/g,
            (_, start) => `${start + JSON.stringify(bridge)};`,
          );
        }
        const code = source.replace(
          /import\s*\{([^}]*\bmain\b[^}]*)\}\s*from\s*"(\.\.?\/cli)";/g,
          (_, imports, path) => `import { main } from ${JSON.stringify(adapter)};
          import { ${imports
            .split(",")
            .filter((k) => k.trim() !== "main")
            .join(",")} } from "${path}";`,
        );
        if (code !== source)
          return code.replace(
            /import\s*\{(?:\s*type GeneratorContext,)?\s*registerGenerator\s*\}\s*from\s*"\.\.?\/(?:generators|registry)";/g,
            `import { registerGenerator } from ${JSON.stringify(adapter)};`,
          );
      },
    },
  ],
  test: {
    globals: true,
    include: [
      "src/cli.spec.ts",
      "src/core/overlap.spec.ts",
      "src/core/semantics.spec.ts",
      "src/import/import.spec.ts",
      "src/core/event.spec.ts",
      "src/core/fixtures.spec.ts",
      "src/cliconfig/application.spec.ts",
      "src/cliconfig/tracker.cli.spec.ts",
      "src/migrate/command.spec.ts",
      "src/migrate/migrate.spec.ts",
      "src/mcp/search.spec.ts",
      "src/mcp/tools.spec.ts",
      "src/mcp/server.spec.ts",
      "src/generators/context.spec.ts",
      "src/generators/*/generator.spec.ts",
    ],
    testTimeout: 30000,
  },
});
