// Feed the original Vitest assertions the streams and exit code of a real
// executable. No TypeScript command implementation is used by this adapter.
import { spawn } from "node:child_process";
import { appendFileSync } from "node:fs";
import { createServer } from "node:http";
import { relative } from "node:path";
import { expect, onTestFinished } from "vitest";
import { call } from "./generators.mjs";

// The executable has no access to vi.stubGlobal. Route the fake webhook
// bindings to a disposable server, passing each original URL to the spy.
export async function loopback(fetchMock) {
  const server = createServer((request, response) => {
    const url = decodeURIComponent(request.url.slice(1));
    request.resume();
    fetchMock(url);
    response.writeHead(200).end();
  });
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  onTestFinished(() => new Promise((resolve) => server.close(resolve)));
  return (url) => `http://127.0.0.1:${server.address().port}/${encodeURIComponent(url)}`;
}

export function record(status, operation = "cli") {
  const trace = process.env.OPENTP_TEST_TRACE;
  const { currentTestName, testPath } = expect.getState();
  if (!trace || !currentTestName) return;
  appendFileSync(
    trace,
    `${JSON.stringify({
      file: relative(process.cwd(), testPath).replaceAll("\\", "/"),
      name: currentTestName,
      status,
      operation,
    })}\n`,
  );
}

const probes = new Map();
export function registerGenerator(generator) {
  probes.set(generator.name, generator);
}

// Inspect native generator inputs via the test-only bridge. The executable
// itself uses the JSON generator, so command failures still reach Vitest.
function replay(probe, [ctx, values]) {
  function freeze(o) {
    if (o && typeof o === "object") {
      for (const v of Object.values(o)) freeze(v);
      Object.freeze(o);
    }
  }
  freeze(ctx.cliConfig);
  ctx.dictionaries = new Map(ctx.dictionaries);
  ctx.effective = (e) => structuredClone(values[ctx.events.indexOf(e)]);
  probe.generate(ctx);
}

export async function main(args = []) {
  const { OPENTP_TEST_BINARY: binary, OPENTP_TEST_TRACE: trace, ...env } = process.env;
  if (!binary) throw Error("Set OPENTP_TEST_BINARY to the absolute path of the Rust executable");
  const argv = [...args];
  const index = argv.indexOf("generate") + 1;
  const probe = index && probes.get(argv[index]);
  if (probe) argv[index] = "json";
  const child = spawn(binary, argv, {
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  const stdout = [],
    stderr = [];
  child.stdout.on("data", (data) => stdout.push(data));
  child.stderr.on("data", (data) => stderr.push(data));
  const status = await new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code, signal) =>
      signal ? reject(Error(`opentp terminated with ${signal}`)) : resolve(code),
    );
  });
  const output = Buffer.concat(stdout).toString("utf8");
  const error = Buffer.concat(stderr).toString("utf8");
  if (output) {
    if (probe && status === 0) replay(probe, call({ op: "context", args: argv }));
    else if (args.includes("generate") && !args.includes("--help")) process.stdout.write(output);
    else if (
      args.includes("--version") ||
      args.includes("-V") ||
      args.includes("version") ||
      ((args.includes("migrate") || args.includes("import")) && !args.includes("--json"))
    ) {
      for (const line of output.replace(/\n$/, "").split("\n")) console.log(line);
    } else console.log(output.replace(/\n$/, ""));
  }
  if (error) for (const line of error.replace(/\n$/, "").split("\n")) console.error(line);
  if (trace) record(status);
  return status;
}
