use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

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

#[derive(Debug)]
pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    pub(crate) fn failure(&self, argv: &[&str]) -> GitError {
        GitError::Failed {
            argv: argv.iter().map(|s| redact(s)).collect(),
            code: self.status.code(),
            stderr: redact(String::from_utf8_lossy(&self.stderr).trim()),
        }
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

    #[allow(clippy::disallowed_methods, reason = "boot-time read")]
    pub fn locate() -> Result<Self, GitError> {
        let path = std::env::var_os("PATH").ok_or(GitError::NotFound)?;
        std::env::split_paths(&path)
            .map(|d| d.join("git"))
            .find(|p| is_executable(p))
            .map(|p| Self::new(p.canonicalize().unwrap_or(p)))
            .ok_or(GitError::NotFound)
    }

    pub fn resolve(configured: &str) -> Result<Self, GitError> {
        if configured.is_empty() {
            return Self::locate();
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
        if !is_executable(path) {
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

    pub fn run(&self, cwd: &Path, argv: &[&str], timeout: Duration) -> Result<Output, GitError> {
        let out = self.run_any(cwd, argv, timeout, None)?;
        if out.status.success() {
            return Ok(out);
        }
        Err(out.failure(argv))
    }

    pub fn run_any(
        &self,
        cwd: &Path,
        argv: &[&str],
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, GitError> {
        self.exec(cwd, argv, None, timeout, limit)
    }

    pub fn run_stdin(
        &self,
        cwd: &Path,
        argv: &[&str],
        input: &[u8],
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, GitError> {
        self.exec(cwd, argv, Some(input), timeout, limit)
    }

    fn exec(
        &self,
        cwd: &Path,
        argv: &[&str],
        input: Option<&[u8]>,
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, GitError> {
        let timeout = self.cap.map_or(timeout, |c| c.min(timeout));
        let names = || argv.iter().map(|s| redact(s)).collect::<Vec<_>>();
        let io = |source| GitError::Io {
            argv: names(),
            source,
        };
        let mut cmd = Command::new(&self.binary);
        cmd.args(argv)
            .current_dir(cwd)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C");
        forget_inherited_repo(&mut cmd);
        for (k, v) in &self.env {
            match v {
                Some(v) => cmd.env(k, v),
                None => cmd.env_remove(k),
            };
        }
        let mut child = cmd.spawn().map_err(io)?;
        let pgid = Pid::from_raw(child.id().cast_signed());
        if let (Some(bytes), Some(mut pipe)) = (input, child.stdin.take()) {
            let bytes = bytes.to_vec();
            std::thread::spawn(move || {
                let _ = std::io::Write::write_all(&mut pipe, &bytes);
            });
        }
        let (done_tx, done_rx) = mpsc::channel();
        let over = Arc::new(AtomicBool::new(false));
        let out = Pipe::spawn(child.stdout.take(), done_tx.clone(), limit, over.clone());
        let err = Pipe::spawn(child.stderr.take(), done_tx, limit, over.clone());
        let live = usize::from(out.live) + usize::from(err.live);

        let start = Instant::now();
        let mut nap = Duration::from_micros(100);
        let status = loop {
            if over.load(Ordering::SeqCst) {
                stop_group(&mut child, pgid);
                drain(&done_rx, live, PIPE_GRACE);
                return Err(GitError::OutputLimit {
                    argv: names(),
                    limit: limit.unwrap_or_default(),
                });
            }
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() >= timeout => {
                    stop_group(&mut child, pgid);
                    drain(&done_rx, live, PIPE_GRACE);
                    return Err(GitError::Timeout {
                        argv: names(),
                        after: timeout,
                    });
                }
                Ok(None) => {
                    std::thread::sleep(nap);
                    nap = (nap * 2).min(Duration::from_millis(5));
                }
                Err(e) => {
                    stop_group(&mut child, pgid);
                    return Err(io(e));
                }
            }
        };
        let grace = timeout.saturating_sub(start.elapsed()).min(PIPE_GRACE);
        if drain(&done_rx, live, grace) < live {
            kill_group(pgid);
            drain(&done_rx, live, PIPE_GRACE);
        }
        if over.load(Ordering::SeqCst) {
            return Err(GitError::OutputLimit {
                argv: names(),
                limit: limit.unwrap_or_default(),
            });
        }
        let stdout = out.take();
        let stderr = err.take();
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    }
}

pub fn spawn_detached(
    binary: &Path,
    args: &[String],
) -> std::io::Result<std::thread::JoinHandle<Option<ExitStatus>>> {
    if !binary.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} is not an absolute path", binary.display()),
        ));
    }
    let child = Command::new(binary)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    reap_in_thread(
        child,
        binary.display().to_string(),
        std::thread::Builder::new().name("detached-reaper".into()),
    )
}

fn reap_in_thread(
    mut child: std::process::Child,
    name: String,
    builder: std::thread::Builder,
) -> std::io::Result<std::thread::JoinHandle<Option<ExitStatus>>> {
    let (tx, rx) = mpsc::channel::<std::process::Child>();
    let spawned = builder.spawn(move || {
        let mut child = rx.recv().ok()?;
        match child.wait() {
            Ok(status) => {
                tracing::debug!(program = %name, %status, "detached child exited");
                Some(status)
            }
            Err(e) => {
                tracing::debug!(program = %name, error = %e, "waiting for a detached child failed");
                None
            }
        }
    });
    match spawned {
        Ok(handle) => {
            if let Err(mpsc::SendError(back)) = tx.send(child) {
                child = back;
                let _ = child.kill();
                let _ = child.wait();
            }
            Ok(handle)
        }
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

const PIPE_GRACE: Duration = Duration::from_millis(200);
const TERM_GRACE: Duration = Duration::from_millis(500);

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

fn forget_inherited_repo(cmd: &mut Command) {
    for k in INHERITED_REPO {
        cmd.env_remove(k);
    }
}

fn drain(rx: &mpsc::Receiver<()>, live: usize, grace: Duration) -> usize {
    let end = Instant::now() + grace;
    let mut got = 0;
    while got < live {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(()) => got += 1,
            Err(_) => break,
        }
    }
    got
}

struct Pipe {
    buf: Arc<Mutex<Vec<u8>>>,
    live: bool,
}

impl Pipe {
    fn spawn<R: Read + Send + 'static>(
        r: Option<R>,
        done: mpsc::Sender<()>,
        limit: Option<usize>,
        over: Arc<AtomicBool>,
    ) -> Self {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let Some(mut r) = r else {
            return Self { buf, live: false };
        };
        let shared = buf.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            while let Ok(n) = r.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut held = shared.lock().unwrap_or_else(PoisonError::into_inner);
                if limit.is_some_and(|max| held.len() + n > max) {
                    over.store(true, Ordering::SeqCst);
                    break;
                }
                held.extend_from_slice(&chunk[..n]);
            }
            let _ = done.send(());
        });
        Self { buf, live: true }
    }

    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.buf.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn kill_group(pgid: Pid) {
    let _ = killpg(pgid, Signal::SIGKILL);
}

