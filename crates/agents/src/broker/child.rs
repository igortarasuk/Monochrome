use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

use crate::forge::find_in;

const PIPE_GRACE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exit {
    Code(i32),
    Signal,
    TimedOut,
    Stopped,
}

pub(crate) struct Raw {
    pub(crate) exit: Exit,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) over_out: bool,
    pub(crate) over_err: bool,
}

pub(crate) struct Spec<'a> {
    pub(crate) binary: &'a Path,
    pub(crate) args: &'a [String],
    pub(crate) cwd: &'a Path,
    pub(crate) env: Vec<(&'a str, &'a str)>,
    pub(crate) deadline: Option<Duration>,
    pub(crate) stop: Option<&'a AtomicBool>,
    pub(crate) keep: usize,
}

pub(crate) fn resolve(program: &str, path_env: &str) -> Result<PathBuf, String> {
    let direct = Path::new(program);
    if direct.is_absolute() {
        return if is_executable(direct) {
            Ok(direct.to_owned())
        } else {
            Err("the command is not an executable file".into())
        };
    }
    if program.contains('/') || program.is_empty() {
        return Err("the command must be a name or an absolute path".into());
    }
    find_in(path_env.as_ref(), program).ok_or_else(|| "the command is not on PATH".into())
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub(crate) fn run(spec: &Spec<'_>) -> std::io::Result<Raw> {
    run_as(spec, None)
}

pub(crate) fn run_as(spec: &Spec<'_>, arg0: Option<&Path>) -> std::io::Result<Raw> {
    let mut cmd = Command::new(spec.binary);
    if let Some(name) = arg0 {
        cmd.arg0(name);
    }
    cmd.args(spec.args)
        .current_dir(spec.cwd)
        .env_clear()
        .envs(spec.env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = spawn_retrying(&mut cmd)?;
    let pgid = Pid::from_raw(i32::try_from(child.id()).unwrap_or(i32::MAX));
    let (done_tx, done_rx) = mpsc::channel();
    let out = Pipe::spawn(child.stdout.take(), done_tx.clone(), spec.keep);
    let err = Pipe::spawn(child.stderr.take(), done_tx, spec.keep);
    let readers = usize::from(out.live) + usize::from(err.live);
    let start = Instant::now();
    let mut nap = Duration::from_micros(100);
    let exit = loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                if drain(&done_rx, readers, PIPE_GRACE) < readers {
                    let _ = killpg(pgid, Signal::SIGKILL);
                    drain(&done_rx, readers, PIPE_GRACE);
                }
                break s.code().map_or(Exit::Signal, Exit::Code);
            }
            Ok(None) if let Some(why) = ended(spec, start) => {
                let _ = killpg(pgid, Signal::SIGKILL);
                let _ = child.wait();
                drain(&done_rx, readers, PIPE_GRACE);
                break why;
            }
            Ok(None) => {
                std::thread::sleep(nap);
                nap = (nap * 2).min(Duration::from_millis(5));
            }
            Err(e) => {
                let _ = killpg(pgid, Signal::SIGKILL);
                let _ = child.wait();
                return Err(e);
            }
        }
    };
    Ok(Raw {
        exit,
        over_out: out.over.load(Ordering::SeqCst),
        over_err: err.over.load(Ordering::SeqCst),
        stdout: out.take(),
        stderr: err.take(),
    })
}

fn ended(spec: &Spec<'_>, start: Instant) -> Option<Exit> {
    if spec.stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
        return Some(Exit::Stopped);
    }
    spec.deadline
        .is_some_and(|d| start.elapsed() >= d)
        .then_some(Exit::TimedOut)
}

fn spawn_retrying(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    let mut tries = 0;
    loop {
        match cmd.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            other => return other,
        }
    }
}

struct Pipe {
    buf: Arc<Mutex<Vec<u8>>>,
    live: bool,
    over: Arc<AtomicBool>,
}

impl Pipe {
    fn spawn<R: Read + Send + 'static>(r: Option<R>, done: mpsc::Sender<()>, keep: usize) -> Self {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let over = Arc::new(AtomicBool::new(false));
        let Some(mut r) = r else {
            return Self {
                buf,
                live: false,
                over,
            };
        };
        let (shared, flag) = (buf.clone(), over.clone());
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            while let Ok(n) = r.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut held = shared.lock().unwrap_or_else(PoisonError::into_inner);
                let room = keep.saturating_sub(held.len());
                held.extend_from_slice(&chunk[..n.min(room)]);
                if n > room {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            zeroize::Zeroize::zeroize(&mut chunk);
            let _ = done.send(());
        });
        Self {
            buf,
            live: true,
            over,
        }
    }

    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.buf.lock().unwrap_or_else(PoisonError::into_inner))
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

#[cfg(test)]
mod tests;
