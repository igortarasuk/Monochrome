use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{ChildStdin, Stdio};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use nix::errno::Errno;
use nix::fcntl::{FcntlArg, OFlag, fcntl};
use nix::sys::signal::{Signal, killpg};
use nix::sys::termios::{SetArg, cfmakeraw, tcgetattr, tcsetattr};
#[cfg(target_os = "linux")]
use nix::sys::wait::{Id, WaitPidFlag, waitid};
use nix::unistd::Pid;
use portable_pty::{Child, MasterPty, PtySize, native_pty_system};

#[derive(Debug)]
pub(crate) struct Group {
    pgid: Pid,
    gone: Mutex<bool>,
}

impl Group {
    pub(crate) fn new(pid: Option<u32>) -> Result<Self, String> {
        let raw = pid
            .and_then(|p| i32::try_from(p).ok())
            .filter(|p| *p > 1)
            .ok_or_else(|| "the child has no usable process id".to_owned())?;
        Ok(Self {
            pgid: Pid::from_raw(raw),
            gone: Mutex::new(false),
        })
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn wait_exit(&self) -> std::io::Result<()> {
        loop {
            let flags = WaitPidFlag::WEXITED | WaitPidFlag::WNOWAIT;
            match waitid(Id::Pid(self.pgid), flags) {
                Ok(_) => return Ok(()),
                Err(Errno::EINTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn wait_exit(&self) -> std::io::Result<()> {
        use nix::sys::event::{EvFlags, EventFilter, FilterFlag, KEvent, Kqueue};
        let ident = usize::try_from(self.pgid.as_raw()).map_err(std::io::Error::other)?;
        let watch = KEvent::new(
            ident,
            EventFilter::EVFILT_PROC,
            EvFlags::EV_ADD | EvFlags::EV_ONESHOT,
            FilterFlag::NOTE_EXIT,
            0,
            0,
        );
        let kq = Kqueue::new()?;
        loop {
            let mut out = [watch];
            let err = match kq.kevent(&[watch], &mut out, None) {
                Ok(0) | Err(Errno::EINTR) => continue,
                Ok(_) if !out[0].flags().contains(EvFlags::EV_ERROR) => return Ok(()),
                Ok(_) => Errno::from_raw(i32::try_from(out[0].data()).unwrap_or(Errno::EIO as i32)),
                Err(e) => e,
            };
            if err == Errno::ESRCH && nix::sys::signal::kill(self.pgid, None).is_ok() {
                return Ok(());
            }
            return Err(err.into());
        }
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        u32::try_from(self.pgid.as_raw()).ok()
    }

    pub(crate) fn mark_gone(&self) {
        *self.gone.lock().unwrap_or_else(PoisonError::into_inner) = true;
    }

    fn is_gone(&self) -> bool {
        *self.gone.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn kill(&self) -> bool {
        let gone = self.gone.lock().unwrap_or_else(PoisonError::into_inner);
        !*gone && killpg(self.pgid, Signal::SIGKILL).is_ok()
    }
}

pub(crate) struct Pty {
    _master: Box<dyn MasterPty + Send>,
    stdin: Stdin,
    group: Arc<Group>,
}

/// Called once, on the writer thread, when a queued line could not be written.
pub(crate) type Undelivered = Box<dyn FnOnce(io::ErrorKind) + Send>;

#[derive(Clone)]
pub(crate) struct Stdin {
    queue: mpsc::Sender<Vec<u8>>,
    group: Arc<Group>,
}

impl Stdin {
    pub(crate) fn queue_line(&self, line: &str) -> io::Result<()> {
        if self.group.is_gone() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        self.queue
            .send(bytes)
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

const NAP_MIN: Duration = Duration::from_millis(1);
const NAP_MAX: Duration = Duration::from_millis(20);

fn write_whole(pipe: &mut impl Write, mut rest: &[u8], group: &Group) -> Result<(), io::ErrorKind> {
    let mut nap = NAP_MIN;
    while !rest.is_empty() {
        match pipe.write(rest) {
            Ok(0) => return Err(io::ErrorKind::WriteZero),
            Ok(n) => {
                rest = &rest[n..];
                nap = NAP_MIN;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if group.is_gone() {
                    return Err(io::ErrorKind::BrokenPipe);
                }
                std::thread::sleep(nap);
                nap = (nap * 2).min(NAP_MAX);
            }
            Err(e) => return Err(e.kind()),
        }
    }
    Ok(())
}

fn write_queued(
    mut pipe: impl Write,
    queue: &mpsc::Receiver<Vec<u8>>,
    group: &Group,
    undelivered: Undelivered,
) {
    for line in queue {
        if let Err(kind) = write_whole(&mut pipe, &line, group) {
            undelivered(kind);
            return;
        }
    }
}

fn start_writer(
    pipe: ChildStdin,
    group: &Arc<Group>,
    undelivered: Undelivered,
) -> Result<Stdin, String> {
    let flags =
        fcntl(&pipe, FcntlArg::F_GETFL).map_err(|e| format!("cannot read the input flags: {e}"))?;
    let flags = OFlag::from_bits_retain(flags) | OFlag::O_NONBLOCK;
    fcntl(&pipe, FcntlArg::F_SETFL(flags))
        .map_err(|e| format!("cannot make the input non-blocking: {e}"))?;
    let (queue, queued) = mpsc::channel();
    let held = group.clone();
    std::thread::Builder::new()
        .name("harness-writer".into())
        .spawn(mono_core::logging::inherit(move || {
            write_queued(pipe, &queued, &held, undelivered);
        }))
        .map_err(|e| format!("cannot start the writer thread: {:?}", e.kind()))?;
    Ok(Stdin {
        queue,
        group: group.clone(),
    })
}

pub(crate) struct Started {
    pub pty: Pty,
    pub reader: Box<dyn Read + Send>,
    pub child: Box<dyn Child + Send + Sync>,
}

fn open_raw(tty: &Path) -> Result<std::fs::File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(OFlag::O_NOCTTY.bits())
        .open(tty)
        .map_err(|e| format!("cannot open {}: {e}", tty.display()))?;
    let mut t = tcgetattr(&file).map_err(|e| format!("tcgetattr: {e}"))?;
    cfmakeraw(&mut t);
    tcsetattr(&file, SetArg::TCSANOW, &t).map_err(|e| format!("tcsetattr: {e}"))?;
    Ok(file)
}

const BUSY_TRIES: u32 = 5;

fn spawn_retrying(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    let mut tries = 1;
    loop {
        match cmd.spawn() {
            Err(e) if e.raw_os_error() == Some(Errno::ETXTBSY as i32) && tries < BUSY_TRIES => {
                tracing::debug!(tries, "the binary is busy; starting it again");
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

pub(crate) fn start(
    binary: &Path,
    args: &[OsString],
    cwd: &Path,
    path_env: &std::ffi::OsStr,
    env: &[(OsString, OsString)],
    undelivered: Undelivered,
) -> Result<Started, String> {
    if !binary.is_absolute() {
        return Err(format!("{} is not an absolute path", binary.display()));
    }
    if !cwd.is_dir() {
        return Err(format!("{} is not a directory", cwd.display()));
    }
    let size = PtySize {
        rows: 50,
        cols: 220,
        pixel_width: 0,
        pixel_height: 0,
    };
    let pair = native_pty_system()
        .openpty(size)
        .map_err(|e| format!("cannot open a pty: {e}"))?;
    let tty = pair.master.tty_name().ok_or("the pty has no tty name")?;
    let out = open_raw(&tty).map_err(|e| format!("cannot set the pty raw: {e}"))?;
    let err = out
        .try_clone()
        .map_err(|e| format!("cannot share the pty: {e}"))?;
    let mut cmd = std::process::Command::new(binary);
    cmd.args(args)
        .current_dir(cwd)
        .env("PATH", path_env)
        .env_remove(super::profiles::CONFIG_ENV)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(out)
        .stderr(err)
        .process_group(0);
    let spawned = spawn_retrying(&mut cmd);
    drop(cmd);
    drop(pair.slave);
    let mut child = spawned.map_err(|e| format!("cannot start {}: {e}", binary.display()))?;
    let group = match Group::new(Some(child.id())) {
        Ok(g) => Arc::new(g),
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("cannot read the pty: {e}"));
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "the child has no input pipe".to_owned())
        .and_then(|pipe| start_writer(pipe, &group, undelivered));
    let (reader, stdin) = match (reader, stdin) {
        (Ok(r), Ok(w)) => (r, w),
        (Err(e), _) | (_, Err(e)) => {
            group.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    Ok(Started {
        pty: Pty {
            _master: pair.master,
            stdin,
            group,
        },
        reader,
        child: Box::new(child),
    })
}

pub fn kill_group(pgid: u32) -> bool {
    match i32::try_from(pgid) {
        Ok(raw) if raw > 1 => killpg(Pid::from_raw(raw), Signal::SIGKILL).is_ok(),
        _ => false,
    }
}

pub fn foreground_group(fd: std::os::fd::BorrowedFd<'_>) -> Option<u32> {
    let pgid = nix::unistd::tcgetpgrp(fd).ok()?.as_raw();
    u32::try_from(pgid).ok()
}

impl Pty {
    pub(crate) fn queue_line(&self, line: &str) -> io::Result<()> {
        self.stdin.queue_line(line)
    }

    pub(crate) fn stdin(&self) -> Stdin {
        self.stdin.clone()
    }

    pub(crate) fn group(&self) -> Arc<Group> {
        self.group.clone()
    }

    pub(crate) fn kill_group(&self) -> bool {
        self.group.kill()
    }
}

#[cfg(test)]
mod tests;
