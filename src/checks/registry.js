// The embedded and external hosts use the same plugin arguments and return types.
(() => {
  const registry = new Map();
  const steps = new Map();
  globalThis.__register = (kind, folder, ns) => {
    const plugin = ns.default || ns[folder];
    if (!plugin || typeof plugin[kind] !== "function" || typeof plugin.name !== "string") return "";
    registry.set(`${kind}:${plugin.name}`, plugin);
    return plugin.name;
  };
  const freeze = (x) => {
    if (x && typeof x === "object" && !Object.isFrozen(x)) {
      Object.freeze(x);
      for (const child of Object.values(x)) freeze(child);
    }
    return x;
  };
  globalThis.__call = async (kind, name, input) => {
    const plugin = registry.get(`${kind}:${name}`);
    const args = JSON.parse(input);
    let result;
    if (kind === "factory") {
      const key = JSON.stringify([name, args[0]]);
      if (!steps.has(key)) steps.set(key, plugin.factory(args[0]));
      result = await steps.get(key)(args[1]);
    } else if (kind === "generate") {
      const ctx = args[0];
      ctx.cliConfig = freeze(ctx.cliConfig);
      ctx.dictionaries = new Map(Object.entries(ctx.dictionaries));
      const resolved = new Map(ctx.events.map((ev, i) => [ev, args[1][i]]));
      ctx.effective = (event) => {
        const data =
          resolved.get(event) ??
          resolved.get(ctx.events.find((e) => e.relativePath === event.relativePath));
        return data === undefined ? undefined : JSON.parse(JSON.stringify(data));
      };
      result = await plugin.generate(ctx);
    } else {
      result = await plugin.validate(...args);
      if (!result || typeof result !== "object") {
        throw new Error(
          `expected a result object, got ${result === null ? "null" : typeof result}`,
        );
      }
    }
    return JSON.stringify(result ?? null);
  };
})();
