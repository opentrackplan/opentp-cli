// Optional Node or Bun adapter for trusted plugins which use runtime-specific APIs.
// The parent starts us in an empty directory before setting the working directory.

import { Console } from "node:console";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";

const send = process.stdout.write.bind(process.stdout);
process.stdout.write = process.stderr.write.bind(process.stderr);
globalThis.console = new Console(process.stderr, process.stderr);
for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
  try {
    const message = JSON.parse(line);
    let result;
    switch (message.op) {
      case "start":
        process.chdir(message.cwd);
        result = true;
        break;
      case "load": {
        const ns = await import(pathToFileURL(message.file).href);
        result = globalThis.__register(message.kind, message.folder, ns);
        break;
      }
      case "call":
        result = JSON.parse(
          await globalThis.__call(message.kind, message.name, JSON.stringify(message.args)),
        );
        break;
      default:
        throw Error("Unknown plugin operation");
    }
    send(`${JSON.stringify({ result })}\n`);
  } catch (e) {
    send(`${JSON.stringify({ error: e?.message ?? String(e) })}\n`);
  }
}
