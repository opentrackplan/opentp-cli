// Launch only the supplied executable. The reference itself has no runtime dependencies.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

export const cliEnv = Object.fromEntries(
  Object.entries(process.env).filter(([name]) => !/^(?:OPENTP_|PATH$)/i.test(name)),
);
cliEnv.PATH = "";
export const cases = JSON.parse(
  readFileSync(new URL("../data/spec-2026-11.json", import.meta.url)),
).cases;
export const getCase = (id) => cases.find((item) => item.id === id);
export function write(root, file, value) {
  const path = join(root, file);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, typeof value === "string" ? value : JSON.stringify(value));
}
export function fixture(id = "recognizedHits") {
  const dir = mkdtempSync(join(tmpdir(), "opentp-serve-"));
  for (const [file, doc] of Object.entries(getCase(id).files)) write(dir, file, doc);
  return { dir, dispose: () => rmSync(dir, { recursive: true, force: true }) };
}
export async function serve(binary, root, extra = []) {
  const child = spawn(resolve(binary), ["serve", "--port", "0", "--root", resolve(root), ...extra], {
    stdio: ["ignore", "pipe", "pipe"],
    env: cliEnv,
  });
  let stderr = "",
    stdout = "";
  child.stdout.on("data", (chunk) => {
    stdout += chunk;
  });
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  const done = new Promise((resolve) => child.once("close", (code) => resolve(code)));
  const address = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      child.kill();
      reject(new Error("Server startup timed out"));
    }, 20000);
    const stop = () => clearTimeout(timeout);
    child.on("error", (err) => {
      stop();
      reject(err);
    });
    child.on("close", () => {
      stop();
      reject(new Error(stderr));
    });
    child.stderr.on("data", () => {
      const match = stderr.match(/http:\/\/127\.0\.0\.1:\d+\//);
      if (match) {
        stop();
        resolve(match[0].slice(0, -1));
      }
    });
  });
  return {
    address,
    async stop() {
      child.kill("SIGINT");
      const timer = setTimeout(() => child.kill("SIGKILL"), 5000);
      const exit = await done;
      clearTimeout(timer);
      if (process.platform !== "win32") assert.equal(exit, 0, stderr);
      assert.equal(stdout, "");
      return stderr;
    },
  };
}
export const hash = (data) => createHash("sha256").update(data).digest("hex");
