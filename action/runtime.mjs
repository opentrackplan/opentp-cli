// Acquisition and process isolation. No workflow inputs for download mirrors,
// executables or arbitrary arguments.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, lstatSync, writeFileSync } from "node:fs";
import { delimiter, join, win32 } from "node:path";
import { platform, arch } from "node:process";

export class Failure extends Error {}
export function requireThat(condition, message) {
  if (!condition) throw new Failure(message);
}
export function asset(os = platform, cpu = arch) {
  const name = new Map([
    ["linux-x64", "opentp-linux"],
    ["darwin-x64", "opentp-mac-intel"],
    ["darwin-arm64", "opentp-mac"],
    ["win32-x64", "opentp.exe"],
  ]).get(os + "-" + cpu);
  requireThat(name, "Use a supported Linux, macOS or Windows runner.");
  return name;
}
export function exact(version) {
  requireThat(/^v?0\.17\.(?:0|[1-9]\d{0,7})$/.test(version), "Pin an exact supported OpenTP 0.17.x release.");
  return version.replace(/^v/, "");
}
export function digest(manifest, name) {
  const lines = manifest
    .toString("utf8")
    .replace(/\r?\n$/, "")
    .split(/\r?\n/);
  const seen = new Map();
  for (const line of lines) {
    const row = /^([0-9a-f]{64}) [ *](opentp(?:-linux|-mac|-mac-intel|\.exe))$/.exec(line);
    requireThat(row && !seen.has(row[2]), "Invalid or duplicate release checksum.");
    seen.set(row[2], row[1]);
  }
  requireThat(seen.has(name), "The release checksum is missing.");
  return seen.get(name);
}
async function download(version, name, limit, request) {
  let url = new URL(`https://github.com/opentrackplan/opentp-cli/releases/download/v${version}/${name}`);
  const signal = AbortSignal.timeout(60000);
  for (let n = 0; n < 4; n++) {
    const response = await request(url, { redirect: "manual", signal, credentials: "omit" });
    if ([301, 302, 303, 307, 308].includes(response.status)) {
      await response.body?.cancel();
      const next = new URL(response.headers.get("location") ?? "", url);
      requireThat(
        next.protocol === "https:" &&
          !next.port &&
          !next.username &&
          !next.password &&
          ["release-assets.githubusercontent.com", "objects.githubusercontent.com"].includes(next.hostname),
        "The release redirected outside the allowed asset hosts.",
      );
      url = next;
      continue;
    }
    requireThat(response.status === 200 && response.body, "Could not fetch the pinned OpenTP release.");
    const parts = [];
    let size = 0;
    for await (const part of response.body) {
      size += part.byteLength;
      requireThat(size <= limit, "Release download exceeded the size limit.");
      parts.push(part);
    }
    requireThat(size > 0, "The release asset is empty.");
    return Buffer.concat(parts);
  }
  throw new Failure("Too many release redirects.");
}

export async function acquire(version, directory, request = fetch) {
  const name = asset();
  version = exact(version);
  const expected = digest(await download(version, "SHA256SUMS", 16 * 1024, request), name);
  const bytes = await download(version, name, 64 * 1024 * 1024, request);
  requireThat(
    createHash("sha256").update(bytes).digest("hex") === expected,
    "OpenTP release checksum mismatch.",
  );
  const exe = join(directory, platform === "win32" ? "opentp.exe" : "opentp");
  writeFileSync(exe, bytes, { flag: "wx", mode: 0o700 });
  requireThat(lstatSync(exe).isFile(), "Invalid OpenTP executable.");
  return exe;
}
export function environment(home) {
  const windows = platform === "win32";
  const system = process.env.SystemRoot ?? "C:\\Windows";
  const gitDirs = windows
    ? [
        win32.join(process.env.ProgramFiles ?? "C:\\Program Files", "Git", "cmd"),
        win32.join(system, "System32"),
      ]
    : ["/usr/bin", "/bin", "/usr/local/bin", "/opt/homebrew/bin"];
  const git = gitDirs.map((d) => join(d, windows ? "git.exe" : "git")).find((p) => existsSync(p));
  const env = {
    PATH: gitDirs.join(delimiter),
    LANG: "C.UTF-8",
    HOME: home,
    USERPROFILE: home,
    TMPDIR: home,
    TEMP: home,
    TMP: home,
    XDG_CACHE_HOME: home,
    XDG_CONFIG_HOME: home,
    OPENTP_CACHE_DIR: join(home, "cache"),
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_OPTIONAL_LOCKS: "0",
    GIT_TERMINAL_PROMPT: "0",
    GIT_ALLOW_PROTOCOL: "",
    GIT_NO_LAZY_FETCH: "1",
  };
  if (windows) Object.assign(env, { SystemRoot: system, WINDIR: system, LOCALAPPDATA: home, APPDATA: home });
  return { env, git };
}

export function execute(file, args, { cwd, env, limit = 32 * 1024 * 1024, timeout = 90000 }) {
  return new Promise((ok, fail) => {
    const child = spawn(file, args, {
      cwd,
      env,
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
      shell: false,
    });
    let failure;
    function stop(why) {
      failure ??= new Failure(why);
      child.kill("SIGKILL");
    }
    const timer = setTimeout(() => stop("OpenTP operation timed out."), timeout);
    const output = [];
    let stdout = 0,
      stderr = 0;
    child.stdout.on("data", (chunk) => {
      stdout += chunk.length;
      if (stdout > limit) stop("OpenTP report exceeds the size limit.");
      else output.push(chunk);
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk.length;
      if (stderr > 2 * 1024 * 1024) stop("Diagnostic output exceeds the size limit.");
    });
    child.on("error", () => {
      failure = new Failure("Could not start a required tool.");
    });
    child.once("close", (code) => {
      clearTimeout(timer);
      if (failure || code === null) {
        fail(failure ?? new Failure("A required tool was interrupted."));
        return;
      }
      try {
        ok({ code, stdout: new TextDecoder("utf8", { fatal: true }).decode(Buffer.concat(output)) });
      } catch {
        fail(new Failure("Unexpected output encoding."));
      }
    });
  });
}
