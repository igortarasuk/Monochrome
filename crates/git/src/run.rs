use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mono_core::process::{Error as ProcessError, Program};

pub(crate) const LOCAL: Duration = Duration::from_secs(30);
pub(crate) const HOOKS: Duration = Duration::from_secs(300);
pub(crate) const NETWORK: Duration = Duration::from_secs(300);

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git not found on PATH")]
    NotFound,
    #[error("git binary {path:?} {reason}")]
    BadBinary { path: String, reason: &'static str },
    #[error("cannot run git {argv:?}: {source}")]
    Io {
        argv: Vec<String>,
        source: std::io::Error,
    },
    #[error("git {argv:?} timed out after {after:?}")]
    Timeout { argv: Vec<String>, after: Duration },
    #[error("git {argv:?} printed more than {limit} bytes")]
    OutputLimit { argv: Vec<String>, limit: usize },
    #[error("git {argv:?} exited with {code:?}: {stderr}")]
    Failed {
        argv: Vec<String>,
        code: Option<i32>,
        stderr: String,
    },
}

pub use mono_core::process::Output;

pub(crate) fn failure(out: &Output, argv: &[&str]) -> GitError {
    GitError::Failed {
        argv: argv.iter().map(|s| redact(s)).collect(),
        code: out.status.code(),
        stderr: redact(String::from_utf8_lossy(&out.stderr).trim()),
    }
}

#[derive(Clone, Debug)]
pub struct Git {
    pub binary: PathBuf,
    env: Vec<(OsString, Option<OsString>)>,
    cap: Option<Duration>,
}

impl Git {
    pub fn new(binary: PathBuf) -> Self {
        Self {
            binary,
            env: Vec::new(),
            cap: None,
        }
    }

