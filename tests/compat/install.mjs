// Serve a local release layout and run the actual installers in a disposable home.
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const windows = process.platform === "win32";
// install.sh selects the native Apple Silicon release even in a translated shell.
const translated =
  process.platform === "darwin" &&
  process.arch === "x64" &&
  spawnSync("/usr/sbin/sysctl", ["-n", "sysctl.proc_translated"], {
    encoding: "utf8",
  }).stdout?.trim() === "1";
const asset = {
  win32: "opentp.exe",
  linux: "opentp-linux",
  darwin: process.arch === "arm64" || translated ? "opentp-mac" : "opentp-mac-intel",
}[process.platform];
const binary = resolve((translated && process.argv[3]) || process.argv[2]);
const bytes = readFileSync(binary);
const digest = (data) => createHash("sha256").update(data).digest("hex");
const hash = digest(bytes);
const version = JSON.parse(readFileSync("package.json")).version;
const release = `/releases/download/v${version}/`;
const home = mkdtempSync(join(tmpdir(), "opentp installer "));
const dest = join(home, ".opentp", "bin", windows ? "opentp.exe" : "opentp");
const prev = join(home, "previous");
const env = Object.fromEntries(
  Object.entries(process.env).filter(
    ([k]) => !/^OPENTP_|^XDG_CONFIG_HOME$|^BASH_ENV$|^ENV$|^PATH$/i.test(k),
  ),
);
Object.assign(env, {
  HOME: home,
  SHELL: "/bin/bash",
  OPENTP_TEST_HOME: home,
  NO_PROXY: "127.0.0.1",
  PATH: windows ? `${prev};${process.env.PATH}` : process.env.PATH,
});
if (windows) {
  // The documented shadowed-command path skips registry and profile changes.
  mkdirSync(prev);
  writeFileSync(join(prev, "opentp.exe"), bytes);
}
const commands = windows
  ? [
      "powershell.exe",
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      [
        '$ErrorActionPreference="Stop"',
        "Set-Variable -Name HOME -Scope Global -Value $env:OPENTP_TEST_HOME -Force",
        'if ($HOME -ne $env:OPENTP_TEST_HOME) { throw "Home directory not isolated" }',
        'if ((Get-Command opentp).Source -ne (Join-Path $HOME "previous\\opentp.exe")) { throw "PATH not isolated" }',
        "& ./install/install.ps1",
      ].join("; "),
    ]
  : ["bash", "install/install.sh"];
let failure = "";
const requests = [];
const server = createServer((request, response) => {
  const url = request.url;
  requests.push(url);
  if (url === `/releases/latest/download/${asset}`) {
    response.writeHead(302, { Location: release + asset }).end();
  } else if (url === release + asset) {
    response.writeHead(200, { "Content-Length": bytes.length }).end(bytes);
  } else if (url === `${release}SHA256SUMS` && failure !== "missing") {
    const checksum = failure === "mismatch" ? "0".repeat(64) : hash;
    response.end(`${checksum}  ${failure === "entry" ? "another-asset" : asset}\n`);
  } else {
    response.writeHead(404).end();
  }
});
async function install(pin, mode = "") {
  failure = mode;
  requests.length = 0;
  const prefix = `http://127.0.0.1:${server.address().port}`;
  const proc = spawn(commands[0], commands.slice(1), {
    env: { ...env, OPENTP_DOWNLOAD_BASE: `${prefix}/releases/download/`, OPENTP_VERSION: pin },
    stdio: ["ignore", "pipe", "pipe"],
    timeout: 60000,
  });
  const lines = [];
  for (const stream of [proc.stdout, proc.stderr]) stream.on("data", (chunk) => lines.push(chunk));
  const status = await new Promise((resolve, reject) => {
    proc.once("error", reject);
    proc.once("close", (code, signal) => resolve(signal ?? code));
  });
  const log = Buffer.concat(lines).toString();
  assert.equal(status, mode ? 1 : 0, log);
  const expected = [release + asset, `${release}SHA256SUMS`];
  if (!pin || pin === "latest") expected.unshift(`/releases/latest/download/${asset}`);
  assert.deepEqual(requests, expected);
  const installed = digest(readFileSync(dest));
  if (mode) {
    assert.equal(installed, digest("previous install"));
    assert.match(log, /checksum|SHA256SUMS/i);
  } else {
    assert.equal(installed, hash);
    const result = execFileSync(dest, ["--version"], { env, encoding: "utf8" });
    assert.ok(result.startsWith(`opentp v${version} (spec `));
  }
}
try {
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  await install("");
  await install("latest");
  await install(version);
  await install(`v${version}`);
  writeFileSync(dest, "previous install");
  for (const mode of ["mismatch", "missing", "entry"]) await install(version, mode);
  console.log(asset, "installer verified with latest, pinned and invalid releases");
} finally {
  server.close();
  rmSync(home, { recursive: true, force: true });
}
