//! What the process was launched with, as plain values. A binary reads its environment once at
//! boot and hands the lower crates this value; nothing below the binary reads the environment
//! (`std::env::var` is disallowed by clippy, and the architecture tests list the boot modules).

use std::ffi::OsString;
use std::path::PathBuf;

/// The parts of the launch environment that views and services below the binary use. `Default`
/// is an empty environment: a test that builds it never reaches the real `PATH` or `HOME`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub path: Option<OsString>,
    pub home: Option<OsString>,
    pub data_home: Option<OsString>,
    pub shell: Option<PathBuf>,
    /// This executable; its siblings (`mono-sync`) and its own subcommands are found from it.
    pub exe: Option<PathBuf>,
    /// `XDG_RUNTIME_DIR`; on macOS, which has none, the private `TMPDIR`.
    pub runtime_dir: Option<OsString>,
    /// The system temporary directory (`TMPDIR`, else `/tmp`).
    pub temp_dir: PathBuf,
}

impl Launch {
    /// `PATH` for a program lookup; an unset `PATH` finds nothing.
    #[must_use]
    pub fn search_path(&self) -> OsString {
        self.path.clone().unwrap_or_default()
    }
}
