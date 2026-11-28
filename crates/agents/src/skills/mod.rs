use std::io;
use std::path::{Path, PathBuf};

mod draft;
mod materialise;
pub mod plugin;
mod review;
mod stale;

#[cfg(test)]
mod tests;

pub use draft::{make_skill, regenerate};
pub use materialise::{EXCLUDE_LINE, Report, ensure_excluded, materialise};
pub use review::{delete, head_blobs, is_materialised, mark_reviewed};
pub use stale::{StaleReport, check};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("store: {0}")]
    Store(#[from] mono_core::store::Error),
    #[error(transparent)]
    Git(#[from] mono_git::run::GitError),
    #[error(transparent)]
    Read(#[from] mono_git::read::ReadError),
    #[error("{path} is a symlink; refusing to use it")]
    Symlink { path: PathBuf },
    #[error("{0}")]
    Refused(&'static str),
    #[error("{path}: {source}")]
    Fs { path: PathBuf, source: io::Error },
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn fs(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Fs {
        path: path.to_owned(),
        source,
    }
}

#[cfg(test)]
mod fs_tests {
    use super::*;

    #[test]
    fn fs_error_names_the_path() {
        let e = fs(Path::new("/x/y"))(io::Error::other("boom"));
        assert_eq!(e.to_string(), "/x/y: boom");
    }
}