    /// Git from the process `PATH`. The one read of the environment below the binaries, left for
    /// `mono-sync` and the tests (frozen in the architecture tests); a caller that has the boot
    /// `PATH` uses `locate_in`.
    #[allow(
        clippy::disallowed_methods,
        reason = "frozen: callers without a boot value"
    )]
    pub fn locate() -> Result<Self, GitError> {
        let path = std::env::var_os("PATH").ok_or(GitError::NotFound)?;
        Self::locate_in(&path)
    }

    pub fn locate_in(path: &std::ffi::OsStr) -> Result<Self, GitError> {
        mono_core::process::find_on_path(path, "git")
            .map(|p| Self::new(p.canonicalize().unwrap_or(p)))
            .ok_or(GitError::NotFound)
    }

    /// The configured binary, or git on `path` when none is configured.
    pub fn resolve(configured: &str, path: &std::ffi::OsStr) -> Result<Self, GitError> {
        if configured.is_empty() {
            return Self::locate_in(path);
        }
        let path = Path::new(configured);
        let bad = |reason| {
            tracing::warn!(path = configured, reason, "configured git binary refused");
            Err(GitError::BadBinary {
                path: configured.to_owned(),
                reason,
            })
        };
        if !path.is_absolute() {
            return bad("is not an absolute path");
        }
        if !path.is_file() {
            return bad("does not exist or is not a file");
        }
        if !mono_core::process::is_executable(path) {
            return bad("is not executable");
        }
        Ok(Self::new(path.to_owned()))
    }

    #[must_use]
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), Some(value.into())));
        self
    }

    #[must_use]
    pub fn without_env(mut self, key: impl Into<OsString>) -> Self {
        self.env.push((key.into(), None));
        self
    }

    #[must_use]
    pub fn with_timeout_cap(mut self, cap: Duration) -> Self {
        self.cap = Some(cap);
        self
    }

    pub(crate) fn run(
        &self,
        cwd: &Path,
        argv: &[&str],
        timeout: Duration,
    ) -> Result<Output, GitError> {
        let out = self.run_any(cwd, argv, timeout, None)?;
        if out.status.success() {
            return Ok(out);
        }
        Err(failure(&out, argv))
    }

    pub(crate) fn run_any(
        &self,
        cwd: &Path,
        argv: &[&str],
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, GitError> {
        self.program()
            .run_any(cwd, argv, timeout, limit)
            .map_err(from_process)
    }

    pub(crate) fn run_stdin(
        &self,
        cwd: &Path,
        argv: &[&str],
        input: &[u8],
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, GitError> {
        self.program()
            .run_stdin(cwd, argv, input, timeout, limit)
            .map_err(from_process)
    }

    fn program(&self) -> Program {
        let policy = git_environment(Program::new(self.binary.clone()));
        let own = self.env.iter().fold(policy, |p, (k, v)| match v {
            Some(v) => p.with_env(k, v),
            None => p.without_env(k),
        });
        match self.cap {
            Some(cap) => own.with_timeout_cap(cap),
            None => own,
        }
    }
}

#[cfg(feature = "test-support")]
impl Git {
    pub fn raw(&self, cwd: &Path, argv: &[&str], timeout: Duration) -> Result<Output, GitError> {
        self.run(cwd, argv, timeout)
    }

    pub fn raw_any(
        &self,
        cwd: &Path,
        argv: &[&str],
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, GitError> {
        self.run_any(cwd, argv, timeout, limit)
    }
}

/// For git and for the tools that run git underneath (gh, glab, claude, linters): no prompt,
/// the C locale, no repository inherited from the parent.
pub fn git_environment(program: Program) -> Program {
    let quiet = program
        .with_env("GIT_TERMINAL_PROMPT", "0")
        .with_env("LC_ALL", "C");
    INHERITED_REPO.iter().fold(quiet, |p, k| p.without_env(*k))
}

fn from_process(e: ProcessError) -> GitError {
    match e {
        ProcessError::Io { argv, source, .. } => GitError::Io { argv, source },
        ProcessError::Timeout { argv, after, .. } => GitError::Timeout { argv, after },
        ProcessError::OutputLimit { argv, limit, .. } => GitError::OutputLimit { argv, limit },
        ProcessError::Failed {
            argv, code, stderr, ..
        } => GitError::Failed { argv, code, stderr },
    }
}

const INHERITED_REPO: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

pub fn redact(s: &str) -> String {
    mono_core::redact::mask_urls(s)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn git() -> Git {
        Git::locate().expect("git on PATH")
    }

    #[test]
    fn locate_is_absolute() {
        assert!(git().binary.is_absolute());
    }

    #[test]
    fn resolve_empty_finds_git_on_path() {
        let dir = git().binary.parent().unwrap().to_owned();
        assert_eq!(
            Git::resolve("", dir.as_os_str()).unwrap().binary,
            git().binary
        );
        assert!(matches!(
            Git::resolve("", std::ffi::OsStr::new("")),
            Err(GitError::NotFound)
        ));
    }

    #[test]
    fn resolve_accepts_an_absolute_executable_and_runs_it() {
        let path = git().binary;
        let g = Git::resolve(path.to_str().unwrap(), std::ffi::OsStr::new("")).unwrap();
        assert_eq!(g.binary, path);
        g.run(Path::new("."), &["--version"], Duration::from_secs(5))
            .unwrap();
    }

    #[test]
    fn resolve_refuses_a_bad_binary_instead_of_falling_back() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("git");
        std::fs::write(&plain, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
        let cases = [
            ("git", "is not an absolute path"),
            ("./git", "is not an absolute path"),
            ("/nonexistent/git", "does not exist or is not a file"),
            (
                dir.path().to_str().unwrap(),
                "does not exist or is not a file",
            ),
            (plain.to_str().unwrap(), "is not executable"),
        ];
        for (configured, why) in cases {
            match Git::resolve(configured, std::ffi::OsStr::new("")) {
                Err(GitError::BadBinary { path, reason }) => {
                    assert_eq!((path.as_str(), reason), (configured, why));
                }
                other => panic!("{configured}: {other:?}"),
            }
        }
    }

    #[test]
    fn captures_stdout() {
        let o = git()
            .run(Path::new("."), &["--version"], Duration::from_secs(5))
            .unwrap();
        assert!(String::from_utf8_lossy(&o.stdout).starts_with("git version"));
    }

    #[test]
    fn run_any_returns_output_of_a_failed_run() {
        let dir = std::env::temp_dir();
        let o = git()
            .run_any(&dir, &["no-such-subcommand"], Duration::from_secs(5), None)
            .unwrap();
        assert!(!o.status.success());
        assert!(!o.stderr.is_empty());
    }

    #[test]
    fn run_any_keeps_stdout_of_a_non_zero_exit_that_run_refuses() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), "one\n").unwrap();
        std::fs::write(dir.path().join("b"), "two\n").unwrap();
        let argv = ["diff", "--no-index", "a", "b"];
        let o = git()
            .run_any(dir.path(), &argv, Duration::from_secs(5), None)
            .unwrap();
        assert_eq!(o.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&o.stdout).contains("+two"));
        let e = git().run(dir.path(), &argv, Duration::from_secs(5));
        assert!(matches!(e, Err(GitError::Failed { code: Some(1), .. })));
    }

    #[test]
    fn a_repository_named_by_the_parents_environment_is_forgotten() {
        let program = format!("{:?}", Git::new(PathBuf::from("/usr/bin/env")).program());
        for k in INHERITED_REPO {
            assert!(
                program.contains(&format!("({k:?}, None)")),
                "{k}: {program}"
            );
        }
    }

    #[test]
    fn git_runs_without_prompts_in_the_c_locale_unless_the_caller_overrides_it() {
        let env = |git: Git| {
            let o = git
                .run(Path::new("/"), &[], Duration::from_secs(5))
                .unwrap();
            String::from_utf8(o.stdout).unwrap()
        };
        let plain = env(Git::new(PathBuf::from("/usr/bin/env")));
        assert!(
            plain.lines().any(|l| l == "GIT_TERMINAL_PROMPT=0"),
            "{plain}"
        );
        assert!(plain.lines().any(|l| l == "LC_ALL=C"), "{plain}");
        let own = env(Git::new(PathBuf::from("/usr/bin/env")).with_env("LC_ALL", "C.UTF-8"));
        assert!(own.lines().any(|l| l == "LC_ALL=C.UTF-8"), "{own}");
    }

    #[test]
    fn failure_carries_argv_and_stderr() {
        let dir = std::env::temp_dir();
        let e = git()
            .run(&dir, &["no-such-subcommand"], Duration::from_secs(5))
            .unwrap_err();
        match e {
            GitError::Failed { argv, stderr, .. } => {
                assert_eq!(argv, ["no-such-subcommand"]);
                assert!(!stderr.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_timeout_cap_shortens_every_run() {
        let g = Git::new(PathBuf::from("/bin/sleep")).with_timeout_cap(Duration::from_millis(100));
        let t = Instant::now();
        let e = g
            .run(Path::new("."), &["5"], Duration::from_secs(60))
            .unwrap_err();
        assert!(
            matches!(e, GitError::Timeout { after, .. } if after == Duration::from_millis(100))
        );
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn urls_lose_their_credentials() {
        assert_eq!(
            redact("clone https://user:tok@example.com/r.git x"),
            "clone https://***@example.com/r.git x"
        );
        assert_eq!(redact("https://example.com/a@b"), "https://example.com/a@b");
        assert_eq!(redact("no url"), "no url");
    }

    #[test]
    fn errors_never_show_credentials() {
        let sh = Git::new(PathBuf::from("/bin/sh"));
        let script = "echo 'fatal: https://u:secret@example.com/x' >&2; exit 3";
        let e = sh
            .run(Path::new("."), &["-c", script], Duration::from_secs(5))
            .unwrap_err();
        let shown = format!("{e} {e:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("https://***@example.com"));
        let e = sh
            .run(
                Path::new("."),
                &["-c", "exit 4", "https://u:secret@h/"],
                Duration::from_secs(5),
            )
            .unwrap_err();
        assert!(!format!("{e:?}").contains("secret"));
    }

    #[test]
    fn a_process_failure_keeps_its_git_wording() {
        let e = Git::new(PathBuf::from("/bin/sleep"))
            .run(Path::new("."), &["5"], Duration::from_millis(50))
            .unwrap_err();
        assert_eq!(e.to_string(), "git [\"5\"] timed out after 50ms");
        let e = Git::new(PathBuf::from("/nonexistent/git"))
            .run(Path::new("."), &["status"], Duration::from_secs(5))
            .unwrap_err();
        assert!(
            e.to_string().starts_with("cannot run git [\"status\"]: "),
            "{e}"
        );
    }
}
