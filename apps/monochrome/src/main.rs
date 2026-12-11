use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use mono_agents::approver::{Approver, Inbox};
use mono_agents::audit::AuditStore;
use mono_agents::broker::{self, ApprovalSink, Broker, VaultSlot};
use mono_agents::harness::profiles::BASE_URL_ENV;
use mono_agents::linear::connect;
use mono_agents::ops::wrap::{self, Wrap};
use mono_agents::policy::Gatekeeper;
use mono_agents::proxy::{Hub, Resolve};
use mono_agents::rpc::client::Client;
use mono_agents::rpc::server::{Config, Limits, LinearAccess, Server};
use mono_agents::vault::{EntryKeyring, Keyring, LazyVault, Vault};
use mono_core::environment::Launch;
use mono_core::events::Bus;
use mono_core::settings::{AuditSettings, GeneralSettings, LogLevel, SessionAudit, Settings};
use mono_core::store::instance::{self, Swept};
use mono_core::store::{self, Store, secrets};
use mono_git::run::Git;
use serde_json::{Value, json};

const SUBCOMMANDS: [&str; 10] = [
    "mcp",
    "quick",
    "tool-exec",
    "tool-headers",
    "task",
    "infra",
    "git",
    "secret",
    "skill",
    "exec-clean",
];

const HELPER_USAGE: &str = "usage: monochrome \
     exec-clean -- <command> [args] \
     | tool-exec --session <id> [--env VAR=name] -- <command> [args] \
     | tool-headers --session <id> [--header Name=name]";

const CALLS: [&str; 3] = ["task", "infra", "git"];

const USAGE: &str = "usage: monochrome task list | task get <id> | infra find <query> \
     | git state <repo> | quick [text] | mcp [--session <id>]";

const CALL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
enum Command {
    App(Vec<PathBuf>),
    Call(Call),
    Mcp(Option<String>),
    ExecClean(Vec<String>),
    ToolExec(Wrap),
    ToolHeaders(Wrap),
    Pending(&'static str),
}

#[derive(Debug, PartialEq)]
struct Call {
    method: &'static str,
    params: Value,
    show: Show,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Show {
    Tasks,
    Task,
    Nodes,
    Json,
}

fn call(method: &'static str, params: Value, show: Show) -> Command {
    Command::Call(Call {
        method,
        params,
        show,
    })
}

fn parse(args: Vec<String>) -> Result<Command, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["task", "list"] => return Ok(call("task.list", json!({}), Show::Tasks)),
        ["task", "get", id] => return Ok(call("task.get", json!({"id": id}), Show::Task)),
        ["infra", "find", query @ ..] if !query.is_empty() => {
            return Ok(call(
                "infra.find",
                json!({"query": query.join(" ")}),
                Show::Nodes,
            ));
        }
        ["git", "state", repo] => return Ok(call("git.state", json!({"repo": repo}), Show::Json)),
        ["quick", text @ ..] => {
            return Ok(call(
                "app.quick",
                json!({"text": text.join(" ")}),
                Show::Json,
            ));
        }
        ["mcp"] => return Ok(Command::Mcp(None)),
        ["mcp", "--session", id] if is_uuid(id) => {
            return Ok(Command::Mcp(Some((*id).to_owned())));
        }
        ["exec-clean", "--", program, rest @ ..] if Path::new(program).is_absolute() => {
            let line = std::iter::once(program).chain(rest);
            return Ok(Command::ExecClean(line.map(|w| (*w).to_owned()).collect()));
        }
        ["exec-clean", ..] => return Err(HELPER_USAGE.into()),
        ["tool-exec", rest @ ..] => {
            if let Some(w) = wrap::parse(rest, "--env", true) {
                return Ok(Command::ToolExec(w));
            }
            return Err(HELPER_USAGE.into());
        }
        ["tool-headers", rest @ ..] => {
            if let Some(w) = wrap::parse(rest, "--header", false) {
                return Ok(Command::ToolHeaders(w));
            }
            return Err(HELPER_USAGE.into());
        }
        ["help"] => return Err(USAGE.into()),
        [word, ..] if CALLS.contains(word) || *word == "mcp" => return Err(USAGE.into()),
        _ => {}
    }
    let first = words.first().copied();
    if let Some(word) = SUBCOMMANDS.iter().find(|w| Some(**w) == first) {
        return Ok(Command::Pending(word));
    }
    match first {
        Some(flag) if flag.starts_with('-') => Err(format!("unknown option: {flag}")),
        _ => Ok(Command::App(args.into_iter().map(PathBuf::from).collect())),
    }
}

