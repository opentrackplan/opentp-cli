// Exercise the published recipes with a simulated source archive, a fresh
// project and two independent host destinations. Never launch an agent.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";

const binary = resolve(process.argv[2]);
const windows = process.platform === "win32";
const temp = mkdtempSync(join(tmpdir(), "opentp agent recipes "));
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^OPENTP_/i.test(k)));
env.HOME = env.USERPROFILE = temp;
env.OPENTP_CACHE_DIR = join(temp, "empty cache");
const name = "opentp-tracking-plan";
const docs = readFileSync("docs/agents.md", "utf8").replaceAll("\r\n", "\n");
const fences = (language) =>
  [...docs.matchAll(new RegExp("```" + language + "\\n([\\s\\S]*?)\\n```", "g"))].map((m) => m[1]);
const files = (path) =>
  Object.fromEntries(
    readdirSync(path, { recursive: true, withFileTypes: true })
      .filter((e) => e.isFile())
      .map((e) => {
        const f = join(e.parentPath, e.name);
        return [f.slice(path.length + 1).replaceAll("\\", "/"), readFileSync(f, "utf8")];
      })
      .sort(([a], [b]) => a.localeCompare(b)),
  );
function command(cwd, executable, args, expected = 0, input = "", context = env) {
  const result = spawnSync(executable, args, {
    cwd,
    env: context,
    encoding: "utf8",
    timeout: 30000,
    input,
  });
  if (result.error) throw result.error;
  const message = (result.stdout + result.stderr).slice(0, 2000);
  if (expected === false) assert.ok(result.status > 0, message);
  else assert.equal(result.status, expected, message);
  return result.stdout;
}

try {
  const version = command(temp, binary, ["--version"]).match(/\bv(\d+\.\d+\.\d+)/)[1];
  const source = join(temp, "opentp-cli-" + version, "skills", name);
  cpSync(join("skills", name), source, { recursive: true });
  const skill = files(source);
  const main = skill["SKILL.md"];
  assert.match(main, /^---\nname: opentp-tracking-plan\ndescription: [^\n]+\n---\n/);
  assert.ok(main.includes(version.split(".").slice(0, 2).join(".") + ".x"));
  assert.equal(Object.keys(skill).length, 4);
  for (const [path, text] of Object.entries(skill)) {
    if (path !== "SKILL.md") assert.ok(main.includes("(" + path + ")"));
    assert.ok(!text.includes("/Users/"));
    assert.ok(!text.includes("\r"));
  }

  for (const host of [".agents", ".claude"]) {
    const project = join(temp, "nested project " + host, "client");
    mkdirSync(project, { recursive: true });
    const archive = join(project, "..", "opentp-cli-" + version);
    cpSync(join(temp, "opentp-cli-" + version), archive, { recursive: true });
    const [install, remove] = fences(windows ? "powershell" : "sh");
    const recipe = (text, status) =>
      command(
        project,
        windows ? "pwsh" : "sh",
        [
          ...(windows ? ["-NoProfile", "-NonInteractive", "-Command"] : ["-c"]),
          text.replaceAll(".agents", host),
        ],
        status,
      );
    const dest = join(project, host, "skills", name);
    const sentinel = join(project, host, "skills", "keep", "SKILL.md");
    mkdirSync(join(sentinel, ".."), { recursive: true });
    writeFileSync(sentinel, "other");
    const before = files(project);
    recipe(install, 0);
    assert.deepEqual(files(dest), skill);
    writeFileSync(join(dest, "SKILL.md"), "local changes");
    const modified = files(dest);
    recipe(install, false);
    assert.deepEqual(files(dest), modified);
    recipe(remove, 0);
    assert.deepEqual(files(project), before);
    const backup = join(project, "..", "opentp-skill-backup");
    assert.deepEqual(files(backup), modified);
    recipe(install, 0);
    assert.deepEqual(files(dest), skill);
    recipe(remove, false);
    assert.deepEqual(files(dest), skill);
    assert.deepEqual(files(backup), modified);
    rmSync(backup, { recursive: true });
    recipe(remove, 0);
    assert.deepEqual(files(project), before);
  }

  const demo = join(temp, "demo");
  mkdirSync(demo);
  const [batch] = fences("yaml");
  writeFileSync(join(demo, "batch.yaml"), batch + "\n");
  const [, , start, preview, apply, negative] = fences("sh");
  const execute = (line, status = 0, vars = {}) => {
    if (!windows) {
      return command(demo, "sh", ["-ec", line], status, "", {
        ...env,
        ...vars,
        PATH: demo + delimiter + env.PATH,
      });
    }
    const match = line.match(/^(?:printf '%s\\n' '([^']+)' \| )?opentp (.*)$/);
    assert.ok(match, line);
    return command(
      demo,
      binary,
      match[2].split(" ").map((x) => (x === '"$preview_id"' ? vars.preview_id : x)),
      status,
      match[1] ?? "",
    );
  };
  if (!windows) copyFileSync(binary, join(demo, "opentp"));
  const [init, validate] = start.split("\n");
  execute(init);
  assert.equal(JSON.parse(execute(validate)).events, 0);
  const proposal = JSON.parse(execute(preview));
  assert.equal(proposal.events[0].file, "events/auth/logout.yaml");
  assert.ok(!existsSync(join(demo, "tracking", proposal.events[0].file)));
  const [write, verify, positive] = apply.split("\n");
  const report = JSON.parse(execute(write, 0, { preview_id: proposal.previewId }));
  assert.deepEqual(report.writtenFiles, [proposal.events[0].file]);
  assert.equal(JSON.parse(execute(verify)).events, 1);
  execute(positive);
  execute(negative, 1);
  console.log("Project skill install, upgrade, removal, conflict and first-event recipes passed");
} finally {
  rmSync(temp, { recursive: true, force: true });
}
