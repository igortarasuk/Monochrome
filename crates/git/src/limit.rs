use std::path::Path;
use std::time::Duration;

use crate::run::{Git, GitError, Output, failure};

const MIB: usize = 1 << 20;

pub const DIFF: usize = 32 * MIB;
pub const FILE: u64 = 8 * MIB as u64;
pub const BLAME: usize = 16 * MIB;
pub(crate) const REPLY: usize = 8 * MIB;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Caps {
    pub(crate) diff: usize,
    pub(crate) file: u64,
}

impl Caps {
    pub(crate) const STANDARD: Self = Self {
        diff: DIFF,
        file: FILE,
    };

    pub(crate) fn file_outcome(self) -> TooLarge {
        TooLarge {
            what: "the file",
            limit: usize::try_from(self.file).unwrap_or(usize::MAX),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{what} is too large to display (over {})", size(*limit))]
pub struct TooLarge {
    pub what: &'static str,
    pub limit: usize,
}

impl TooLarge {
    pub fn limit_text(&self) -> String {
        size(self.limit)
    }
}

fn size(bytes: usize) -> String {
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MiB", bytes / MIB)
    } else {
        format!("{bytes} bytes")
    }
}

pub(crate) fn run<E: From<GitError> + From<TooLarge>>(
    git: &Git,
    cwd: &Path,
    argv: &[&str],
    timeout: Duration,
    (what, limit): (&'static str, usize),
) -> Result<Output, E> {
    match git.run_any(cwd, argv, timeout, Some(limit)) {
        Ok(out) if out.status.success() => Ok(out),
        Ok(out) => Err(failure(&out, argv).into()),
        Err(GitError::OutputLimit { .. }) => Err(TooLarge { what, limit }.into()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests;
