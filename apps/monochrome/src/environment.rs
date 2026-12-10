//! The process environment, read once at boot. Everything below `main` receives these values; the
//! libraries never read the environment (`std::env::var` is disallowed by clippy, and the
//! architecture test `the_environment_is_read_only_in_the_boot_modules` lists the boot modules).

use std::ffi::OsString;
use std::path::PathBuf;

use mono_agents::broker::proof::{self, Proof};
use mono_agents::harness::profiles::BASE_URL_ENV;
use mono_agents::rpc::proto::{SESSION_ENV, SOCKET_ENV};
use mono_core::environment::Launch;
use mono_core::store::location::DB_ENV;

/// A repository to open at start, beside the paths on the command line.
pub(crate) const REPO_ENV: &str = "MONOCHROME_REPO";

pub(crate) struct Environment {
    pub(crate) args: Vec<String>,
    /// What views and services below the binary receive.
    pub(crate) launch: Launch,
    pub(crate) db: Option<OsString>,
    pub(crate) state_home: Option<OsString>,
    /// Set by the app for an agent child (`proto::SOCKET_ENV`).
    pub(crate) socket: Option<OsString>,
    /// Set by the app for an agent child (`proto::SESSION_ENV`).
    pub(crate) session: Option<OsString>,
    /// Set by the app for an agent child (`broker::proof::ENV`); never printed.
    pub(crate) proof: Option<Proof>,
    /// The engineer's own API endpoint (`BASE_URL_ENV`).
    pub(crate) upstream: Option<String>,
    pub(crate) repo: Option<PathBuf>,
    pub(crate) rust_log: Option<String>,
}

#[allow(
    clippy::disallowed_methods,
    reason = "the boot read: the one place in this binary"
)]
pub(crate) fn read() -> Environment {
    let var = |name: &str| std::env::var_os(name);
    let text = |name: &str| var(name).and_then(|v| v.into_string().ok());
    let runtime_dir = var("XDG_RUNTIME_DIR")
        .or_else(|| cfg!(target_os = "macos").then(|| var("TMPDIR")).flatten());
    Environment {
        args: std::env::args().skip(1).collect(),
        launch: Launch {
            path: var("PATH"),
            home: var("HOME"),
            data_home: var("XDG_DATA_HOME"),
            shell: var("SHELL").map(PathBuf::from),
            exe: std::env::current_exe().ok(),
            runtime_dir,
            temp_dir: std::env::temp_dir(),
        },
        db: var(DB_ENV),
        state_home: var("XDG_STATE_HOME"),
        socket: var(SOCKET_ENV),
        session: var(SESSION_ENV),
        proof: text(proof::ENV).filter(|s| !s.is_empty()).map(Proof::new),
        upstream: text(BASE_URL_ENV),
        repo: var(REPO_ENV).map(PathBuf::from),
        rust_log: text("RUST_LOG"),
    }
}

impl Environment {
    pub(crate) fn engineer_upstream(&self) -> Option<&str> {
        let in_session = self.session.is_some() || self.socket.is_some();
        self.upstream.as_deref().filter(|_| !in_session)
    }
}
