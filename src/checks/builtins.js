// Trusted plugins may use the local file and path APIs with either
// require() or import. The validation regex runtime has no access to these.
(() => {
  const { platform, arch, pid, home, tmp } = JSON.parse(__host);
  const windows = platform === "win32";
  const pending = new Map();
  let timer = 0;
  const schedule = (fn, delay = 1, ...args) => {
    const id = ++timer;
    const ms = Number(delay);
    const end = Date.now() + (ms >= 1 && ms <= 2147483647 ? Math.trunc(ms) : 1);
    pending.set(id, { fn: () => fn(...args), end });
    return id;
  };
  const timers = {
    setTimeout: schedule,
    clearTimeout: (id) => pending.delete(id),
    setImmediate: (fn, ...args) => schedule(fn, 0, ...args),
    clearImmediate: (id) => pending.delete(id),
  };
  Object.assign(globalThis, timers);
  globalThis.queueMicrotask = (fn) => Promise.resolve().then(fn);
  globalThis.__tick = () => {
    let first;
    for (const [id, task] of pending) {
      if (!first || task.end < first.end) first = { id, ...task };
    }
    if (!first) return false;
    pending.delete(first.id);
    __sleep(Math.max(0, first.end - Date.now()));
    first.fn();
    return true;
  };
  const promised = {
    setTimeout: (ms, value) => new Promise((resolve) => schedule(resolve, ms, value)),
    setImmediate: (value) => new Promise((resolve) => schedule(resolve, 0, value)),
  };
  const utf8 = (encoding) => {
    if (encoding && !/^utf-?8$/i.test(encoding)) throw Error(`Unsupported encoding: ${encoding}`);
  };
  class Buffer extends Uint8Array {
    static from(input, encoding) {
      if (typeof input === "string") {
        utf8(encoding);
        input = __encode(input);
      }
      return new Buffer(input);
    }
    static alloc(length, fill = 0) {
      return new Buffer(length).fill(fill);
    }
    static isBuffer(b) {
      return b instanceof Buffer;
    }
    static byteLength(s, encoding) {
      return Buffer.from(s, encoding).byteLength;
    }
    toString(encoding, start, end) {
      utf8(encoding);
      return __decode(Array.from(this.subarray(start, end)));
    }
    toJSON() {
      return { type: "Buffer", data: Array.from(this) };
    }
  }
  globalThis.Buffer = Buffer;
  globalThis.TextEncoder = class {
    encode(s = "") {
      return __encode(String(s));
    }
  };
  globalThis.TextDecoder = class {
    constructor(encoding) {
      utf8(encoding);
    }
    decode(bytes = []) {
      return Buffer.from(bytes).toString();
    }
  };
  const encoding = (o) => (typeof o === "string" ? o : o?.encoding);
  const write = (p, data, options, flag) => {
    if (typeof p !== "string" || (typeof data !== "string" && !ArrayBuffer.isView(data))) {
      throw TypeError("Expected a file path and a string or byte array");
    }
    if (options?.mode !== undefined || options?.flush)
      throw Error("Unsupported file write options");
    const bytes =
      typeof data === "string"
        ? Buffer.from(data, encoding(options))
        : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    __write(p, Array.from(bytes), options?.flag ?? flag);
  };
  Object.assign(process, { platform, arch, pid });
  const os = {
    platform: () => platform,
    arch: () => arch,
    tmpdir: () => tmp,
    homedir: () => home,
    EOL: windows ? "\r\n" : "\n",
  };
  const path = {
    sep: windows ? "\\" : "/",
    delimiter: windows ? ";" : ":",
    isAbsolute: (p) => __path("absolute", [p]) === "true",
    basename: (p, suffix) => {
      const file = __path("basename", [p]);
      return suffix && file.endsWith(suffix) ? file.slice(0, -suffix.length) : file;
    },
  };
  for (const op of ["resolve", "normalize", "join", "relative", "dirname", "extname"]) {
    path[op] = (...parts) => __path(op, parts);
  }
  function file(op, p, s = "") {
    const { value, error } = JSON.parse(__fs(op, String(p), String(s)));
    if (error) throw Error(error);
    return value;
  }
  const fs = {
    existsSync: (p) => file("exists", p),
    readFileSync: (p, o) => {
      const enc = encoding(o);
      if (!enc) return Buffer.from(__bytes(p));
      utf8(enc);
      return file("read", p);
    },
    writeFileSync: (p, data, o) => write(p, data, o, "w"),
    appendFileSync: (p, data, o) => write(p, data, o, "a"),
    mkdirSync: (p, o) => {
      file("mkdir", p, o?.recursive ? "recursive" : "");
    },
    readdirSync: (p) => file("readdir", p),
    realpathSync: (p) => file("realpath", p),
    statSync: (p) => {
      const stat = file("stat", p);
      return {
        ...stat,
        isFile: () => stat.isFile,
        isDirectory: () => stat.isDirectory,
        mtime: new Date(stat.mtimeMs),
      };
    },
  };
  fs.promises = {};
  for (const [name, fn] of Object.entries(fs)) {
    if (name.endsWith("Sync")) fs.promises[name.slice(0, -4)] = async (...args) => fn(...args);
  }
  const modules = {
    fs,
    "fs/promises": fs.promises,
    path,
    process,
    os,
    buffer: { Buffer },
    timers,
    "timers/promises": promised,
  };
  globalThis.__builtin = (name) => modules[name];
})();
