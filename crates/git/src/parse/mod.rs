pub mod blame;
pub mod branch;
pub mod cat_file;
pub mod diff;
pub mod head;
pub mod ignore;
pub mod log;
pub mod numstat;
pub mod raw;
pub mod stash;
pub mod status;
pub mod work;

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("truncated {what}")]
    Truncated { what: &'static str },
    #[error("unknown {what}: {value:?}")]
    Unknown { what: &'static str, value: String },
    #[error("invalid {what}: {value:?}")]
    Invalid { what: &'static str, value: String },
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, ParseError>;

pub(crate) fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[cfg(test)]
pub(crate) fn fixture(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/git")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}
