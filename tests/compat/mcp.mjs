// Vitest calls some functions synchronously. A one-shot bridge handles those.
// Reloads, webhooks and asynchronous tools share one native store per session.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { afterAll } from "vitest";
import { call } from "./generators.mjs";
import { record } from "./native.mjs";

const sessions = new Set();
afterAll(async () => {
  await Promise.all([...sessions].map((session) => session.close()));
});
export class ToolError extends Error {}
export class PlanError extends Error {}

export class PlanStore {
  constructor(root, options = {}) {
    this.options = { root, ...options };
    this.child = spawn(process.env.OPENTP_TEST_BRIDGE, ["--snapshots"], {
      stdio: ["pipe", "pipe", "inherit"],
    });
    this.pending = [];
    this.done = new Promise((resolve, reject) => {
      this.child.on("error", reject);
      this.child.on("close", (code, signal) => {
        if (code !== 0) {
          const err = Error(`Rust snapshot bridge exited with ${signal ?? code}`);
          for (const { reject } of this.pending) reject(err);
          reject(err);
        } else resolve();
      });
    });
    createInterface({ input: this.child.stdout }).on("line", (line) => {
      const { resolve, reject, type } = this.pending.shift();
      const response = JSON.parse(line);
      if (response.error) reject(new type(response.error));
      else resolve(response.result);
    });
    sessions.add(this);
  }
  async close() {
    this.child.stdin.end();
    await this.done;
    sessions.delete(this);
  }
  async request(input, type = ToolError) {
    try {
      const result = await new Promise((resolve, reject) => {
        this.pending.push({ resolve, reject, type });
        this.child.stdin.write(`${JSON.stringify({ ...this.options, ...input })}\n`);
      });
      record(0, input.name ?? input.op);
      return result;
    } catch (e) {
      record(1, input.name ?? input.op);
      throw e;
    }
  }
  async current() {
    const data = await this.request({ op: "current" }, PlanError);
    if (this.snapshot?.generation !== data.generation) {
      Object.defineProperty(data, "session", { value: this });
      Object.defineProperty(data, "overlapIndex", {
        get: () => call({ ...this.options, op: "index" }),
      });
      this.snapshot = data;
    }
    return this.snapshot;
  }
}
function sync(plan, name, args = {}, groups) {
  try {
    return call({ op: "tool", ...plan.session.options, name, args, groups: groups && [...groups] });
  } catch (e) {
    throw new ToolError(e.message);
  }
}
const invoke =
  (name) =>
  (plan, args = {}) =>
    plan.session.request({ op: "tool", name, args });
export const describePlan = (plan, groups) => sync(plan, "describe_plan", {}, groups);
export const getEvent = (plan, args) => sync(plan, "get_event", args);
export const listDictionaries = (plan) => sync(plan, "list_dictionaries");
export const getDictionary = (plan, args) => sync(plan, "get_dictionary", args);
export const searchEvents = (plan, args) => sync(plan, "search_events", args);
export const validatePlan = invoke("validate_plan");
export const validateEventDraft = invoke("validate_event_draft");
export const generate = invoke("generate");
export const suggestEvent = invoke("suggest_event");

import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";
export function nativeTransport(root, groups) {
  const transport = new StdioClientTransport({
    command: process.env.OPENTP_TEST_BRIDGE,
    args: ["--server", root, ...(groups ?? [])],
  });
  const send = transport.send.bind(transport);
  transport.send = (msg, ...args) => {
    if (msg.id !== undefined) record(0, msg.method);
    return send(msg, ...args);
  };
  return transport;
}
