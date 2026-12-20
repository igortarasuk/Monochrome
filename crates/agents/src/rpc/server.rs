use mono_core::store::profiles::Profiled;
use std::future::Future;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mono_core::domain::{
    Author, InfraNode, InfraNodeId, Provenance, Repo, RepoId, SessionId, Skill, SkillId,
    SkillSource, Stage, Task, TaskId, TaskSource, Workstream, WorkstreamId,
};
use mono_core::events::{Bus, Event};
use mono_core::memory::Audience;
use mono_core::rules::stage::{Evidence, Note, can_transition};
use mono_core::store::{Store, infra, repos, sessions, skill_review, skills, tasks, workstreams};
use mono_git::run::Git;
use mono_git::service::workstreams::{Error as BranchError, create_branch_for_task};
use mono_git::snapshot::snapshot;
use mono_git::state::HeadState;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tracing::Instrument as _;

use super::proto::{self, MAX_LINE, PROTOCOL, RpcError};
use crate::audit::{AuditStore, Filters};
use crate::broker::{self, Broker, Revealed, RunRequest};
use crate::policy::Gatekeeper;
use caller::Caller;
pub use linear_tools::{LinearAccess, LinearClient};
pub use slack_tools::SlackAccess;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_line: usize,
    pub idle: Duration,
    pub connections: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_line: MAX_LINE,
            idle: Duration::from_secs(60),
            connections: 16,
        }
    }
}

pub struct Config {
    pub socket: PathBuf,
    pub store: Arc<Mutex<Store>>,
    pub git: Git,
    pub bus: Bus,
    pub limits: Limits,
    pub broker: Option<Arc<Broker>>,
    pub audit: Option<Arc<AuditStore>>,
    pub gate: Option<Arc<Gatekeeper>>,
}

#[derive(Debug, thiserror::Error)]
pub enum BindError {
    #[error("another monochrome is serving {0}")]
    Live(PathBuf),
    #[error("{0} exists and is not a socket; not replacing it")]
    NotSocket(PathBuf),
    #[error("socket {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

pub struct Server {
    listener: std::os::unix::net::UnixListener,
    guard: SocketGuard,
    state: Arc<State>,
    limits: Limits,
}

pub(super) struct State {
    store: Arc<Mutex<Store>>,
    git: Git,
    bus: Bus,
    broker: Option<Arc<Broker>>,
    audit: Option<Arc<AuditStore>>,
    pub(super) gate: Option<Arc<Gatekeeper>>,
    pub(super) embedder: crate::embed::Shared,
    pub(super) diagnostics: Option<Arc<mono_core::diagnostics::DiagnosticsCache>>,
    pub(super) linear: Option<LinearAccess>,
    pub(super) slack: Option<SlackAccess>,
}

struct SocketGuard {
    path: PathBuf,
    inode: u64,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        let ours = std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.ino() == self.inode);
        if ours && let Err(e) = std::fs::remove_file(&self.path) {
            tracing::warn!(path = %self.path.display(), "socket not removed: {e}");
        }
    }
}

const PROBE: Duration = Duration::from_millis(500);

fn probe(path: &Path, wait: Duration) -> io::Result<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let target = path.to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(std::os::unix::net::UnixStream::connect(&target).map(drop));
    });
    rx.recv_timeout(wait).unwrap_or(Ok(()))
}

fn clear_stale(path: &Path) -> Result<(), BindError> {
    let io = |source| BindError::Io {
        path: path.to_owned(),
        source,
    };
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io(e)),
        Ok(m) if !m.file_type().is_socket() => return Err(BindError::NotSocket(path.to_owned())),
        Ok(_) => {}
    }
    match probe(path, PROBE) {
        Ok(()) => Err(BindError::Live(path.to_owned())),
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            tracing::info!(path = %path.display(), "replacing a stale socket");
            std::fs::remove_file(path).map_err(io)
        }
        Err(e) => Err(io(e)),
    }
}

