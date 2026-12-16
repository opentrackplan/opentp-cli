// Runtime bindings are installed only in the context of explicitly enabled plugins.
(() => {
  const write = (...values) =>
    __print(`${values.map((v) => (typeof v === "string" ? v : JSON.stringify(v))).join(" ")}\n`);
  globalThis.console = Object.fromEntries(
    ["log", "dir", "table", "info", "warn", "error", "debug", "trace"].map((key) => [key, write]),
  );
  const stream = {
    write: (s) => {
      __print(String(s));
      return true;
    },
  };
  globalThis.process = {
    stdout: stream,
    stderr: stream,
    cwd: __cwd,
    env: JSON.parse(__environment()),
  };
  const modules = new Map();
  globalThis.__require = (base, specifier) => {
    const path = __resolve(base, specifier);
    if (!path) throw new Error(`Cannot find module '${specifier}'`);
    if (path.startsWith("node:")) return globalThis.__builtin(path.slice(5));
    if (modules.has(path)) return modules.get(path).exports;
    const module = { exports: {} };
    modules.set(path, module);
    const source = __read(path);
    if (path.endsWith(".json")) module.exports = JSON.parse(source);
    else {
      const load = new Function("module", "exports", "require", "__filename", "__dirname", source);
      load(module, module.exports, (s) => __require(path, s), path, __dirnameOf(path));
    }
    return module.exports;
  };
})();
