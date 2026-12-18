use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

use crate::redact::mask_urls;

const PIPE_GRACE: Duration = Duration::from_millis(200);
const TERM_GRACE: Duration = Duration::from_millis(500);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot run {program} {argv:?}: {source}")]
    Io {
        program: String,
        argv: Vec<String>,
        source: std::io::Error,
    },
    #[error("{program} {argv:?} timed out after {after:?}")]
    Timeout {
        program: String,
        argv: Vec<String>,
        after: Duration,
    },
    #[error("{program} {argv:?} printed more than {limit} bytes")]
    OutputLimit {
        program: String,
        argv: Vec<String>,
        limit: usize,
    },
    #[error("{program} {argv:?} exited with {code:?}: {stderr}")]
    Failed {
        program: String,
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

#[derive(Clone, Debug)]
pub struct Program {
    binary: PathBuf,
    env: Vec<(OsString, Option<OsString>)>,
    cap: Option<Duration>,
}

impl Program {
    pub fn new(binary: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
            env: Vec::new(),
            cap: None,
        }
    }

    pub fn binary(&self) -> &Path {
        &self.binary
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

    pub fn run(&self, cwd: &Path, argv: &[&str], timeout: Duration) -> Result<Output, Error> {
        let out = self.run_any(cwd, argv, timeout, None)?;
        if out.status.success() {
            return Ok(out);
        }
        Err(Error::Failed {
            program: self.name(),
            argv: shown(argv),
            code: out.status.code(),
            stderr: mask_urls(String::from_utf8_lossy(&out.stderr).trim()),
        })
    }

    pub fn run_any(
        &self,
        cwd: &Path,
        argv: &[&str],
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, Error> {
        self.exec(cwd, argv, None, timeout, limit)
    }

    pub fn run_stdin(
        &self,
        cwd: &Path,
        argv: &[&str],
        input: &[u8],
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, Error> {
        self.exec(cwd, argv, Some(input), timeout, limit)
    }

    fn name(&self) -> String {
        self.binary.file_name().map_or_else(
            || self.binary.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    fn exec(
        &self,
        cwd: &Path,
        argv: &[&str],
        input: Option<&[u8]>,
        timeout: Duration,
        limit: Option<usize>,
    ) -> Result<Output, Error> {
        let timeout = self.cap.map_or(timeout, |c| c.min(timeout));
        let io = |source| Error::Io {
            program: self.name(),
            argv: shown(argv),
            source,
        };
        let over_limit = || Error::OutputLimit {
            program: self.name(),
            argv: shown(argv),
            limit: limit.unwrap_or_default(),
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
            .process_group(0);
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
                return Err(over_limit());
            }
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() >= timeout => {
                    stop_group(&mut child, pgid);
                    drain(&done_rx, live, PIPE_GRACE);
                    return Err(Error::Timeout {
                        program: self.name(),
                        argv: shown(argv),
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
            return Err(over_limit());
        }
        Ok(Output {
            status,
            stdout: out.take(),
            stderr: err.take(),
        })
    }
}

pub fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub fn find_on_path(path: &OsStr, name: &str) -> Option<PathBuf> {
    find_where(path, name, &is_executable)
}

pub fn find_where(path: &OsStr, name: &str, accepts: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| accepts(p))
}

fn shown(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|s| mask_urls(s)).collect()
}

pub fn spawn_held(binary: &Path, args: &[&OsStr]) -> std::io::Result<Child> {
    if !binary.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} is not an absolute path", binary.display()),
        ));
    }
    Command::new(binary)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
}

pub fn spawn_detached(
    binary: &Path,
    args: &[String],
) -> std::io::Result<JoinHandle<Option<ExitStatus>>> {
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
    mut child: Child,
    name: String,
    builder: std::thread::Builder,
) -> std::io::Result<JoinHandle<Option<ExitStatus>>> {
    let (tx, rx) = mpsc::channel::<Child>();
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

fn stop_group(child: &mut Child, pgid: Pid) {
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

#[cfg(test)]
mod tests;
