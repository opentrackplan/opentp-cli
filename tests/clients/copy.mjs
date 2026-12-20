// Fetch the same call text and imports that the local reference copies.
import assert from "node:assert/strict";
import { serve } from "../compat/service.mjs";

export async function snippets(binary, path, language, target, keys) {
  const server = await serve(binary, path);
  try {
    const get = async (endpoint) => {
      const res = await fetch(server.address + "/api/" + endpoint);
      const data = await res.json();
      assert.equal(res.status, 200, JSON.stringify(data));
      return data;
    };
    const { generation } = await get("status");
    const calls = [];
    const imports = new Set();
    for (const key of keys) {
      const data = await get("snippet?" + new URLSearchParams({ language, key, target, generation }));
      assert.equal(data.status, "ready", JSON.stringify(data));
      for (const item of data.imports) imports.add(item);
      calls.push(data.code);
    }
    return { calls, imports: [...imports] };
  } finally {
    await server.stop();
  }
}
