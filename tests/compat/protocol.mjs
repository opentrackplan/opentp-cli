// Verify both MCP protocol revisions over stdio with the shipped executable.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import { version } from "./current.mjs";

const [candidate, ...extra] = process.argv.slice(2);
if (!candidate || extra.length) throw Error("Usage: node tests/compat/protocol.mjs <executable>");
const plan = "tests/data/coverage-valid";
const event = "events/auth/2/false/login_button_click.yaml";
const key = "auth::login_button_click::click::login_button::p2::internal-false";
const taxonomy = {
  area: "auth",
  priority_level: 2,
  is_internal: false,
  event: "login_button_click",
  action: "User clicks the login button",
  action_detail: "click::login button",
  custom_id: "cid_login_button",
};
const call = (name, args = {}) => ["tools/call", { name, arguments: args }];
const read = (uri) => ["resources/read", { uri }];
const cases = [
  ["tools/list"],
  ["resources/list"],
  ["resources/templates/list"],
  read("opentp://plan/summary"),
  read(`opentp://events/${encodeURIComponent(key)}`),
  read("opentp://events/zz"),
  call("missing"),
  call("get_event"),
  call("get_event", { key: "" }),
  call("search_events", { query: "abc", limit: 51 }),
  call("search_events", { query: "login button" }),
  call("get_event", { key }),
  call("describe_plan"),
  call("validate_event_draft", { path: event, yaml: readFileSync(resolve(plan, event), "utf8") }),
  call("list_dictionaries"),
  call("get_dictionary", { name: "taxonomy/areas" }),
  call("validate_plan"),
  call("validate_plan", { files: [event, "xyz.yaml"] }),
  call("generate", { generator: "json" }),
  call("generate", { generator: "yaml" }),
  call("generate", { generator: "json", full: true }),
  call("generate", { generator: "yaml", full: true }),
  call("suggest_event", { taxonomy }),
  ["shutdown"],
];
const clientInfo = { name: "tester", version: "1" };
const metadata = {
  "io.modelcontextprotocol/protocolVersion": "2026-07-28",
  "io.modelcontextprotocol/clientInfo": clientInfo,
  "io.modelcontextprotocol/clientCapabilities": {},
};
async function session(command, modern) {
  const child = spawn(resolve(command), ["mcp", "--root", plan], {
    env: Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k))),
    stdio: ["pipe", "pipe", "inherit"],
  });
  const timer = setTimeout(() => child.kill(), 60000);
  const done = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code, signal) => resolve(signal ?? code));
  });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const replies = [];
  async function send(method, params = {}) {
    const id = replies.length + 1;
    child.stdin.write(
      `${JSON.stringify({
        jsonrpc: "2.0",
        id,
        method,
        params: modern ? { ...params, _meta: metadata } : params,
      })}\n`,
    );
    const line = await lines.next();
    assert.ok(!line.done, `server closed on ${method}`);
    const result = JSON.parse(line.value);
    assert.equal(result.jsonrpc, "2.0");
    assert.equal(result.id, id);
    replies.push(result);
  }
  try {
    if (modern) await send("server/discover");
    else {
      await send("initialize", { protocolVersion: "2025-06-18", clientInfo, capabilities: {} });
      child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
    }
    for (const [method, params] of cases) await send(method, params);
    child.stdin.end();
    assert.equal((await lines.next()).done, true);
    assert.equal(await done, 0);
    return replies;
  } finally {
    clearTimeout(timer);
    if (child.exitCode === null) child.kill();
  }
}
for (const modern of [false, true]) {
  const protocol = modern ? "2026-07-28" : "2025-06-18";
  const replies = await session(candidate, modern);
  function implementation(row) {
    return modern
      ? row.result?._meta?.["io.modelcontextprotocol/serverInfo"]
      : row.result?.serverInfo;
  }
  assert.equal(implementation(replies[0]).version, version);
  for (const row of replies) {
    if (implementation(row)) assert.equal(implementation(row).version, version);
  }
  assert.equal(replies.length, 25);
  assert.equal(
    modern ? replies[0].result.supportedVersions[0] : replies[0].result.protocolVersion,
    protocol,
  );
  assert.equal(replies[1].result.tools.length, 10);
  const revision = replies[4].result._meta["opentp.dev/planRevision"];
  assert.match(revision, /^[a-f0-9]{64}$/);
  for (const index of [5, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23])
    assert.equal(replies[index].result._meta["opentp.dev/planRevision"], revision);
  assert.ok(replies[1].result.tools.every(t => !t.annotations.openWorldHint));
  assert.equal(replies[4].result.contents[0].text, replies[13].result.content[0].text);
  assert.equal(replies[5].result.contents[0].text, replies[12].result.content[0].text);
  assert.equal(replies[6].error.code, -32602);
  assert.equal(replies[7].error.code, -32602);
  for (const index of [8, 9, 10]) assert.equal(replies[index].result.isError, true);
  assert.equal(replies.at(-1).error.code, -32601);
  const compact = JSON.parse(replies[19].result.content[0].text);
  assert.ok(compact.events.length > 0);
  assert.ok(!compact.catalog && !compact.events[0].effectivePayload);
  assert.ok(Object.values(compact.events[0].payload)[0].fields);
  const full = JSON.parse(replies[21].result.content[0].text);
  assert.ok(full.catalog && full.events[0].effectivePayload);
  assert.ok(replies[22].result.content[0].text.includes("effectivePayload:"));
  assert.ok(replies[20].result.content[0].text.includes("events:"));
  console.log("MCP", protocol, replies.length, "responses verified");
}