impl Server {
    pub fn bind(config: Config) -> Result<Self, BindError> {
        let path = config.socket;
        clear_stale(&path)?;
        let io = |source| BindError::Io {
            path: path.clone(),
            source,
        };
        let listener = std::os::unix::net::UnixListener::bind(&path).map_err(io)?;
        let guard = SocketGuard {
            inode: std::fs::symlink_metadata(&path).map_err(io)?.ino(),
            path: path.clone(),
        };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(io)?;
        listener.set_nonblocking(true).map_err(io)?;
        Ok(Self {
            listener,
            guard,
            state: Arc::new(State {
                store: config.store,
                git: config.git,
                bus: config.bus,
                broker: config.broker,
                audit: config.audit,
                gate: config.gate,
                embedder: crate::embed::Shared::default(),
                diagnostics: None,
                linear: None,
                slack: None,
            }),
            limits: config.limits,
        })
    }

    #[must_use]
    pub fn with_embedder(mut self, embedder: crate::embed::Shared) -> Self {
        if let Some(state) = Arc::get_mut(&mut self.state) {
            state.embedder = embedder;
        }
        self
    }

    #[must_use]
    pub fn with_diagnostics(
        mut self,
        cache: Arc<mono_core::diagnostics::DiagnosticsCache>,
    ) -> Self {
        if let Some(state) = Arc::get_mut(&mut self.state) {
            state.diagnostics = Some(cache);
        }
        self
    }

    #[must_use]
    pub fn with_linear(mut self, access: LinearAccess) -> Self {
        if let Some(state) = Arc::get_mut(&mut self.state) {
            state.linear = Some(access);
        }
        self
    }

    #[must_use]
    pub fn with_slack(mut self, access: SlackAccess) -> Self {
        if let Some(state) = Arc::get_mut(&mut self.state) {
            state.slack = Some(access);
        }
        self
    }

