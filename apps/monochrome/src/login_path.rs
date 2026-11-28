use std::ffi::{OsStr, OsString};
use std::io::{IsTerminal, Read};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const BEGIN: &str = "__MONOCHROME_PATH_BEGIN__";
const END: &str = "__MONOCHROME_PATH_END__";
const TIMEOUT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(10);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Skipped(&'static str),
    Imported { added: usize, path: OsString },
    Failed(String),
}

/// Merges the PATH of the engineer's login shell into the given one and exports the result for
/// the children this process starts. `shell` and `current` come from the boot environment.
pub(crate) fn import(shell: Option<&Path>, current: &OsStr) -> Outcome {
    if std::io::stdin().is_terminal() {
        return Outcome::Skipped("started from a terminal");
    }
    let Some(shell) = shell else {
        return Outcome::Skipped("SHELL is not set");
    };
    if !shell.is_absolute() {
        return Outcome::Skipped("SHELL is not an absolute path");
    }
    let login = match from_shell(shell, &[], TIMEOUT) {
        Ok(p) => p,
        Err(e) => return Outcome::Failed(e),
    };
    let merged = merge(&login, current);
    let added = std::env::split_paths(&merged)
        .count()
        .saturating_sub(std::env::split_paths(current).count());
    #[allow(unsafe_code, reason = "boot-time set_var, no other thread yet")]
    unsafe {
        std::env::set_var("PATH", &merged);
    }
    Outcome::Imported {
        added,
        path: merged,
    }
}

pub(crate) fn from_shell(
    shell: &Path,
    envs: &[(&str, &OsStr)],
    timeout: Duration,
) -> Result<OsString, String> {
    let script = format!("printf '%s%s%s' '{BEGIN}' \"$PATH\" '{END}'");
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", &script])
        .envs(envs.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", shell.display()))?;
    let Some(mut stdout) = child.stdout.take() else {
        return Err("no stdout pipe".into());
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
            if find(&out, END.as_bytes()).is_some() {
                break;
            }
        }
        let _ = tx.send(out);
    });
    let start = Instant::now();
    let out = loop {
        if let Ok(out) = rx.recv_timeout(POLL) {
            break out;
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{} gave no PATH in {timeout:?}", shell.display()));
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    parse(&out).ok_or_else(|| format!("{} printed no PATH", shell.display()))
}

fn parse(out: &[u8]) -> Option<OsString> {
    let from = find(out, BEGIN.as_bytes())? + BEGIN.len();
    let len = find(&out[from..], END.as_bytes())?;
    let path = out[from..from + len].to_vec();
    (!path.is_empty()).then(|| OsString::from_vec(path))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

pub(crate) fn merge(login: &OsStr, current: &OsStr) -> OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in std::env::split_paths(login).chain(std::env::split_paths(current)) {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| current.to_owned())
}

#[cfg(test)]
mod tests;