fn is_uuid(text: &str) -> bool {
    serde_json::from_value::<mono_core::domain::SessionId>(json!(text)).is_ok()
}

fn resolve(mut call: Call) -> Call {
    if call.method != "git.state" {
        return call;
    }
    let raw = call.params["repo"].as_str().unwrap_or_default().to_owned();
    if let Some(path) = std::fs::canonicalize(&raw)
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned))
    {
        call.params["repo"] = json!(path);
    }
    call
}

fn render(show: Show, result: &Value) -> Result<String, String> {
    let rows = |fields: &[&str]| -> String {
        let field = |v: &Value, f: &str| {
            v[f].as_str()
                .map_or_else(|| v[f].to_string(), str::to_owned)
        };
        result
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| {
                fields
                    .iter()
                    .map(|f| field(v, f))
                    .collect::<Vec<_>>()
                    .join("  ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let pretty = || serde_json::to_string_pretty(result).map_err(mono_core::err::text);
    match show {
        Show::Tasks => Ok(rows(&["id", "stage", "title"])),
        Show::Nodes => Ok(rows(&["id", "kind", "name", "location"])),
        Show::Task if result.is_null() => Err("no such task".into()),
        Show::Task | Show::Json => pretty(),
    }
}

fn session_socket(
    injected: Option<OsString>,
    runtime_dir: Option<OsString>,
) -> Result<PathBuf, String> {
    match injected.map(PathBuf::from) {
        Some(p) if p.is_absolute() => Ok(p),
        _ => socket_path(runtime_dir),
    }
}

fn socket_path(runtime_dir: Option<OsString>) -> Result<PathBuf, String> {
    runtime_dir
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("monochrome.sock"))
        .ok_or_else(|| "XDG_RUNTIME_DIR is not set to an absolute path".into())
}

fn show_running(socket: &Path) -> bool {
    Client::connect(socket, CALL_TIMEOUT)
        .and_then(|mut c| c.call("app.show", &json!({})))
        .is_ok()
}

fn run_call(socket: &Path, call: &Call) -> Result<String, String> {
    let result = Client::connect(socket, CALL_TIMEOUT)
        .and_then(|mut c| c.call(call.method, &call.params))
        .map_err(mono_core::err::text)?;
    render(call.show, &result)
}

async fn run_mcp(
    socket: PathBuf,
    session: Option<String>,
    proof: Option<broker::proof::Proof>,
) -> anyhow::Result<()> {
    use rmcp::ServiceExt;
    mono_agents::mcp::server::tools_match_methods().map_err(anyhow::Error::msg)?;
    let probe = socket.clone();
    tokio::task::spawn_blocking(move || {
        Client::connect(&probe, CALL_TIMEOUT).and_then(|mut c| c.call("version", &json!({})))
    })
    .await?
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut server = mono_agents::mcp::server::McpServer::new(socket, CALL_TIMEOUT);
    if let Some(id) = session {
        server = server.with_session(id);
    }
    if let Some(p) = proof {
        server = server.with_proof(p);
    }
    server
        .serve(rmcp::transport::io::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}

fn run_tool_exec(
    socket: Result<PathBuf, String>,
    w: &Wrap,
    proof: Option<&broker::proof::Proof>,
) -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    if let Some(why) = wrap::refusal(w) {
        anyhow::bail!("{why}");
    }
    let socket = socket.map_err(anyhow::Error::msg)?;
    let pairs = wrap::reveal(&socket, w, proof).map_err(anyhow::Error::msg)?;
    let (program, args) = w.argv.split_first().context("no program")?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    for (var, value) in &pairs {
        cmd.env(var, value.as_str());
    }
    let err = cmd.exec();
    anyhow::bail!("cannot exec {program}: {err}")
}

struct Rpc {
    runtime: Option<tokio::runtime::Runtime>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    vectors: mono_agents::embed::index::Indexer,
}

impl Drop for Rpc {
    fn drop(&mut self) {
        self.vectors.halt();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_secs(2));
        }
    }
}