    pub async fn run(self, shutdown: impl Future<Output = ()>) -> io::Result<()> {
        let Self {
            listener,
            guard,
            state,
            limits,
        } = self;
        let listener = tokio::net::UnixListener::from_std(listener)?;
        let own = own_uid()?;
        let slots = Arc::new(Semaphore::new(limits.connections));
        let mut conns = JoinSet::new();
        tokio::pin!(shutdown);
        loop {
            let accepted = tokio::select! {
                () = &mut shutdown => break,
                accepted = listener.accept() => accepted,
            };
            while conns.try_join_next().is_some() {}
            let stream = match accepted {
                Ok((stream, _)) => stream,
                Err(e) => {
                    tracing::warn!("rpc accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let peer = stream.peer_cred().ok().map(|c| c.uid());
            if !peer_allowed(peer, own) {
                tracing::warn!(?peer, "rpc connection from another user refused");
                continue;
            }
            match slots.clone().try_acquire_owned() {
                Ok(slot) => conns.spawn(serve(stream, state.clone(), limits, slot)),
                Err(_) => conns.spawn(busy(stream)),
            };
        }
        conns.shutdown().await;
        drop(guard);
        Ok(())
    }
}

fn own_uid() -> io::Result<u32> {
    let (a, _b) = UnixStream::pair()?;
    Ok(a.peer_cred()?.uid())
}

fn peer_allowed(peer: Option<u32>, own: u32) -> bool {
    peer == Some(own)
}

async fn busy(mut stream: UnixStream) {
    let reply = proto::encode_response(
        &Value::Null,
        &Err(RpcError::internal("too many connections")),
    );
    let _ = stream.write_all(&reply).await;
}

#[derive(Debug)]
enum LineError {
    TooLong,
    Io,
}

async fn read_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    cap: usize,
) -> Result<Option<Vec<u8>>, LineError> {
    let mut line = Vec::new();
    loop {
        let buf = reader.fill_buf().await.map_err(|_| LineError::Io)?;
        if buf.is_empty() {
            return Ok((!line.is_empty()).then_some(line));
        }
        let (take, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (i, true),
            None => (buf.len(), false),
        };
        if line.len() + take > cap {
            return Err(LineError::TooLong);
        }
        line.extend_from_slice(&buf[..take]);
        reader.consume(take + usize::from(done));
        if done {
            return Ok(Some(line));
        }
    }
}

async fn serve(stream: UnixStream, state: Arc<State>, limits: Limits, _slot: OwnedSemaphorePermit) {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    loop {
        let line = match tokio::time::timeout(limits.idle, read_line(&mut reader, limits.max_line))
            .await
        {
            Ok(Ok(Some(line))) => line,
            Ok(Err(LineError::TooLong)) => {
                let why = format!("line longer than {} bytes", limits.max_line);
                let reply =
                    proto::encode_response(&Value::Null, &Err(RpcError::invalid_request(&why)));
                let _ = tokio::time::timeout(limits.idle, write.write_all(&reply)).await;
                return;
            }
            Ok(Ok(None) | Err(LineError::Io)) | Err(_) => return,
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let gone = Arc::new(AtomicBool::new(false));
        let work = handle(&state, &line, gone.clone());
        tokio::pin!(work);
        let reply = tokio::select! {
            reply = &mut work => reply,
            () = hangup(&mut reader) => {
                gone.store(true, Ordering::SeqCst);
                work.await
            }
        };
        match tokio::time::timeout(limits.idle, write.write_all(&reply)).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) | Err(_) => return,
        }
    }
}

async fn hangup<R: AsyncBufRead + Unpin>(reader: &mut R) {
    if matches!(reader.fill_buf().await, Ok(b) if !b.is_empty()) {
        std::future::pending::<()>().await;
    }
}

async fn handle(state: &Arc<State>, line: &[u8], gone: Arc<AtomicBool>) -> Zeroizing<Vec<u8>> {
    let (id, outcome) = match proto::parse_request(line) {
        Ok(req) => (req.id, dispatch(state, &req.method, req.params, gone).await),
        Err((id, e)) => (id, Err(e)),
    };
    match outcome {
        Ok(Answer::Json(v)) => Zeroizing::new(proto::encode_response(&id, &Ok(v))),
        Ok(Answer::Revealed { name, value }) => reveal_line(&id, &name, &value),
        Err(e) => Zeroizing::new(proto::encode_response(&id, &Err(e))),
    }
}

enum Answer {
    Json(Value),
    Revealed { name: String, value: Revealed },
}

fn reveal_capacity(id: &[u8], name: &[u8], value: &str) -> usize {
    64 + id.len() + name.len() + value.len() * 6
}

fn reveal_line(id: &Value, name: &str, value: &Revealed) -> Zeroizing<Vec<u8>> {
    let id = id.to_string().into_bytes();
    let name = Value::from(name).to_string().into_bytes();
    let mut out = Zeroizing::new(Vec::with_capacity(reveal_capacity(
        &id,
        &name,
        value.expose(),
    )));
    out.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":");
    out.extend_from_slice(&id);
    out.extend_from_slice(b",\"result\":{\"name\":");
    out.extend_from_slice(&name);
    out.extend_from_slice(b",\"value\":");
    if serde_json::to_writer(&mut *out, value.expose()).is_err() {
        out.clear();
        let e = RpcError::internal("the value could not be encoded");
        return Zeroizing::new(proto::encode_response(&Value::Null, &Err(e)));
    }
    out.extend_from_slice(b"}}\n");
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Version,
    TaskGet,
    TaskList,
    TaskChildren,
    TaskNote,
    TaskStage,
    TaskCreateChild,
    GitState,
    GitBranchForTask,
    SkillList,
    SkillGet,
    SkillPropose,
    InfraFind,
    InfraGet,
    InfraUpsert,
    InfraTools,
    InfraCall,
    SessionStart,
    SessionWait,
    SessionResult,
    ReportAppend,
    SecretList,
    SecretRun,
    SecretReveal,
    AuditSearch,
    AuditExplain,
    NoteWrite,
    MemorySearch,
    CodeSearch,
    CodeCalls,
    CodeNote,
    LintReport,
    LinearCatalog,
    LinearSprint,
    LinearIssue,
    LinearCreate,
    LinearUpdate,
    LinearStart,
    LinearClose,
    LinearComment,
    LinearTag,
    LinearPlan,
    LinearHygiene,
    SlackRead,
    SlackPost,
    AppQuick,
    AppShow,
}

