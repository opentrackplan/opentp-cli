//! Pinned Git plan checkouts. A private working directory keeps discovery out
//! of the caller repository. Cache keys include the URL but no URL is stored.
use super::files::{self, quoted};
use crate::diagnostics::Log;
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::LazyLock,
    time::{Duration, Instant},
};

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    Path {
        written: String,
        dir: PathBuf,
    },
    Git {
        written: String,
        url: String,
        #[serde(rename = "ref")]
        reference: String,
        sha: bool,
    },
}
pub fn redact(value: &str) -> String {
    static URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"([A-Za-z][A-Za-z0-9+.-]*://)[^/\s'"]*@"#).unwrap());
    static SCP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(^|[\s'"])[^\s/\\'"@:]+:[^\s/\\'"@]*@([^\s/\\'"@:]+:)"#).unwrap()
    });
    SCP.replace_all(&URL.replace_all(value, "$1***@"), "$1***@$2")
        .into_owned()
}
fn object_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit())
}
pub fn parse(value: &str, dir: &Path) -> Result<Source, String> {
    static SCHEME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*://").unwrap());
    static SCP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^/\\]+@[^:]+):(.*)$").unwrap());
    let shown = redact(value);
    if let Some(raw) = value.strip_prefix("git+") {
        let Some(prefix) = ["ssh://", "https://", "file://"]
            .into_iter()
            .find(|p| raw.starts_with(p))
        else {
            return Err(format!(
                "'{shown}' is not a supported git URL: use git+ssh://, git+https:// or git+file:// with #<tag or commit SHA>"
            ));
        };
        let (url, reference) = raw.split_once('#').unwrap_or((raw, ""));
        if url.len() <= prefix.len() {
            return Err(format!("'{shown}' has no repository after git+{prefix}"));
        }
        if reference.is_empty() {
            return Err(format!(
                "a git URL needs #<tag or commit SHA> at the end, e.g. {}#v1.0.0",
                shown.trim_end_matches('#')
            ));
        }
        if reference.starts_with('-')
            || reference
                .chars()
                .any(|c| c.is_whitespace() || c.is_ascii_control())
        {
            return Err(format!(
                "plan ref must be a tag or a commit SHA: '{}'",
                redact(reference)
            ));
        }
        let sha = reference.len() == 40 && object_id(reference);
        return Ok(Source::Git {
            written: value.into(),
            url: url.into(),
            reference: if sha {
                reference.to_ascii_lowercase()
            } else {
                reference.into()
            },
            sha,
        });
    }
    if SCHEME.is_match(value) || SCP.is_match(value) {
        let with_ref = |s: &str| {
            if s.contains('#') {
                s.to_owned()
            } else {
                format!("{s}#<tag or commit SHA>")
            }
        };
        let hint = if ["ssh://", "file://", "https://"]
            .iter()
            .any(|scheme| shown.to_ascii_lowercase().starts_with(scheme))
        {
            format!(", e.g. git+{}", with_ref(&shown))
        } else if !SCHEME.is_match(value)
            && let Some(c) = SCP.captures(&shown)
        {
            format!(
                ", e.g. git+ssh://{}",
                with_ref(&format!("{}/{}", &c[1], c[2].trim_start_matches('/')))
            )
        } else {
            String::new()
        };
        return Err(format!(
            "'{shown}' looks like a URL: write a git URL as git+ssh://, git+https:// or git+file:// with #<tag or commit SHA>{hint}"
        ));
    }
    Ok(Source::Path {
        written: value.into(),
        dir: files::absolute(&dir.join(value.replace('\\', "/"))),
    })
}
pub fn cache_dir(root: &Path, url: &str, reference: &str) -> PathBuf {
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("{url}#{reference}").as_bytes())
    );
    root.join("plans").join(&digest[..16])
}
pub fn cache_location(
    platform: &str,
    home: &Path,
    env: impl Fn(&str) -> Option<PathBuf>,
) -> PathBuf {
    let get = |key: &str| env(key).filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = get("OPENTP_CACHE_DIR") {
        return files::absolute(&dir);
    }
    match platform {
        "windows" => get("LOCALAPPDATA")
            .unwrap_or_else(|| home.join("AppData/Local"))
            .join("opentp/Cache"),
        "macos" => home.join("Library/Caches/opentp"),
        _ => get("XDG_CACHE_HOME")
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".cache"))
            .join("opentp"),
    }
}
pub fn cache_root() -> PathBuf {
    cache_location(
        env::consts::OS,
        &env::home_dir().unwrap_or_else(env::temp_dir),
        |k| env::var_os(k).map(PathBuf::from),
    )
}
const REPO_VARS: &[&str] = &[
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_QUARANTINE_PATH",
];
const TIMEOUT: Duration = Duration::from_secs(120);
const MISSING: &str = "git is needed for a git URL in plan:, but it was not found on PATH";