struct Approvals {
    secrets: Arc<dyn ApprovalSink>,
    inbox: Inbox,
}

fn approvals() -> Approvals {
    let (approver, inbox) = Approver::new();
    Approvals {
        secrets: Arc::new(approver),
        inbox,
    }
}

#[derive(Default)]
struct Services {
    broker: Option<Arc<Broker>>,
    audit: Option<Arc<AuditStore>>,
    gate: Option<Arc<Gatekeeper>>,
    diagnostics: Arc<mono_core::diagnostics::DiagnosticsCache>,
    linear: Option<LinearAccess>,
    slack: Option<mono_agents::rpc::server::SlackAccess>,
}

fn start_rpc(
    socket: PathBuf,
    db: Option<PathBuf>,
    git: Git,
    bus: Bus,
    services: Services,
) -> anyhow::Result<Rpc> {
    let db = db.context(format!(
        "no store path: set HOME or {}",
        store::location::DB_ENV
    ))?;
    let store = mono_core::store::Store::open(&db)?;
    let embedder = mono_agents::embed::Shared::default();
    let server = Server::bind(Config {
        socket,
        store: Arc::new(Mutex::new(store)),
        git,
        bus,
        limits: Limits::default(),
        broker: services.broker,
        audit: services.audit,
        gate: services.gate,
    })?
    .with_embedder(embedder.clone())
    .with_diagnostics(services.diagnostics);
    let server = match services.linear {
        Some(access) => server.with_linear(access),
        None => server,
    };
    let server = match services.slack {
        Some(access) => server.with_slack(access),
        None => server,
    };
    let vectors = mono_agents::embed::index::Indexer::start(&db, embedder)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("mono-rpc")
        .enable_all()
        .build()?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    runtime.spawn(async move {
        let until = async {
            let _ = stopped.await;
        };
        if let Err(e) = server.run(until).await {
            tracing::warn!("rpc server stopped: {e}");
        }
    });
    Ok(Rpc {
        runtime: Some(runtime),
        stop: Some(stop),
        vectors,
    })
}

const KEYRING_WAIT: Duration = Duration::from_secs(3);

fn lazy_vault(
    db: Option<PathBuf>,
    keyring: Box<dyn Keyring>,
    wait: Duration,
    slot: &VaultSlot,
) -> LazyVault {
    let at = db.clone();
    let lazy = LazyVault::new(slot.clone(), wait, move || {
        let db = db.ok_or("vault: no store path")?;
        open_vault(&db, &*keyring)
    });
    if let Some(at) = at {
        let opens = lazy.clone();
        secrets::install_opener(
            &at,
            Arc::new(move || {
                let _ = opens.open();
            }),
        );
    }
    lazy
}

fn open_vault(db: &Path, keyring: &dyn Keyring) -> Result<Arc<Vault>, String> {
    if let Some(dir) = db.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("vault: data dir: {e}"))?;
    }
    let vault = Arc::new(Vault::open(db, keyring).map_err(|e| format!("vault open: {e}"))?);
    vault
        .install(db)
        .map_err(|e| format!("vault migrate: {e}"))?;
    Ok(vault)
}

fn home_mask(home: Option<&std::ffi::OsStr>) -> mono_core::redact::Home {
    home.and_then(std::ffi::OsStr::to_str)
        .map(mono_core::redact::Home::new)
        .unwrap_or_default()
}