fn route(name: &str) -> Option<Route> {
    Some(match name {
        "version" => Route::Version,
        "task.get" => Route::TaskGet,
        "task.list" => Route::TaskList,
        "task.children" => Route::TaskChildren,
        "task.note" => Route::TaskNote,
        "task.stage" => Route::TaskStage,
        "task.create_child" => Route::TaskCreateChild,
        "git.state" => Route::GitState,
        "git.branch_for_task" => Route::GitBranchForTask,
        "skill.list" => Route::SkillList,
        "skill.get" => Route::SkillGet,
        "skill.propose" => Route::SkillPropose,
        "infra.find" => Route::InfraFind,
        "infra.get" => Route::InfraGet,
        "infra.upsert" => Route::InfraUpsert,
        "infra.tools" => Route::InfraTools,
        "infra.call" => Route::InfraCall,
        "session.start" => Route::SessionStart,
        "session.wait" => Route::SessionWait,
        "session.result" => Route::SessionResult,
        "report.append" => Route::ReportAppend,
        "secret.list" => Route::SecretList,
        "secret.run" => Route::SecretRun,
        "secret.reveal" => Route::SecretReveal,
        "audit.search" => Route::AuditSearch,
        "audit.explain" => Route::AuditExplain,
        "note.write" => Route::NoteWrite,
        "memory.search" => Route::MemorySearch,
        "code.search" => Route::CodeSearch,
        "code.calls" => Route::CodeCalls,
        "code.note" => Route::CodeNote,
        "lint.report" => Route::LintReport,
        "linear.catalog" => Route::LinearCatalog,
        "linear.sprint" => Route::LinearSprint,
        "linear.issue" => Route::LinearIssue,
        "linear.create" => Route::LinearCreate,
        "linear.update" => Route::LinearUpdate,
        "linear.start" => Route::LinearStart,
        "linear.close" => Route::LinearClose,
        "linear.comment" => Route::LinearComment,
        "linear.tag" => Route::LinearTag,
        "linear.plan" => Route::LinearPlan,
        "linear.hygiene" => Route::LinearHygiene,
        "slack.read" => Route::SlackRead,
        "slack.post" => Route::SlackPost,
        "app.quick" => Route::AppQuick,
        "app.show" => Route::AppShow,
        _ => return None,
    })
}

async fn dispatch(
    state: &Arc<State>,
    name: &str,
    mut params: Map<String, Value>,
    gone: Arc<AtomicBool>,
) -> Result<Answer, RpcError> {
    let spec = proto::method(name).ok_or_else(RpcError::method_not_found)?;
    proto::check_params(spec, &params)?;
    let caller = caller::verify(spec, &mut params)?;
    let Some(route) = route(spec.name) else {
        return Err(RpcError::not_implemented(spec.name));
    };
    let span = caller.span();
    let work = async {
        match route {
            Route::SecretReveal => reveal(state, caller, &params).await,
            Route::SecretRun => secret_run(state, caller, &params, gone)
                .await
                .map(Answer::Json),
            _ => routed(state, route, caller, params).await.map(Answer::Json),
        }
    };
    work.instrument(span).await
}

async fn secret_run(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
    gone: Arc<AtomicBool>,
) -> Result<Value, RpcError> {
    let req = RunRequest {
        name: field(p, "name")?,
        env_var: field(p, "env_var")?,
        argv: field(p, "argv")?,
        as_file: field::<Option<bool>>(p, "as_file")?.unwrap_or(false),
    };
    let (broker, caller) = secret_caller(state, who).await?;
    blocking(move || broker.run(&req, &caller, &gone).map_err(broker_error)).await
}

