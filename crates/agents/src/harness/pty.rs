use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};

use nix::errno::Errno;
use nix::fcntl::OFlag;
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

    pub(crate) fn kill(&self) -> bool {
        let gone = self.gone.lock().unwrap_or_else(PoisonError::into_inner);
        !*gone && killpg(self.pgid, Signal::SIGKILL).is_ok()
    }
}

pub(crate) struct Pty {
    _master: Box<dyn MasterPty + Send>,
    writer: Lines,
    group: Arc<Group>,
}

#[derive(Clone)]
pub(crate) struct Lines(Arc<std::sync::Mutex<Box<dyn Write + Send>>>);

impl Lines {
    pub(crate) fn write_line(&self, line: &str) -> std::io::Result<()> {
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        let mut w = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        w.write_all(&bytes)?;
        w.flush()
    }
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
    let writer = child.stdin.take();
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("cannot read the pty: {e}"));
    let (reader, writer) = match (reader, writer) {
        (Ok(r), Some(w)) => (r, w),
        (Err(e), _) => {
            group.kill();
            let _ = child.wait();
            return Err(e);
        }
        (_, None) => {
            group.kill();
            let _ = child.wait();
            return Err("the child has no input pipe".into());
        }
    };
    Ok(Started {
        pty: Pty {
            _master: pair.master,
            writer: Lines(Arc::new(std::sync::Mutex::new(Box::new(writer)))),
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
    pub(crate) fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        self.writer.write_line(line)
    }

    pub(crate) fn lines(&self) -> Lines {
        self.writer.clone()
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
