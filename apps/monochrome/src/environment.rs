use std::ffi::OsString;
use std::path::PathBuf;

use mono_agents::broker::proof::{self, Proof};
use mono_agents::harness::profiles::BASE_URL_ENV;
use mono_agents::rpc::proto::{SESSION_ENV, SOCKET_ENV};
use mono_core::environment::Launch;
use mono_core::store::location::DB_ENV;

pub(crate) const REPO_ENV: &str = "MONOCHROME_REPO";

pub(crate) struct Environment {
    pub(crate) args: Vec<String>,
    pub(crate) launch: Launch,
    pub(crate) db: Option<OsString>,
    pub(crate) state_home: Option<OsString>,
    pub(crate) socket: Option<OsString>,
    pub(crate) session: Option<OsString>,
    pub(crate) proof: Option<Proof>,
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
