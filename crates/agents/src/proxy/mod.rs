use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mono_core::redact::Named;
use mono_core::redact::Rules;
use mono_core::settings::SessionAudit;

use crate::audit::AuditStore;
use crate::vault::{LazyVault, Shut};

pub(crate) mod parts;
pub(crate) mod record;
pub(crate) mod rewrite;
mod server;
pub(crate) mod sse;

pub type LiveRules = Arc<Mutex<Arc<Rules>>>;

pub(crate) fn current(live: &LiveRules) -> Arc<Rules> {
    live.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

pub const VAULT_CLOSED: &str =
    "the vault is not open: its values are not masked in this session's traffic";

pub const BYPASSED: &str = "the agent did not go through the proxy: \
     check ANTHROPIC_BASE_URL in its settings or profile";

pub const BODY_MAX: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    pub connect: Duration,
    pub idle: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            idle: Duration::from_secs(300),
        }
    }
}

pub type Resolve = dyn Fn(&Path) -> Result<(Option<String>, SessionAudit), String> + Send + Sync;

pub struct Hub {
    runtime: tokio::runtime::Handle,
    archive: Option<Arc<AuditStore>>,
    resolve: Arc<Resolve>,
    vault: Option<LazyVault>,
    timeouts: Timeouts,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub")
            .field("archive", &self.archive.is_some())
            .field("timeouts", &self.timeouts)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct Running {
    addr: SocketAddr,
    prefix: String,
    task: tokio::task::JoinHandle<()>,
    requests: Arc<AtomicU64>,
    tees: Arc<Mutex<tokio::task::JoinSet<()>>>,
}

impl Running {
    pub fn base_url(&self) -> String {
        format!("http://{}{}", self.addr, self.prefix)
    }

    pub fn requests(&self) -> Arc<AtomicU64> {
        self.requests.clone()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
        self.tees
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .abort_all();
    }
}

#[cfg(test)]
static LISTENERS: Mutex<Vec<(SocketAddr, std::sync::Weak<()>)>> = Mutex::new(Vec::new());

#[cfg(test)]
pub(crate) fn listener_alive(addr: SocketAddr) -> Option<bool> {
    LISTENERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .rev()
        .find(|(a, _)| *a == addr)
        .map(|(_, w)| w.strong_count() > 0)
}

fn secret_prefix() -> Result<String, String> {
    use std::fmt::Write as _;
    use std::io::Read as _;
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("cannot read random bytes: {:?}", e.kind()))?;
    Ok(bytes.iter().fold(String::from("/"), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    }))
}

#[derive(Clone, Debug)]
pub struct Setup {
    pub session: String,
    pub repo: Option<String>,
    pub upstream: String,
    pub rules: LiveRules,
}

impl Hub {
    pub fn new(
        runtime: tokio::runtime::Handle,
        archive: Option<Arc<AuditStore>>,
        resolve: Arc<Resolve>,
    ) -> Self {
        Self {
            runtime,
            archive,
            resolve,
            vault: None,
            timeouts: Timeouts::default(),
        }
    }

    #[must_use]
    pub fn with_vault(mut self, vault: impl Into<LazyVault>) -> Self {
        self.vault = Some(vault.into());
        self
    }

    #[must_use]
    pub fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    pub(crate) fn settings(
        &self,
        project: &Path,
    ) -> Result<(Option<String>, SessionAudit), String> {
        (self.resolve)(project)
    }

    pub(crate) fn values(&self) -> (Vec<Named>, Option<String>) {
        let Some(lazy) = &self.vault else {
            return (Vec::new(), None);
        };
        let vault = match lazy.open() {
            Ok(vault) => vault,
            Err(Shut::Closed) => return (Vec::new(), Some(VAULT_CLOSED.into())),
            Err(Shut::Failed(e)) => return (Vec::new(), Some(format!("{VAULT_CLOSED}: {e}"))),
        };
        match vault.values() {
            Ok(v) => (v, None),
            Err(e) => {
                tracing::warn!("vault values not read for redaction: {e}");
                (Vec::new(), Some(VAULT_CLOSED.into()))
            }
        }
    }

    pub(crate) fn vault(&self) -> Option<Arc<crate::vault::Vault>> {
        self.open_vault().ok()
    }

    pub(crate) fn open_vault(&self) -> Result<Arc<crate::vault::Vault>, Shut> {
        self.vault.as_ref().ok_or(Shut::Closed)?.open().cloned()
    }

    pub fn start(&self, setup: Setup) -> Result<Running, String> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.set_nonblocking(true).map(|()| l))
            .map_err(|e| format!("cannot bind the proxy: {:?}", e.kind()))?;
        let addr = listener
            .local_addr()
            .map_err(|e| format!("cannot read the proxy address: {:?}", e.kind()))?;
        let prefix = secret_prefix()?;
        let state = server::State::new(setup, self.archive.clone(), self.timeouts, prefix.clone())?;
        let (requests, tees) = (state.requests.clone(), state.tees.clone());
        let alive = Arc::new(());
        #[cfg(test)]
        LISTENERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((addr, Arc::downgrade(&alive)));
        let task = self
            .runtime
            .spawn(server::serve(listener, Arc::new(state), alive));
        Ok(Running {
            addr,
            prefix,
            task,
            requests,
            tees,
        })
    }
}

#[cfg(test)]
mod tests;
