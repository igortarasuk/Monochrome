pub mod deliver;
pub mod gc;
pub mod ingest;
pub mod reduce;
pub mod tools;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Store(#[from] mono_core::store::Error),
    #[error(transparent)]
    Git(#[from] mono_git::run::GitError),
    #[error("git hashed {1} of {0} files")]
    Hash(usize, usize),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