fn command(cwd: &Path) -> Result<Command, String> {
    let program = if cfg!(windows) { "git.exe" } else { "git" };
    let executable = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .map(|p| p.join(program))
        .find(|p| p.is_file())
        .ok_or(MISSING)?;
    let mut cmd = Command::new(executable);
    cmd.current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CEILING_DIRECTORIES", cwd.parent().unwrap_or(cwd));
    for name in REPO_VARS {
        cmd.env_remove(name);
    }
    cmd.args(["-c", "safe.bareRepository=explicit"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    Ok(cmd)
}
fn run(cwd: &Path, args: &[&str], what: &str) -> Result<String, String> {
    execute(command(cwd)?, args, what, TIMEOUT)
}
fn execute(
    mut cmd: Command,
    args: &[&str],
    what: &str,
    timeout: Duration,
) -> Result<String, String> {
    let io = |e: io::Error| format!("{what} failed: {}", redact(&e.to_string()));
    let mut stdout = tempfile::tempfile().map_err(io)?;
    let mut stderr = tempfile::tempfile().map_err(io)?;
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout.try_clone().map_err(io)?)
        .stderr(stderr.try_clone().map_err(io)?)
        .spawn()
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                MISSING.to_owned()
            } else {
                io(e)
            }
        })?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(io)? {
            let read = |file: &mut fs::File| -> Result<String, String> {
                file.rewind().map_err(io)?;
                let mut out = vec![];
                file.read_to_end(&mut out).map_err(io)?;
                Ok(String::from_utf8_lossy(&out).into_owned())
            };
            if status.success() {
                return read(&mut stdout);
            }
            let details = read(&mut stderr)?
                .lines()
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!("\n✗   {}", redact(s.trim_end())))
                .collect::<String>();
            let code = status
                .code()
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unknown".into());
            return Err(format!("{what} failed (git exit code {code}){details}"));
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{what} timed out after {} s", timeout.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn mkdir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| {
        format!(
            "cannot create the cache directory {} (set OPENTP_CACHE_DIR to another directory): {e}",
            path.display()
        )
    })
}
fn fetch(
    url: &str,
    reference: &str,
    sha: bool,
    root: &Path,
    log: Log,
    mut git: impl FnMut(&Path, &[&str], &str) -> Result<String, String>,
) -> Result<PathBuf, String> {
    let dir = cache_dir(root, url, reference);
    if dir.exists() {
        return Ok(dir);
    }
    let parent = dir.parent().unwrap();
    mkdir(parent)?;
    let temp = tempfile::Builder::new()
        .prefix("opentp-plan-")
        .tempdir()
        .map_err(|e| {
            format!(
                "cannot create a temporary directory in {}: {e}",
                env::temp_dir().display()
            )
        })?;
    let cwd = fs::canonicalize(temp.path()).map_err(|e| e.to_string())?;
    let shown = redact(url);
    let label = format!("{shown}#{reference}");
    let (object, commit) = if sha {
        (reference.to_owned(), None)
    } else {
        let tag = format!("refs/tags/{reference}");
        let peeled = format!("{tag}^{{}}");
        let listed = git(
            &cwd,
            &["ls-remote", "--tags", url, &tag, &peeled],
            &format!("git ls-remote {shown}"),
        )?;
        let mut object = None;
        let mut commit = None;
        for (id, name) in listed.lines().filter_map(|line| line.split_once('\t')) {
            let id = id.trim().to_ascii_lowercase();
            if !object_id(&id) {
                continue;
            }
            if name.trim() == tag {
                object = Some(id)
            } else if name.trim() == peeled {
                commit = Some(id)
            }
        }
        let object = object.ok_or_else(|| {
            format!("plan ref must be a tag or a commit SHA: '{reference}' is not a tag of {shown}")
        })?;
        (object.clone(), Some(commit.unwrap_or(object)))
    };
    log.info(format!(
        "Fetching the plan {shown} ref={} cache={}",
        serde_json::Value::from(reference),
        quoted(&dir)
    ));
    // Stage under the cache parent so atomic rename also works when the system
    // temp directory and the plan cache are on different filesystems.
    let staging = tempfile::Builder::new()
        .prefix(".opentp-")
        .tempdir_in(parent)
        .map_err(|e| format!("cannot stage the clone of {label}: {e}"))?;
    let repo = staging.path().join("plan");
    fs::create_dir(&repo).map_err(|e| e.to_string())?;
    let path = repo.to_str().ok_or("invalid cache directory")?;
    let init = if object.len() == 64 {
        vec!["-C", path, "init", "-q", "--object-format=sha256"]
    } else {
        vec!["-C", path, "init", "-q"]
    };
    git(&cwd, &init, "git init")?;
    git(
        &cwd,
        &["-C", path, "fetch", "-q", "--depth", "1", url, &object],
        &format!("git fetch {label}"),
    )?;
    let checkout = format!("git checkout {reference}");
    git(
        &cwd,
        &[
            "-C",
            path,
            "-c",
            "advice.detachedHead=false",
            "checkout",
            "-q",
            "FETCH_HEAD",
        ],
        &checkout,
    )?;
    let mut rev = |name: &str| {
        git(
            &cwd,
            &["-C", path, "rev-parse", "--verify", name],
            &format!("git rev-parse {name}"),
        )
        .map(|s| s.trim().to_ascii_lowercase())
    };
    let peeled = rev(&format!("{object}^{{commit}}"))?;
    let head = rev("HEAD")?;
    if let Some(commit) = commit
        && head != commit
    {
        return Err(format!(
            "{checkout} gave the commit {head}, not the commit of the tag ({commit})"
        ));
    }
    if head != peeled {
        let expected = if peeled == object {
            object
        } else {
            format!("the commit that the annotated tag {object} points to ({peeled})")
        };
        return Err(format!("{checkout} gave the commit {head}, not {expected}"));
    }
    if let Err(e) = fs::remove_file(repo.join(".git/FETCH_HEAD"))
        && e.kind() != io::ErrorKind::NotFound
    {
        return Err(e.to_string());
    }
    if let Err(e) = fs::rename(&repo, &dir)
        && !dir.exists()
    {
        return Err(format!(
            "cannot move the clone of {label} into {}: {e}",
            dir.display()
        ));
    }
    Ok(dir)
}
impl Source {
    pub fn directory(&self, log: Log) -> Result<PathBuf, String> {
        match self {
            Self::Git {
                url,
                reference,
                sha,
                ..
            } => fetch(url, reference, *sha, &cache_root(), log, run),
            Self::Path { dir, .. } if dir.is_dir() => Ok(dir.clone()),
            Self::Path { dir, .. } => Err(format!("directory not found: {}", dir.display())),
        }
    }
    /// Local inspection never runs Git or contacts the pin's remote. Cache
    /// entries are published by fetch only after verifying the detached HEAD.
    pub fn offline(&self) -> Result<PathBuf, String> {
        let Self::Git {
            url,
            reference,
            sha,
            ..
        } = self
        else {
            return self.directory(Log::default());
        };
        let dir = cache_dir(&cache_root(), url, reference);
        let head = if dir.is_symlink()
            || [".git", ".git/HEAD", ".git/objects"]
                .iter()
                .any(|name| dir.join(name).is_symlink())
            || !dir.join(".git/HEAD").is_file()
        {
            String::new()
        } else {
            fs::read_to_string(dir.join(".git/HEAD")).unwrap_or_default()
        };
        let head = head.trim();
        if !object_id(head)
            || (*sha && !reference.eq_ignore_ascii_case(head))
            || !dir.join(".git/objects").is_dir()
        {
            return Err("No verified local copy of this pin. Run 'opentp validate' in the application repository to populate its cache first.".into());
        }
        Ok(dir)
    }
    pub fn suffix(&self) -> String {
        match self {
            Self::Git { url, reference, .. } => format!(" ({}#{reference})", redact(url)),
            Self::Path { .. } => String::new(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    fn log() -> Log {
        Log::new("error", false).unwrap()
    }
    #[test]
    fn environment() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path();
        let source = parse(".", cwd).unwrap();
        assert_eq!(source.directory(log()).unwrap(), cwd);
        assert!(
            parse("missing", cwd)
                .unwrap()
                .directory(log())
                .unwrap_err()
                .contains("directory not found")
        );
        let choose = |platform: &str, environment: &[(&str, PathBuf)]| {
            cache_location(platform, cwd, |k| {
                environment
                    .iter()
                    .find(|(name, _)| *name == k)
                    .map(|p| p.1.clone())
            })
        };
        let custom = cwd.join("custom");
        assert_eq!(
            choose("linux", &[("OPENTP_CACHE_DIR", custom.clone())]),
            custom
        );
        assert_eq!(choose("linux", &[]), cwd.join(".cache/opentp"));
        assert_eq!(
            choose("linux", &[("XDG_CACHE_HOME", custom.clone())]),
            custom.join("opentp")
        );
        assert_eq!(
            choose("linux", &[("XDG_CACHE_HOME", "relative".into())]),
            cwd.join(".cache/opentp")
        );
        assert_eq!(choose("macos", &[]), cwd.join("Library/Caches/opentp"));
        assert_eq!(
            choose("windows", &[]),
            cwd.join("AppData/Local/opentp/Cache")
        );
        assert_eq!(
            choose("windows", &[("LOCALAPPDATA", custom.clone())]),
            custom.join("opentp/Cache")
        );
        let cmd = command(cwd).unwrap();
        assert_eq!(cmd.get_current_dir(), Some(cwd));
        assert!(Path::new(cmd.get_program()).is_absolute());
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["-c", "safe.bareRepository=explicit"]
        );
        let env = cmd.get_envs().collect::<std::collections::HashMap<_, _>>();
        assert_eq!(
            env[OsStr::new("GIT_TERMINAL_PROMPT")],
            Some(OsStr::new("0"))
        );
        assert_eq!(
            env[OsStr::new("GIT_CEILING_DIRECTORIES")],
            cwd.parent().map(Path::as_os_str)
        );
        for key in REPO_VARS {
            assert_eq!(env[OsStr::new(key)], None)
        }
        let missing = Command::new(cwd.join("missing-git"));
        assert_eq!(
            execute(missing, &[], "lookup", TIMEOUT).unwrap_err(),
            MISSING
        );
        assert_eq!(
            execute(
                command(cwd).unwrap(),
                &["--version"],
                "probe",
                Duration::ZERO
            )
            .unwrap_err(),
            "probe timed out after 0 s"
        );
    }
    #[test]
    fn fetch_protocol() {
        for (sha, annotated, len) in [
            (false, false, 40),
            (false, true, 40),
            (false, true, 64),
            (true, false, 40),
            (true, true, 40),
        ] {
            let cache = tempfile::tempdir().unwrap();
            let url = "https://user:test_token@example.org/plan";
            let object = "a".repeat(len);
            let commit = if annotated {
                "b".repeat(len)
            } else {
                object.clone()
            };
            let reference = if sha { object.as_str() } else { "v1.0" };
            let mut steps = vec![];
            let mut work = PathBuf::new();
            let dir=fetch(url,reference,sha,cache.path(),log(),|cwd,args,what|{
                if work.as_os_str().is_empty(){work=cwd.into()}
                assert_eq!(work,cwd);
                assert!(cwd.is_dir()&&!cwd.starts_with(cache.path()));
                assert!(cwd.file_name().unwrap().to_string_lossy().starts_with("opentp-plan-"));
                assert!(!what.contains("test_token"));
                let name=if args[0]=="ls-remote"{"ls-remote"}else if args.contains(&"checkout"){"checkout"}else{args[2]};
                assert_eq!(args.contains(&url),matches!(name,"ls-remote"|"fetch"));
                steps.push(name.to_owned());
                match name{
                    "ls-remote"=>Ok(format!("{}\trefs/heads/v1.0\n{object}\trefs/tags/v1.0\n{commit}\trefs/tags/v1.0^{{}}\n","c".repeat(len))),
                    "init"=>{
                        let dir=Path::new(args[1]);
                        assert!(dir.parent().unwrap().starts_with(cache.path().join("plans")));
                        fs::create_dir(dir.join(".git")).unwrap();
                        Ok(String::new())
                    }
                    "fetch"=>{
                        assert_eq!(&args[3..],["-q","--depth","1",url,&object]);
                        fs::write(Path::new(args[1]).join(".git/FETCH_HEAD"),url).unwrap();
                        Ok(String::new())
                    }
                    "checkout"=>{assert_eq!(args.last(),Some(&"FETCH_HEAD"));Ok(String::new())}
                    "rev-parse"=>{assert!(args[4]=="HEAD"||args[4]==format!("{object}^{{commit}}"));Ok(commit.clone())}
                    _=>panic!()
                }
            }).unwrap();
            assert!(!work.exists());
            if !sha {
                assert_eq!(steps.remove(0), "ls-remote")
            }
            assert_eq!(
                steps,
                ["init", "fetch", "checkout", "rev-parse", "rev-parse"]
            );
            assert!(!dir.join(".git/FETCH_HEAD").exists());
            assert_eq!(
                fetch(url, reference, sha, cache.path(), log(), |_, _, _| panic!(
                    "contacted a cached source"
                ))
                .unwrap(),
                dir
            );
        }
    }
    #[test]
    fn reject_partial_checkout() {
        let cache = tempfile::tempdir().unwrap();
        let root = cache.path();
        let url = "https://user:test_token@example.org/plan";
        let sha = "a".repeat(40);
        for (reference, is_sha) in [("tag", false), (&sha, true)] {
            let err = fetch(url, reference, is_sha, root, log(), |_, args, _| {
                if args[0] == "ls-remote" {
                    Ok(format!("{sha}\trefs/tags/tag\n"))
                } else if args.last() == Some(&"HEAD") {
                    Ok("b".repeat(40))
                } else {
                    Ok(sha.clone())
                }
            })
            .unwrap_err();
            assert!(err.contains("gave the commit") && err.contains(&sha));
            assert_eq!(fs::read_dir(root.join("plans")).unwrap().count(), 0);
            let err = fetch(url, reference, is_sha, root, log(), |_, args, what| {
                if args.contains(&"init") {
                    return Ok(String::new());
                }
                Err(format!(
                    "{what} failed\n{}",
                    redact(&format!("fatal: cannot reach '{url}'"))
                ))
            })
            .unwrap_err();
            assert!(err.contains("fatal: cannot reach") && !err.contains("test_token"));
            assert_eq!(fs::read_dir(root.join("plans")).unwrap().count(), 0);
        }
        let err = fetch(url, "branch", false, root, log(), |_, _, _| {
            Ok(format!("{sha}\trefs/heads/branch"))
        })
        .unwrap_err();
        assert!(err.contains("is not a tag"));
        let blocked = root.join("blocked");
        fs::write(&blocked, "x").unwrap();
        assert!(
            fetch(url, &sha, true, &blocked, log(), |_, _, _| panic!())
                .unwrap_err()
                .contains("OPENTP_CACHE_DIR")
        );
        let dest = cache_dir(root, url, &sha);
        assert_eq!(
            fetch(url, &sha, true, root, log(), |_, args, _| {
                if args.last() == Some(&"HEAD") {
                    fs::create_dir(&dest).unwrap();
                    fs::write(dest.join("winner"), "done").unwrap();
                }
                Ok(sha.clone())
            })
            .unwrap(),
            dest
        );
        assert!(dest.join("winner").is_file())
    }
    #[test]
    fn local_git() {
        let original = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let repo = original.path();
        let git = |args: &[&str]| {
            let mut cmd = command(repo).unwrap();
            cmd.args([
                "-c",
                "user.name=OpenTP tests",
                "-c",
                "user.email=test@example.org",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "tag.gpgsign=false",
            ]);
            execute(cmd, args, "fixture", TIMEOUT)
                .unwrap()
                .trim()
                .to_owned()
        };
        git(&["init", "-q"]);
        fs::write(repo.join("opentp.yaml"), "opentp: 2026-09\n").unwrap();
        git(&["add", "opentp.yaml"]);
        git(&["commit", "-qm", "fixture"]);
        git(&["tag", "-a", "local", "-m", "fixture"]);
        let commit = git(&["rev-parse", "HEAD"]);
        let object = git(&["rev-parse", "refs/tags/local"]);
        let url = format!(
            "file://{}{}",
            if cfg!(windows) { "/" } else { "" },
            files::slash(repo)
        );
        let cache = cache.path();
        run(cache, &["init", "--bare", "-q"], "cache fixture").unwrap();
        for (reference, sha) in [
            ("local", false),
            (commit.as_str(), true),
            (object.as_str(), true),
        ] {
            let dir = fetch(&url, reference, sha, cache, log(), run).unwrap();
            assert_eq!(
                run(&dir, &["rev-parse", "HEAD"], "HEAD").unwrap().trim(),
                commit
            );
            assert!(run(&dir, &["remote"], "remote").unwrap().trim().is_empty());
            assert!(dir.join("opentp.yaml").is_file());
            let mut pending = vec![dir.join(".git")];
            while let Some(file) = pending.pop() {
                if file.is_dir() {
                    pending.extend(fs::read_dir(file).unwrap().map(|f| f.unwrap().path()))
                } else {
                    let bytes = fs::read(&file).unwrap();
                    let text = String::from_utf8_lossy(&bytes);
                    assert!(
                        !text.contains(&url) && !text.contains(repo.to_str().unwrap()),
                        "{file:?}"
                    );
                }
            }
        }
        let err = fetch(&url, &"0".repeat(40), true, cache, log(), run).unwrap_err();
        assert!(err.contains("git fetch") && err.contains("git exit code"));
    }
}