fn stop_group(child: &mut std::process::Child, pgid: Pid) {
    let _ = killpg(pgid, Signal::SIGTERM);
    let end = Instant::now() + TERM_GRACE;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) if Instant::now() >= end => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    kill_group(pgid);
    let _ = child.wait();
}

pub fn redact(s: &str) -> String {
    mono_core::redact::mask_urls(s)
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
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
        assert_eq!(Git::resolve("").unwrap().binary, git().binary);
    }

    #[test]
    fn resolve_accepts_an_absolute_executable_and_runs_it() {
        let path = git().binary;
        let g = Git::resolve(path.to_str().unwrap()).unwrap();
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
            match Git::resolve(configured) {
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
        let mut cmd = Command::new("/usr/bin/env");
        forget_inherited_repo(&mut cmd);
        for k in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            assert!(cmd.get_envs().any(|(n, v)| n == k && v.is_none()), "{k}");
        }
    }

    #[test]
    fn a_removed_variable_never_reaches_the_child_whoever_set_it() {
        let dir = tempfile::tempdir().unwrap();
        let o = Git::new(PathBuf::from("/usr/bin/env"))
            .with_env("MONO_KEPT", "1")
            .with_env("MONO_DROPPED", "1")
            .without_env("MONO_DROPPED")
            .without_env("HOME")
            .run_any(dir.path(), &[], Duration::from_secs(5), None)
            .unwrap();
        let got = String::from_utf8_lossy(&o.stdout);
        assert!(got.lines().any(|l| l == "MONO_KEPT=1"), "{got}");
        assert!(!got.contains("MONO_DROPPED"), "{got}");
        assert!(!got.lines().any(|l| l.starts_with("HOME=")), "{got}");
    }

    #[test]
    fn a_child_printing_past_the_limit_is_killed_with_a_limit_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big"), vec![b'x'; 200_000]).unwrap();
        let argv = ["diff", "--no-index", "big", "/dev/null"];
        let started = Instant::now();
        let e = git()
            .run_any(dir.path(), &argv, Duration::from_secs(20), Some(1000))
            .unwrap_err();
        assert!(matches!(e, GitError::OutputLimit { limit: 1000, .. }));
        assert!(started.elapsed() < Duration::from_secs(10));
        let ok = git().run_any(dir.path(), &argv, Duration::from_secs(20), Some(1 << 20));
        assert!(ok.is_ok());
    }

    #[test]
    fn run_stdin_feeds_input_and_closes_it() {
        let cat = Git::new("/bin/cat".into());
        let big = vec![b'x'; 1 << 20];
        let out = cat
            .run_stdin(Path::new("/"), &[], &big, Duration::from_secs(10), None)
            .unwrap();
        assert_eq!(out.stdout, big);
        let e = cat.run_stdin(
            Path::new("/"),
            &[],
            &big,
            Duration::from_secs(10),
            Some(1000),
        );
        assert!(matches!(e, Err(GitError::OutputLimit { .. })));
        let sleep = Git::new("/bin/sleep".into());
        let e = sleep.run_stdin(
            Path::new("/"),
            &["5"],
            b"x",
            Duration::from_millis(100),
            None,
        );
        assert!(matches!(e, Err(GitError::Timeout { .. })));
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
    fn timeout_kills_child() {
        let g = Git::new(PathBuf::from("/bin/sleep"));
        let t = Instant::now();
        let e = g
            .run(Path::new("."), &["5"], Duration::from_millis(100))
            .unwrap_err();
        assert!(matches!(e, GitError::Timeout { .. }));
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    fn sh(script: &str, ms: u64) -> Result<Output, GitError> {
        Git::new(PathBuf::from("/bin/sh")).run(
            Path::new("."),
            &["-c", script],
            Duration::from_millis(ms),
        )
    }

    fn script(dir: &Path, body: &str) -> Git {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-git");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Git::new(path)
    }

    #[test]
    fn a_timed_out_child_is_asked_to_stop_so_it_can_remove_its_locks() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("index.lock");
        let body = format!(
            "touch '{0}'; trap 'rm -f \"{0}\"; exit 143' TERM; sleep 30 & wait",
            lock.display()
        );
        let g = script(dir.path(), &body);
        let e = g
            .run(dir.path(), &[], Duration::from_millis(300))
            .unwrap_err();
        assert!(matches!(e, GitError::Timeout { .. }));
        assert!(!lock.exists(), "the child never got to clean up");
    }

    #[test]
    fn a_child_that_ignores_the_stop_request_is_killed_after_a_short_grace() {
        let dir = tempfile::tempdir().unwrap();
        let g = script(dir.path(), "trap '' TERM; while :; do sleep 1; done");
        let t = Instant::now();
        let e = g
            .run(dir.path(), &[], Duration::from_millis(200))
            .unwrap_err();
        assert!(matches!(e, GitError::Timeout { .. }));
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    }

    #[test]
    fn grandchild_holding_pipes_cannot_extend_a_timeout() {
        let t = Instant::now();
        let e = sh("sleep 3; true", 100).unwrap_err();
        assert!(matches!(e, GitError::Timeout { .. }));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    }

    #[test]
    fn background_grandchild_cannot_block_a_successful_run() {
        let t = Instant::now();
        let o = sh("sleep 3 & echo hi", 5000).unwrap();
        assert_eq!(o.stdout, b"hi\n");
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    }

    #[cfg(target_os = "linux")]
    fn exists(pid: u32) -> bool {
        Path::new(&format!("/proc/{pid}")).exists()
    }

    #[cfg(target_os = "macos")]
    fn exists(pid: u32) -> bool {
        Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .is_ok_and(|o| !o.stdout.trim_ascii().is_empty())
    }

    #[test]
    fn a_detached_child_is_reaped_when_it_exits_by_a_thread_that_waits() {
        assert!(spawn_detached(Path::new("true"), &[]).is_err());
        assert!(spawn_detached(Path::new("/no/such/binary"), &[]).is_err());
        let d = tempfile::tempdir().unwrap();
        let pidfile = d.path().join("pid");
        let script = format!("echo $$ > '{}'; exit 3", pidfile.display());
        let h = spawn_detached(Path::new("/bin/sh"), &["-c".into(), script]).unwrap();
        let status = h.join().unwrap().expect("exit status");
        assert_eq!(status.code(), Some(3));
        let pid: u32 = std::fs::read_to_string(pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(!exists(pid), "{pid} is still a zombie");
    }

    #[test]
    fn a_child_whose_reaper_thread_cannot_start_is_killed_and_reaped_in_place() {
        let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let builder = std::thread::Builder::new().stack_size(usize::MAX / 2);
        assert!(reap_in_thread(child, "sleep".into(), builder).is_err());
        assert!(!exists(pid), "{pid} left behind");
    }

    #[test]
    fn a_running_detached_child_is_not_waited_for_by_the_caller() {
        let t = Instant::now();
        let h = spawn_detached(Path::new("/bin/sh"), &["-c".into(), "sleep 0.3".into()]).unwrap();
        assert!(t.elapsed() < Duration::from_millis(250), "spawn blocked");
        assert!(h.join().unwrap().unwrap().success());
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
        let e = sh(
            "echo 'fatal: https://u:secret@example.com/x' >&2; exit 3",
            5000,
        )
        .unwrap_err();
        let shown = format!("{e} {e:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("https://***@example.com"));
        let e = Git::new(PathBuf::from("/bin/sh"))
            .run(
                Path::new("."),
                &["-c", "exit 4", "https://u:secret@h/"],
                Duration::from_secs(5),
            )
            .unwrap_err();
        assert!(!format!("{e:?}").contains("secret"));
    }
}