async fn reveal(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Answer, RpcError> {
    let name: String = field(p, "name")?;
    let into: Option<String> = field(p, "into")?;
    let (broker, caller) = secret_caller(state, who).await?;
    let shown = tokio::task::spawn_blocking(mono_core::logging::inherit(move || {
        let value = broker
            .reveal_into(&name, &caller, into.as_deref())
            .map_err(broker_error)?;
        Ok::<_, RpcError>(Answer::Revealed { name, value })
    }))
    .await
    .map_err(panicked)??;
    Ok(shown)
}

async fn routed(
    state: &Arc<State>,
    route: Route,
    who: Caller,
    params: Map<String, Value>,
) -> Result<Value, RpcError> {
    let p = &params;
    let bus = state.bus.clone();
    let session = who.session();
    match route {
        Route::Version => Ok(json!({"protocol": PROTOCOL, "app": env!("CARGO_PKG_VERSION")})),
        Route::TaskGet => {
            let id: TaskId = field(p, "id")?;
            with_store(state, move |s| Ok(tasks::get(s.conn(), id)?)).await
        }
        Route::TaskList => with_store(state, |s| Ok(tasks::list(s.conn())?)).await,
        Route::TaskChildren => {
            let id: TaskId = field(p, "id")?;
            with_store(state, move |s| Ok(tasks::children(s.conn(), id)?)).await
        }
        Route::TaskStage => {
            let a = StageArgs {
                workstream: field(p, "workstream")?,
                stage: field(p, "stage")?,
                note: field(p, "note")?,
            };
            with_store(state, move |s| {
                let w = set_stage(s, who, a)?;
                bus.publish(Event::TaskChanged(w.task));
                Ok(w)
            })
            .await
        }
        Route::TaskCreateChild => {
            let a = ChildArgs {
                parent: field(p, "parent")?,
                title: field(p, "title")?,
                purpose: field(p, "purpose")?,
            };
            with_store(state, move |s| {
                let t = create_child(s, a)?;
                bus.publish(Event::TaskChanged(t.id));
                if let Some(parent) = t.parent {
                    bus.publish(Event::TaskChanged(parent));
                }
                Ok(t)
            })
            .await
        }
        Route::GitState => {
            let text: String = field(p, "repo")?;
            let repo = with_store(state, move |s| resolve_repo(s, &text)).await?;
            let repo: Repo = serde_json::from_value(repo).map_err(internal)?;
            let git = state.git.clone();
            blocking(move || git_state(&git, &repo)).await
        }
        Route::GitBranchForTask => {
            let a = BranchArgs {
                task: field(p, "task")?,
                repo: field(p, "repo")?,
                name: field(p, "name")?,
                from: field(p, "from")?,
            };
            let git = state.git.clone();
            with_store(state, move |s| branch_for_task(s, &git, a)).await
        }
        Route::SkillList => with_store(state, move |s| listed_skills(s, session)).await,
        Route::SkillGet => {
            let name: String = field(p, "name")?;
            let repo: Option<RepoId> = field(p, "repo")?;
            with_store(state, move |s| skill_named(s, repo, session, &name)).await
        }
        Route::SkillPropose => {
            let a = ProposeArgs {
                name: field(p, "name")?,
                body: field(p, "body")?,
                sources: field(p, "sources")?,
                repo: field(p, "repo")?,
                audience: field(p, "audience")?,
            };
            with_store(state, move |s| propose_as(s, a, session)).await
        }
        Route::InfraFind => {
            let query: String = field(p, "query")?;
            with_store(state, move |s| Ok(infra::find(s.conn(), &query)?)).await
        }
        Route::InfraGet => {
            let id: InfraNodeId = field(p, "id")?;
            with_store(state, move |s| Ok(infra::get(s.conn(), id)?)).await
        }
        Route::InfraUpsert => {
            let node: InfraNode = field(p, "node")?;
            with_store(state, move |s| upsert(s, who, node)).await
        }
        Route::SecretList => {
            let (broker, caller) = secret_caller(state, who).await?;
            blocking(move || {
                let listed = broker.list(&caller).map_err(broker_error)?;
                Ok(json!({ "secrets": listed }))
            })
            .await
        }
        Route::SecretRun | Route::SecretReveal => {
            Err(RpcError::internal("secret calls have their own path"))
        }
        Route::AuditSearch | Route::AuditExplain => {
            let archive = state
                .audit
                .clone()
                .ok_or_else(|| RpcError::internal("the audit store is not open"))?;
            let filters: Option<Filters> = field(p, "filters")?;
            let filters = filters.unwrap_or_default();
            let text: String = if route == Route::AuditSearch {
                field(p, "query")?
            } else {
                field(p, "path")?
            };
            blocking(move || {
                let hits = if route == Route::AuditSearch {
                    archive.search(&text, &filters)
                } else {
                    archive.explain(&text, &filters)
                };
                hits.map_err(|e| RpcError::invalid_params(&e.to_string()))
            })
            .await
        }
        Route::InfraTools => ops_tools::infra_tools(state, who).await,
        Route::InfraCall => ops_tools::infra_call(state, who, p).await,
        Route::SessionStart => ops_tools::session_start(state, who, p).await,
        Route::SessionWait => ops_tools::session_wait(state, who, p).await,
        Route::SessionResult => ops_tools::session_result(state, who, p).await,
        Route::ReportAppend => ops_tools::report_append(state, who, p).await,
        Route::TaskNote => memory_tools::task_note(state, who, p).await,
        Route::NoteWrite => memory_tools::note_write(state, who, p).await,
        Route::MemorySearch => memory_tools::search(state, who, p).await,
        Route::CodeSearch => code_tools::search(state, who, p).await,
        Route::CodeCalls => code_tools::calls(state, who, p).await,
        Route::CodeNote => code_tools::note(state, who, p).await,
        Route::LintReport => lint_tools::report(state, who, p).await,
        Route::LinearCatalog => linear_tools::catalog(state).await,
        Route::LinearSprint => linear_tools::sprint(state, p).await,
        Route::LinearIssue => linear_tools::issue(state, p).await,
        Route::LinearCreate => linear_tools::create(state, who, p).await,
        Route::LinearUpdate => linear_tools::update(state, p).await,
        Route::LinearStart => linear_tools::start(state, p).await,
        Route::LinearClose => linear_tools::close(state, p).await,
        Route::LinearComment => linear_tools::comment(state, p).await,
        Route::LinearTag => linear_tools::tag(state, who, p).await,
        Route::LinearPlan => linear_tools::plan(state, who, p).await,
        Route::LinearHygiene => linear_tools::hygiene(state, who, p).await,
        Route::SlackRead => slack_tools::read(state, p).await,
        Route::SlackPost => slack_tools::post(state, who, p).await,
        Route::AppQuick => {
            let text: Option<String> = field(p, "text")?;
            bus.publish(Event::Quick(text.filter(|t| !t.trim().is_empty())));
            Ok(json!({"shown": true}))
        }
        Route::AppShow => {
            bus.publish(Event::Show);
            Ok(json!({"shown": true}))
        }
    }
}

async fn secret_caller(
    state: &Arc<State>,
    who: Caller,
) -> Result<(Arc<Broker>, broker::Caller), RpcError> {
    let broker = state
        .broker
        .clone()
        .ok_or_else(|| RpcError::internal("the secret broker is not running"))?;
    let store = state.store.clone();
    let caller = tokio::task::spawn_blocking(mono_core::logging::inherit(move || {
        resolve_caller(
            &store.lock().unwrap_or_else(PoisonError::into_inner),
            who.session(),
        )
    }))
    .await
    .map_err(panicked)??;
    Ok((broker, caller))
}

fn resolve_caller(s: &Store, session: Option<SessionId>) -> Result<broker::Caller, RpcError> {
    let Some(id) = session else {
        return Ok(broker::Caller::default());
    };
    if sessions::get(s.conn(), id)?.is_none() {
        return Err(RpcError::invalid_params("no such session"));
    }
    let repo = match sessions::repo_of(s.conn(), id)? {
        Some(r) => repos::get(s.conn(), r)?,
        None => None,
    };
    Ok(broker::Caller {
        session: Some(id),
        repo: repo.as_ref().map(|r| r.id),
        cwd: repo.map(|r| r.path),
        profile: mono_core::store::profiles::of_session(s.conn(), id)?,
    })
}

fn broker_error(e: broker::Error) -> RpcError {
    use broker::Error as E;
    match e {
        E::Unknown | E::Denied(_) | E::Shell(_) | E::NotRunnable(_) => {
            RpcError::refused(&e.to_string())
        }
        E::Invalid(why) => RpcError::invalid_params(why),
        E::NoVault | E::Vault(_) | E::Spawn(_) | E::Request(_) => internal(e),
    }
}

impl From<mono_core::store::Error> for RpcError {
    fn from(e: mono_core::store::Error) -> Self {
        RpcError::internal(&e.to_string())
    }
}

fn internal(e: impl std::fmt::Display) -> RpcError {
    RpcError::internal(&e.to_string())
}

fn panicked(_: tokio::task::JoinError) -> RpcError {
    RpcError::internal("the handler panicked")
}

fn field<T: DeserializeOwned>(params: &Map<String, Value>, name: &str) -> Result<T, RpcError> {
    if name == proto::SESSION || name == proto::TOKEN {
        return Err(RpcError::internal(
            "the session comes from the verified caller",
        ));
    }
    let value = params.get(name).cloned().unwrap_or(Value::Null);
    serde_json::from_value(value)
        .map_err(|_| RpcError::invalid_params(&format!("parameter `{name}` has the wrong shape")))
}

pub(super) async fn blocking<T, F>(f: F) -> Result<Value, RpcError>
where
    T: serde::Serialize,
    F: FnOnce() -> Result<T, RpcError> + Send + 'static,
    T: Send + 'static,
{
    let out = tokio::task::spawn_blocking(mono_core::logging::inherit(f))
        .await
        .map_err(panicked)??;
    serde_json::to_value(out).map_err(internal)
}

async fn with_store<T, F>(state: &Arc<State>, f: F) -> Result<Value, RpcError>
where
    T: serde::Serialize + Send + 'static,
    F: FnOnce(&Store) -> Result<T, RpcError> + Send + 'static,
{
    let store = state.store.clone();
    blocking(move || f(&store.lock().unwrap_or_else(PoisonError::into_inner))).await
}

struct StageArgs {
    workstream: WorkstreamId,
    stage: Stage,
    note: Option<String>,
}

struct ChildArgs {
    parent: TaskId,
    title: String,
    purpose: String,
}

struct BranchArgs {
    task: TaskId,
    repo: String,
    name: Option<String>,
    from: Option<String>,
}

struct ProposeArgs {
    name: String,
    body: String,
    sources: Vec<SkillSource>,
    repo: Option<RepoId>,
    audience: Option<Audience>,
}

fn set_stage(s: &Store, who: Caller, a: StageArgs) -> Result<Workstream, RpcError> {
    let Some(mut w) = workstreams::get(s.conn(), a.workstream)? else {
        return Err(RpcError::invalid_params("no such workstream"));
    };
    let note = match a.note {
        Some(text) => Some(Note {
            text,
            provenance: provenance(s, who)?,
        }),
        None => None,
    };
    let evidence = Evidence {
        merge_request: w.merge_request.clone(),
        note,
    };
    can_transition(w.stage, a.stage, &evidence).map_err(|e| RpcError::refused(&e.to_string()))?;
    w.stage = a.stage;
    workstreams::update(s.conn(), &w)?;
    Ok(w)
}

fn provenance(s: &Store, who: Caller) -> Result<Provenance, RpcError> {
    let author = match who.session() {
        None => Author::Engineer,
        Some(id) => {
            let row = sessions::get(s.conn(), id)?
                .ok_or_else(|| RpcError::invalid_params("no such session"))?;
            Author::Agent {
                harness: row.harness,
                model: row.model,
            }
        }
    };
    Ok(Provenance {
        author,
        session: who.session(),
        at: time::OffsetDateTime::now_utc(),
    })
}

fn create_child(s: &Store, a: ChildArgs) -> Result<Task, RpcError> {
    if a.title.trim().is_empty() {
        return Err(RpcError::invalid_params("`title` is empty"));
    }
    let parent = a.parent;
    if tasks::get(s.conn(), parent)?.is_none() {
        return Err(RpcError::invalid_params("no such parent task"));
    }
    let task = Task {
        id: TaskId::new(),
        parent: Some(parent),
        source: TaskSource::Local,
        title: a.title,
        purpose: a.purpose,
        stage: Stage::Todo,
        tags: Vec::new(),
        blocked_by: Vec::new(),
    };
    tasks::insert(s.conn(), &task)?;
    Ok(task)
}

fn resolve_repo(s: &Store, text: &str) -> Result<Repo, RpcError> {
    let found = match serde_json::from_value::<RepoId>(json!(text)) {
        Ok(id) => repos::get(s.conn(), id)?,
        Err(_) if Path::new(text).is_absolute() => repos::get_by_path(s.conn(), Path::new(text))?,
        Err(_) => {
            return Err(RpcError::invalid_params(
                "`repo` must be a repository id or an absolute path",
            ));
        }
    };
    found.ok_or_else(|| RpcError::invalid_params("no registered repository matches `repo`"))
}

fn git_state(git: &Git, repo: &Repo) -> Result<Value, RpcError> {
    let snap = snapshot(git, &repo.path, 0).map_err(internal)?;
    let on_default =
        matches!(&snap.head, HeadState::OnBranch { name } if *name == repo.default_branch);
    let allowed = snap.allowed(on_default, repo.allow_direct_commits);
    Ok(json!({"repo": repo.id, "snapshot": snap, "allowed": allowed}))
}

fn branch_for_task(s: &Store, git: &Git, a: BranchArgs) -> Result<Workstream, RpcError> {
    let Some(task) = tasks::get(s.conn(), a.task)? else {
        return Err(RpcError::invalid_params("no such task"));
    };
    let repo = resolve_repo(s, &a.repo)?;
    create_branch_for_task(s, git, &task, &repo, a.name, a.from.as_deref()).map_err(|e| match e {
        BranchError::BranchExists(_) | BranchError::BranchOwned(_) | BranchError::UnbornHead => {
            RpcError::refused(&e.to_string())
        }
        other => internal(&other),
    })
}

fn propose(s: &Store, a: ProposeArgs) -> Result<Skill, RpcError> {
    if a.name.trim().is_empty() {
        return Err(RpcError::invalid_params("`name` is empty"));
    }
    let repo = a.repo;
    let audience = match repo {
        Some(_) => a.audience.unwrap_or(Audience::Team),
        None => Audience::Personal,
    };
    if skills::get_by_name(s.conn(), repo, &a.name)?.is_some() {
        return Err(RpcError::refused("a skill with this name exists"));
    }
    let skill = Skill {
        id: SkillId::new(),
        repo,
        name: a.name,
        body: a.body,
        sources: a.sources,
        stale: true,
    };
    skill_review::insert_draft(s.conn(), &skill, None)?;
    skills::set_audience(s.conn(), skill.id, audience)?;
    Ok(skill)
}

fn propose_as(s: &Store, a: ProposeArgs, session: Option<SessionId>) -> Result<Skill, RpcError> {
    let skill = propose(s, a)?;
    if let Some(session) = session {
        let who = mono_core::store::profiles::of_session(s.conn(), session)?;
        skills::set_profile(s.conn(), skill.id, who.as_deref())?;
    }
    Ok(skill)
}

fn listed_skills(s: &Store, session: Option<SessionId>) -> Result<Vec<Skill>, RpcError> {
    let Some(session) = session else {
        return Ok(Vec::new());
    };
    let all = skills::list_as(s.conn(), &Profiled::of_session(s.conn(), session)?)?;
    let held = skill_review::proposed(s.conn())?;
    Ok(all
        .into_iter()
        .filter(|k| !k.stale && !held.contains(&k.id))
        .collect())
}

fn skill_named(
    s: &Store,
    repo: Option<RepoId>,
    session: Option<SessionId>,
    name: &str,
) -> Result<Option<Skill>, RpcError> {
    let Some(session) = session else {
        return Ok(None);
    };
    let who = Profiled::of_session(s.conn(), session)?;
    let found = skills::get_by_name_as(s.conn(), repo, &who, name)?;
    let held = skill_review::proposed(s.conn())?;
    Ok(found.filter(|k| !k.stale && !held.contains(&k.id)))
}

fn upsert(s: &Store, who: Caller, mut node: InfraNode) -> Result<InfraNode, RpcError> {
    node.provenance = provenance(s, who)?;
    if infra::get(s.conn(), node.id)?.is_some() {
        infra::update(s.conn(), &node)?;
    } else {
        infra::insert(s.conn(), &node)?;
    }
    Ok(node)
}

mod caller;
mod code_tools;
mod linear_tools;
mod lint_tools;
mod memory_tools;
mod ops_tools;
mod slack_tools;

#[cfg(test)]
mod tests;
