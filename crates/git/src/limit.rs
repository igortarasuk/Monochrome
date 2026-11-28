//! What "too large" means for what git prints: the numbers, the one outcome, the one helper.

use std::path::Path;
use std::time::Duration;

use crate::run::{Git, GitError, Output, failure};

const MIB: usize = 1 << 20;

/// A whole diff or show. The diff view keeps every line as rows plus a highlighted copy, so a
/// few times this much memory is what rendering the result costs.
pub const DIFF: usize = 32 * MIB;
/// One file: read from disk and shown as an added file, or, when a diff is over [`DIFF`], the
/// largest side a changed file may have and still be shown with the rest.
pub const FILE: u64 = 8 * MIB as u64;
pub const BLAME: usize = 16 * MIB;
/// Replies that only name objects, one line per path the caller sent.
pub(crate) const REPLY: usize = 8 * MIB;

/// The two numbers a multi-file diff is cut by. Tests pass small ones.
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

    /// What a file over `file` is marked with.
    pub(crate) fn file_outcome(self) -> TooLarge {
        TooLarge {
            what: "the file",
            limit: usize::try_from(self.file).unwrap_or(usize::MAX),
        }
    }
}

/// Output that went over its cap and was not read.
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

/// `Git::run` that stops reading at `limit` bytes and says so as [`TooLarge`].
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
