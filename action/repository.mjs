import { lstatSync, readFileSync, realpathSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { execute, requireThat } from "./runtime.mjs";

const validId = (id) =>
  typeof id === "string" && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(id) && !/^0+$/.test(id);
const history =
  "Check out the PR head with full history and a single local merge base. For a first plan, review an explicit validation-only run.";
export function within(workspace, path, directory = false) {
  if (typeof path !== "string" || !path || /[\\:\p{C}]/u.test(path)) return;
  let file = workspace;
  for (const part of path.split("/")) {
    if (part === "." && directory) continue;
    if (!part || part === ".." || part.toLowerCase() === ".git") return;
    if (
      process.platform === "win32" &&
      (/[ .]$/.test(part) || /^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(part))
    )
      return;
    file = join(file, part);
    const stat = lstatSync(file, { throwIfNoEntry: false });
    if (!stat || stat.isSymbolicLink()) return;
  }
  const stat = lstatSync(file);
  if (directory ? stat.isDirectory() : stat.isFile()) return file;
}

export function repository(env, root, { git, env: child }) {
  const workspace = realpathSync(env.GITHUB_WORKSPACE);
  const plan = within(workspace, root, true);
  requireThat(plan, "Use a plan directory inside the workspace without symlinks or traversal.");
  const prefix = relative(workspace, plan).split(sep).join("/");
  async function local(...args) {
    requireThat(git, "This check requires Git on the runner.");
    const { code, stdout } = await execute(
      git,
      ["--no-replace-objects", "--literal-pathspecs", "-c", "core.fsmonitor=false", ...args],
      { cwd: workspace, env: child, limit: 1024 * 1024, timeout: 15000 },
    );
    // Describe the failed operation without printing Git output or user paths.
    const action = args[0] === "rev-parse" ? args[1] : args[0];
    requireThat(code === 0, `Git ${action} failed. ${history}`);
    return stdout;
  }
  async function commit(sha) {
    requireThat(validId(sha), "Use a full, nonzero commit ID.");
    const id = (await local("rev-parse", "--verify", "--end-of-options", sha + "^{commit}")).trim();
    requireThat(id === sha, "The selected revision must identify a commit directly.");
    return sha;
  }
  return {
    workspace,
    plan,
    async base(mode, explicit) {
      requireThat(
        (await local("rev-parse", "--is-shallow-repository")).trim() === "false",
        "This checkout is shallow. Fetch the complete history before comparing.",
      );
      // Ask Git where the workspace is relative to the worktree root. Drive
      // letters, junctions and short names can alias absolute Windows paths.
      requireThat(
        (await local("rev-parse", "--is-inside-work-tree")).trim() === "true" &&
          /^(?:\r?\n)?$/.test(await local("rev-parse", "--show-prefix")),
        "Check out the repository at the workspace root.",
      );
      const head = (await local("rev-parse", "--verify", "HEAD")).trim();
      requireThat(validId(head), "The checkout has no valid HEAD commit.");
      let target;
      if (env.GITHUB_EVENT_NAME === "pull_request") {
        const pr = JSON.parse(readFileSync(env.GITHUB_EVENT_PATH, "utf8")).pull_request;
        requireThat(pr?.head?.sha === head, "Check out the exact pull request head before running OpenTP.");
        target = pr?.base?.sha;
      }
      if (mode === "compare") return commit(explicit);
      const base = await commit(target);
      const ids = (await local("merge-base", "--all", head, base)).trim().split(/\r?\n/);
      requireThat(ids.length === 1, history);
      return commit(ids[0]);
    },
    async checked(location) {
      try {
        const name = location?.file;
        if (!name || name.length > 220 || !Number.isSafeInteger(location.line) || location.line < 1) return;
        const path = prefix ? prefix + "/" + name : name;
        const file = within(workspace, path);
        if (!file || lstatSync(file).size > 8 * 1024 * 1024) return;
        if ((await local("ls-files", "--error-unmatch", "-z", "--", path)) !== path + "\0") return;
        const body = new TextDecoder("utf8", { fatal: true }).decode(readFileSync(file));
        const count = body.split(/\r\n?|\n/).length - Number(/[\r\n]$/.test(body));
        if (location.line > count) return;
        return { path, line: location.line };
      } catch {
        return;
      }
    },
  };
}
