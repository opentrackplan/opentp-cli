// Feed the original Vitest assertions the streams and exit code of a real
// executable. No TypeScript command implementation is used by this adapter.
import { spawn } from "node:child_process";
import { appendFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { expect, onTestFinished } from "vitest";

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

function probePlugin(generator) {
  const root = mkdtempSync(join(tmpdir(), "opentp-probe-"));
  const dir = join(root, "probe");
  mkdirSync(dir);
  // Capture the data and test the freeze and copy semantics inside the VM.
  writeFileSync(
    join(dir, "index.js"),
    `
    export default {name: ` +
      JSON.stringify(generator.name) +
      `, generate(ctx) {
      function frozen(o) {
        return o == null || typeof o !== 'object' ||
          (Object.isFrozen(o) && Object.values(o).every(frozen))
      }
      if (!frozen(ctx.cliConfig)) throw Error('Mutable CLI settings')
      if (!(ctx.dictionaries instanceof Map)) throw Error('Expected dictionary map')
      const values = ctx.events.map(e => {
        const copy = ctx.effective(e)
        copy.__probe = true
        const actual = ctx.effective(e)
        if (actual.__probe) throw Error('Shared effective fields')
        return actual
      })
      return { stdout:JSON.stringify([{...ctx,dictionaries:[...ctx.dictionaries]},values]) }
    }}
  `,
  );
  return root;
}
function replay(probe, output) {
  const [ctx, values] = JSON.parse(output);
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
  const probe = probes.get(args[args.indexOf("generate") + 1]);
  const dir = probe && probePlugin(probe);
  const child = spawn(binary, dir ? [...args, "--external-generators", dir] : args, {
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
  }).finally(() => {
    if (dir) rmSync(dir, { recursive: true, force: true });
  });
  const output = Buffer.concat(stdout).toString("utf8");
  const error = Buffer.concat(stderr).toString("utf8");
  if (output) {
    if (probe) replay(probe, output);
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
