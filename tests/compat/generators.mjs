import { spawnSync } from "node:child_process";
import { dirname, extname, join } from "node:path";
import { record } from "./native.mjs";

const cli = process.env.OPENTP_TEST_BINARY;
const bridge =
  process.env.OPENTP_TEST_BRIDGE ?? join(dirname(cli), "examples", `compat${extname(cli)}`);
export function call(input) {
  const result = spawnSync(bridge, [], {
    encoding: "utf8",
    input: JSON.stringify(input),
    maxBuffer: 128 << 20,
  });
  if (result.error || result.status !== 0) throw result.error ?? new Error(result.stderr);
  const response = JSON.parse(result.stdout);
  record(response.error ? 1 : 0, input.op);
  if (response.error) throw new Error(response.error);
  return response.result;
}
const generators = new Map(
  ["ts", "template", "json", "yaml"].map((name) => [
    name,
    {
      get name() {
        return call({ op: "registry" }).find((n) => n === name);
      },
      generate(ctx) {
        return call({
          op: "generate",
          name,
          context: { ...ctx, dictionaries: Object.fromEntries(ctx.dictionaries) },
        });
      },
    },
  ]),
);
export const exportName = (name) => call({ op: "exportName", name });
export const propertyKey = (name, literal) => call({ op: "propertyKey", name, literal });
export const getGenerator = (name) =>
  call({ op: "registry" }).includes(name) ? generators.get(name) : undefined;
export const tsGenerator = generators.get("ts");
export const jsonGenerator = generators.get("json");
export const yamlGenerator = generators.get("yaml");
export const templateGenerator = generators.get("template");