fn broker_config(launch: &Launch) -> broker::Config {
    let text = |v: &Option<OsString>| v.clone().and_then(|v| v.into_string().ok());
    let mut env = vec![("PATH".to_owned(), text(&launch.path).unwrap_or_default())];
    let home = text(&launch.home).filter(|h| Path::new(h).is_absolute());
    if let Some(h) = &home {
        env.push(("HOME".to_owned(), h.clone()));
    }
    env.push(("LC_ALL".to_owned(), "C.UTF-8".to_owned()));
    broker::Config {
        env,
        cwd: home.map_or_else(|| PathBuf::from("/"), PathBuf::from),
        limits: broker::Limits::default(),
        secret_dir: broker::secret_dir(launch.runtime_dir.as_deref(), &launch.temp_dir),
    }
}

fn open_audit(db: Option<&Path>, bus: &Bus) -> Option<Arc<AuditStore>> {
    let path = db?.with_file_name("audit.db");
    AuditStore::open(&path, Some(bus.clone()))
        .map(Arc::new)
        .map_err(|e| tracing::warn!("no audit archive: {e}"))
        .ok()
}

fn fill_audit_repos(db: &Path, audit: &AuditStore) -> Result<usize, String> {
    let store = mono_core::store::Store::open(db).map_err(mono_core::err::text)?;
    let pairs =
        mono_core::store::sessions::repo_pairs(store.conn()).map_err(mono_core::err::text)?;
    audit.backfill_repos(pairs).map_err(mono_core::err::text)
}

fn prepare_redaction() {
    let spawned = std::thread::Builder::new()
        .name("mono-redact-prepare".into())
        .spawn(|| {
            let n = mono_core::redact::prepare();
            tracing::info!(rules = n, "redaction rules compiled");
        });
    if let Err(e) = spawned {
        tracing::warn!("redaction rules not prepared ahead: {e}");
    }
}

fn backfill_audit_repos(db: Option<PathBuf>, audit: Arc<AuditStore>) {
    let Some(db) = db else { return };
    let spawned = std::thread::Builder::new()
        .name("mono-audit-backfill".into())
        .spawn(move || match fill_audit_repos(&db, &audit) {
            Ok(n) => tracing::info!("audit: repo filled on {n} rows"),
            Err(e) => tracing::warn!("audit repo backfill skipped: {e}"),
        });
    if let Err(e) = spawned {
        tracing::warn!("audit repo backfill not started: {e}");
    }
}

fn proxy_runtime() -> Option<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("mono-proxy")
        .enable_all()
        .build()
        .map_err(|e| tracing::warn!("no egress proxy runtime: {e}"))
        .ok()
}

fn start_sync(db: Option<&Path>, exe: Option<&Path>) {
    let Some(data) = db.and_then(Path::parent) else {
        return;
    };
    let Some(binary) = exe.map(mono_sync::local::binary_beside) else {
        return;
    };
    for (dir, started) in mono_sync::local::start_all(data, &binary, db) {
        match started {
            Ok(s) => tracing::info!(dir = %dir.display(), "sync client: {s:?}"),
            Err(e) => tracing::warn!(dir = %dir.display(), "sync client not started: {e}"),
        }
    }
}

fn backfill_events(db: Option<PathBuf>, home: mono_core::redact::Home) {
    let Some(db) = db else { return };
    let spawned = std::thread::Builder::new()
        .name("mono-events-backfill".into())
        .spawn(move || {
            let filled = mono_core::store::Store::open(&db)
                .map_err(|e| format!("{e:#}"))
                .and_then(|s| {
                    let now = time::OffsetDateTime::now_utc();
                    mono_core::store::events::lines::backfill(&s, &home, now)
                        .map_err(mono_core::err::text)
                });
            match filled {
                Ok(d) if d.events > 0 => {
                    tracing::info!(
                        sessions = d.sessions,
                        events = d.events,
                        "events back-filled"
                    );
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("event back-fill skipped: {e}"),
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("event back-fill not started: {e}");
    }
}

fn backfill_profiles(
    db: Option<&Path>,
    home: &mono_agents::harness::profiles::Home,
) -> Result<usize, String> {
    use mono_core::settings::AgentSettings;
    let db = db.ok_or("no store path")?;
    let s = Settings::open_at(db).map_err(|e| format!("settings: {e:#}"))?;
    let lines = AgentSettings::profiles(&s).map_err(mono_core::err::text)?;
    let default = AgentSettings::default_profile(&s).map_err(mono_core::err::text)?;
    let done = s.with_store(|store| {
        mono_agents::harness::profiles::backfill(store, &lines, Some(&default), home)
    });
    let done = done.map_err(mono_core::err::text)?;
    Ok(done.sessions + done.rows)
}

fn proxy_resolver(db: Option<PathBuf>) -> Arc<Resolve> {
    Arc::new(move |root: &Path| {
        let db = db
            .as_deref()
            .ok_or("no store path for the audit settings")?;
        let s = Settings::open_at(db).map_err(|e| format!("settings: {e:#}"))?;
        let (id, audit) = SessionAudit::for_project(&s, root).map_err(mono_core::err::text)?;
        Ok((id.map(|r| r.0.to_string()), audit))
    })
}

fn prefill_upstream(db: Option<&Path>, inherited: Option<&str>) -> Result<bool, String> {
    let Some(db) = db else {
        return Ok(false);
    };
    let s = Settings::open_at(db).map_err(|e| format!("{e:#}"))?;
    SessionAudit::prefill_upstream(&s, inherited).map_err(mono_core::err::text)
}

#[derive(Debug, Default, PartialEq)]
struct Boot {
    level: LogLevel,
    audit: AuditSettings,
    error: Option<String>,
}

fn read_boot(db: Option<&Path>) -> Boot {
    let Some(db) = db else {
        return Boot::default();
    };
    let s = match Settings::open_at(db) {
        Ok(s) => s,
        Err(e) => {
            return Boot {
                error: Some(format!("settings not read at boot: {e:#}")),
                ..Boot::default()
            };
        }
    };
    let mut errors = Vec::new();
    let mut keep = |e: mono_core::settings::Error| errors.push(e.to_string());
    let level = GeneralSettings::log_level(&s).unwrap_or_else(|e| {
        keep(e);
        LogLevel::default()
    });
    let audit = AuditSettings::load(&s).unwrap_or_else(|e| {
        keep(e);
        AuditSettings::default()
    });
    Boot {
        level,
        audit,
        error: (!errors.is_empty()).then(|| errors.join("; ")),
    }
}

fn store_drift(store: &Store) -> Vec<String> {
    store
        .drift()
        .unwrap_or_else(|e| vec![format!("not compared: {e:#}")])
}

fn warn_on_drift(db: Option<&Path>) {
    let Some(db) = db else {
        return;
    };
    match Store::open(db) {
        Ok(store) => {
            for line in store_drift(&store) {
                tracing::warn!(path = %db.display(), "store schema drift: {line}");
            }
        }
        Err(e) => tracing::info!(path = %db.display(), "no store to compare: {e:#}"),
    }
}

fn claim_store(db: Option<&Path>, now: time::OffsetDateTime) -> Option<instance::Claim> {
    let claim = match instance::claim(db?, now) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("store not claimed, crashed sessions left open: {e}");
            return None;
        }
    };
    match &claim.swept {
        Swept::Closed(0) => {}
        Swept::Closed(rows) => tracing::info!(rows, "crashed sessions closed as interrupted"),
        Swept::Shared => tracing::info!("another app shares the store: no sweep"),
        Swept::Failed(e) => tracing::warn!("crashed sessions left open: {e}"),
    }
    if !claim.held {
        tracing::warn!("store claim not held: a later app may close these sessions");
    }
    Some(claim)
}

fn retain_all(audit: &AuditStore, days: u16, now: time::OffsetDateTime) -> usize {
    if days == 0 {
        return 0;
    }
    match audit.retain_all(u32::from(days), now) {
        Ok(done) => done.rows,
        Err(e) => {
            tracing::warn!("audit retention failed: {e}");
            0
        }
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => mono_core::logging::fatal(&e),
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the binary's main blocks on the helper's runtime"
)]
fn run() -> anyhow::Result<()> {
    let mut env = environment::read();
    let (zone, warning) = mono_core::zone::LocalZone::system();
    let command = parse(std::mem::take(&mut env.args)).map_err(anyhow::Error::msg)?;
    let login = matches!(command, Command::App(_))
        .then(|| login_path::import(env.launch.shell.as_deref(), &env.launch.search_path()));
    if let Some(login_path::Outcome::Imported { path, .. }) = &login {
        env.launch.path = Some(path.clone());
    }
    let db = store::location::default_path(
        env.db.take(),
        env.launch.data_home.clone(),
        env.launch.home.clone(),
    );
    let log_mask = mono_core::logging::LiveMask::default();
    let boot = if matches!(command, Command::App(_)) {
        let boot = read_boot(db.as_deref());
        let dir = logfile::dir(env.state_home.take(), env.launch.home.clone());
        let file = dir.map(|d| {
            Arc::new(logfile::Daily::new(
                &d,
                zone.clone(),
                time::OffsetDateTime::now_utc,
            ))
        });
        logfile::init_app(file, boot.level, env.rust_log.as_deref(), &log_mask);
        boot
    } else {
        logfile::init_helper(env.rust_log.as_deref());
        Boot::default()
    };
    if let Some(warning) = warning {
        tracing::warn!("{warning}");
    }
    match login {
        Some(login_path::Outcome::Failed(e)) => tracing::warn!("login shell PATH: {e}"),
        Some(login_path::Outcome::Imported { added, .. }) => {
            tracing::info!(added, "login shell PATH imported");
        }
        Some(login_path::Outcome::Skipped(why)) => tracing::info!("login shell PATH: {why}"),
        None => {}
    }
    if let Some(e) = &boot.error {
        tracing::warn!("{e}");
    }
    let runtime_dir = env.launch.runtime_dir.clone();
    let socket = socket_path(runtime_dir.clone());
    let injected = env.socket.take();
    let session_env = env
        .session
        .take()
        .and_then(|s| s.into_string().ok())
        .filter(|s| is_uuid(s));
    let proof = env.proof.take();
    match command {
        Command::ExecClean(argv) => {
            let argv: Vec<OsString> = argv.into_iter().map(OsString::from).collect();
            anyhow::bail!("{}", mono_agents::harness::clean::exec(&argv))
        }
        Command::ToolExec(w) => {
            run_tool_exec(session_socket(injected, runtime_dir), &w, proof.as_ref())
        }
        Command::ToolHeaders(w) => {
            let socket = session_socket(injected, runtime_dir).map_err(anyhow::Error::msg)?;
            let pairs = wrap::reveal(&socket, &w, proof.as_ref()).map_err(anyhow::Error::msg)?;
            std::io::stdout().write_all(wrap::headers_json(&pairs).as_bytes())?;
            Ok(())
        }
        Command::App(mut paths) => {
            if socket.as_deref().is_ok_and(show_running) {
                tracing::info!("monochrome is already running: its window is shown");
                return Ok(());
            }
            paths.extend(env.repo.take());
            prepare_redaction();
            warn_on_drift(db.as_deref());
            let claim = claim_store(db.as_deref(), time::OffsetDateTime::now_utc());
            let bus = Bus::new();
            let keyring = Box::new(EntryKeyring::os());
            let vault = lazy_vault(db.clone(), keyring, KEYRING_WAIT, &VaultSlot::default());
            match prefill_upstream(db.as_deref(), env.engineer_upstream()) {
                Ok(true) => tracing::info!("api.upstream set from {BASE_URL_ENV}"),
                Ok(false) => {}
                Err(e) => tracing::warn!("api.upstream not prefilled: {e}"),
            }
            let proxies = proxy_runtime();
            let approvals = approvals();
            let home = env.launch.home.clone();
            let config = broker_config(&env.launch);
            match broker::sweep_secret_files(&config.secret_dir) {
                0 => {}
                n => tracing::info!(n, "stale secret files of a crashed run removed"),
            }
            let audit = open_audit(db.as_deref(), &bus);
            if let Some(a) = &audit {
                backfill_audit_repos(db.clone(), a.clone());
            }
            let asks = approvals.secrets.clone();
            let mut broker = Broker::new(vault.clone(), approvals.secrets, config);
            if let Some(a) = &audit {
                broker = broker.with_audit(a.clone());
            }
            let gate = Gatekeeper::new(audit.clone()).with_home(home_mask(home.as_deref()));
            let gate = match &proxies {
                Some(rt) => gate.with_proxy(Arc::new(
                    Hub::new(
                        rt.handle().clone(),
                        audit.clone(),
                        proxy_resolver(db.clone()),
                    )
                    .with_vault(vault),
                )),
                None => gate,
            };
            let gate = Arc::new(gate);
            log_mask.install(gate.log_source());
            if let Some(a) = audit.clone() {
                let days = boot.audit.retention_days;
                let spawned = std::thread::Builder::new()
                    .name("mono-retention".into())
                    .spawn(move || {
                        let now = time::OffsetDateTime::now_utc();
                        let rows = retain_all(&a, days, now);
                        tracing::info!(rows, days, "audit retention applied");
                    });
                if let Err(e) = spawned {
                    tracing::warn!("audit retention not started: {e}");
                }
            }
            let profile_home =
                mono_agents::harness::profiles::Home::from_env(env.launch.home.clone());
            match backfill_profiles(db.as_deref(), &profile_home) {
                Ok(0) => {}
                Ok(n) => tracing::info!(n, "profile filled on old rows"),
                Err(e) => tracing::warn!("profile backfill skipped: {e}"),
            }
            backfill_events(db.clone(), home_mask(home.as_deref()));
            start_sync(db.as_deref(), env.launch.exe.as_deref());
            let diagnostics = Arc::new(mono_core::diagnostics::DiagnosticsCache::new());
            let agents =
                mono_ui::AgentWiring::new(Some(gate.clone()), audit.clone(), socket.clone().ok())
                    .with_home(profile_home)
                    .with_launch(env.launch.clone())
                    .with_approvals(approvals.inbox)
                    .with_db(db.clone())
                    .with_diagnostics(diagnostics.clone());
            let path_env = env.launch.search_path();
            let linear = db.clone().map(|store| LinearAccess {
                client: Arc::new(move || connect::client_with(&store)),
                path_env: path_env.clone(),
                temp_dir: env.launch.temp_dir.clone(),
                zone: zone.clone(),
            });
            let services = Services {
                broker: Some(Arc::new(broker)),
                audit: audit.clone(),
                gate: Some(gate),
                diagnostics,
                linear,
                slack: Some(mono_agents::rpc::server::SlackAccess {
                    endpoint: mono_agents::slack::DEFAULT_ENDPOINT.to_owned(),
                    asks,
                    timeout: mono_agents::broker::APPROVAL_TIMEOUT,
                }),
            };
            let rpc = socket
                .map_err(anyhow::Error::msg)
                .and_then(|s| start_rpc(s, db, Git::locate_in(&path_env)?, bus.clone(), services));
            if let Err(e) = &rpc {
                tracing::warn!("no rpc socket: {e:#}");
            }
            let agents = match &rpc {
                Ok(r) => agents.with_vectors(r.vectors.handle()),
                Err(_) => agents,
            };
            let ran = mono_ui::run(bus, paths, zone, agents);
            let left = mono_agents::harness::delta::drain_all(Duration::from_secs(2));
            if left > 0 {
                tracing::warn!(left, "session events not all written at exit");
            }
            drop(rpc);
            drop(claim);
            if let Some(rt) = proxies {
                rt.shutdown_timeout(Duration::from_secs(1));
            }
            if let Some(a) = &audit
                && !a.close()
            {
                tracing::warn!("the audit queue was not fully written at exit");
            }
            ran
        }
        Command::Call(call) => {
            let socket = socket.map_err(anyhow::Error::msg)?;
            let out = run_call(&socket, &resolve(call)).map_err(anyhow::Error::msg)?;
            if !out.is_empty() {
                writeln!(std::io::stdout().lock(), "{out}")?;
            }
            Ok(())
        }
        Command::Mcp(session) => {
            let socket = socket.map_err(anyhow::Error::msg)?;
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(run_mcp(socket, session.or(session_env), proof))
        }
        Command::Pending(word) => {
            anyhow::bail!("`{word}` is not implemented yet")
        }
    }
}

mod environment;
mod logfile;
mod login_path;

#[cfg(test)]
mod tests;
