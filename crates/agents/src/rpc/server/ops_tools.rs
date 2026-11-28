use std::sync::Arc;
use std::time::Duration;

use mono_core::domain::{Mono, RepoId, SessionId, Tool, ToolKind};
use mono_core::events::Event;
use mono_core::redact::Redacted;
use mono_core::store::mono_runs::OPEN_RUNS_MAX;
use mono_core::store::{Store, mono_runs, monos, notes, sessions, tools};
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::sync::broadcast::error::RecvError;

use super::caller::Caller;
use super::{State, blocking, broker_error, field, resolve_caller, resolve_repo, with_store};
use crate::broker;
use crate::broker::http::CallRequest;
use crate::ops;
use crate::rpc::proto::RpcError;

pub(super) const TEXT_MAX: usize = 20_000;
pub(super) const WAIT_MAX: u64 = 25;
const TAIL_MAX: u64 = 1024 * 1024;
const RESULT_MAX: usize = 20_000;

pub(super) struct Scope {
    pub(super) session: SessionId,
    pub(super) mono: Option<Mono>,
    pub(super) repos: Vec<RepoId>,
}

pub(super) fn scope(s: &Store, session: Option<SessionId>) -> Result<Scope, RpcError> {
    let caller = resolve_caller(s, session)?;
    let Some(id) = caller.session else {
        return Err(RpcError::refused("this tool needs a session"));
    };
    let mono_id = monos::lineage(s.conn(), id)?.and_then(|(m, _)| m);
    let mono = match mono_id {
        Some(m) => monos::get(s.conn(), m)?,
        None => None,
    };
    let mut repos: Vec<RepoId> = caller.repo.into_iter().collect();
    for r in mono.iter().flat_map(|m| m.projects.iter()) {
        if !repos.contains(r) {
            repos.push(*r);
        }
    }
    Ok(Scope {
        session: id,
        mono,
        repos,
    })
}

#[derive(Debug, Serialize)]
pub(super) struct Listed {
    name: String,
    kind: ToolKind,
    project: RepoId,
    target: String,
    secrets: Vec<String>,
    #[serde(rename = "use")]
    how: String,
}

pub(super) fn how(t: &Tool) -> String {
    match t.kind {
        ToolKind::HttpApi => format!(
            "infra_call(tool=\"{}\", method=\"GET\", path=\"/...\"); writes ask the engineer",
            t.name
        ),
        ToolKind::McpStdio | ToolKind::McpHttp => {
            format!("MCP server `{}` in this session", ops::server_key(&t.name))
        }
    }
}

pub(super) fn listed(t: &Tool) -> Listed {
    Listed {
        name: t.name.clone(),
        kind: t.kind,
        project: t.repo,
        target: t.target.clone(),
        secrets: t.secrets.iter().map(|s| s.name.clone()).collect(),
        how: how(t),
    }
}

pub(super) async fn infra_tools(state: &Arc<State>, who: Caller) -> Result<Value, RpcError> {
    let session = who.session();
    with_store(state, move |s| {
        let sc = scope(s, session)?;
        let all = tools::enabled(s.conn(), &sc.repos)?;
        Ok(all.iter().map(listed).collect::<Vec<_>>())
    })
    .await
}

pub(super) async fn infra_call(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let name: String = field(p, "tool")?;
    let broker = state
        .broker
        .clone()
        .ok_or_else(|| RpcError::internal("the secret broker is not running"))?;
    let store = state.store.clone();
    let method: String = field(p, "method")?;
    let path: String = field(p, "path")?;
    let body: Option<String> = field(p, "body")?;
    blocking(move || {
        let (tool, caller) = {
            let s = store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let sc = scope(&s, session)?;
            let tool = pick_tool(&s, &sc.repos, &name)?;
            let caller = resolve_caller(&s, session)?;
            (tool, caller)
        };
        let caller = broker::Caller {
            repo: Some(tool.repo),
            ..caller
        };
        let req = CallRequest {
            tool,
            method,
            path,
            body,
        };
        broker.call(&req, &caller).map_err(broker_error)
    })
    .await
}

fn text_of(text: &str, what: &str) -> Result<String, RpcError> {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > TEXT_MAX {
        return Err(RpcError::invalid_params(&format!(
            "`{what}` must be 1 to {TEXT_MAX} characters"
        )));
    }
    Ok(t.to_owned())
}

pub(super) async fn session_start(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let repo: String = field(p, "repo")?;
    let prompt = text_of(&field::<String>(p, "prompt")?, "prompt")?;
    let bus = state.bus.clone();
    with_store(state, move |s| {
        let id = start_run(s, session, &repo, prompt, time::OffsetDateTime::now_utc())?;
        bus.publish(Event::MonoRun(id));
        Ok(json!({"run": id, "state": "requested"}))
    })
    .await
}

pub(super) fn start_run(
    s: &Store,
    session: Option<SessionId>,
    repo: &str,
    prompt: String,
    now: time::OffsetDateTime,
) -> Result<i64, RpcError> {
    let sc = scope(s, session)?;
    let Some(mono) = sc.mono else {
        return Err(RpcError::refused("only a Mono's session may start others"));
    };
    if monos::lineage(s.conn(), sc.session)?
        .and_then(|(_, p)| p)
        .is_some()
    {
        return Err(RpcError::refused(
            "a child session may not start sessions; report back to its parent",
        ));
    }
    if mono_runs::open_count(s.conn(), mono.id)? >= OPEN_RUNS_MAX {
        return Err(RpcError::refused(&format!(
            "{} has {OPEN_RUNS_MAX} unfinished runs; wait for one first",
            mono.name
        )));
    }
    let repo = resolve_repo(s, repo)?;
    if !mono.projects.contains(&repo.id) {
        return Err(RpcError::refused("the project is not in this Mono's scope"));
    }
    let run = mono_runs::Run {
        id: 0,
        mono: mono.id,
        repo: Some(repo.id),
        prompt,
        parent: Some(sc.session),
        schedule: None,
        session: None,
        requested_at: now,
        error: None,
    };
    Ok(mono_runs::request(s.conn(), &run)?)
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct Progress {
    run: i64,
    session: Option<SessionId>,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<String>,
}

impl Progress {
    fn settled(&self) -> bool {
        matches!(self.state, "ended" | "failed")
    }
}

pub(super) fn progress(
    s: &Store,
    session: Option<SessionId>,
    id: i64,
) -> Result<(Progress, Option<std::path::PathBuf>), RpcError> {
    let sc = scope(s, session)?;
    let run = mono_runs::run(s.conn(), id)?
        .filter(|r| sc.mono.as_ref().is_some_and(|m| m.id == r.mono))
        .ok_or_else(|| RpcError::invalid_params("no run by that id for this Mono"))?;
    let row = match run.session {
        Some(child) => sessions::get(s.conn(), child)?,
        None => None,
    };
    let state = match &row {
        None if run.error.is_some() => "failed",
        None => "requested",
        Some(r) if r.ended_at.is_none() => "running",
        Some(_) => "ended",
    };
    let path = row
        .filter(|r| r.ended_at.is_some())
        .map(|r| r.transcript_path);
    let p = Progress {
        run: id,
        session: run.session,
        state,
        error: run.error,
        result: None,
    };
    Ok((p, path))
}

async fn progress_now(
    state: &Arc<State>,
    session: Option<SessionId>,
    id: i64,
) -> Result<(Progress, Option<std::path::PathBuf>), RpcError> {
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || {
        progress(
            &store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            session,
            id,
        )
    })
    .await
    .map_err(super::panicked)?
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Wake {
    Read,
    Wait,
    Done,
}

pub(super) fn wake(
    got: &Result<Result<Event, RecvError>, tokio::time::error::Elapsed>,
) -> Result<Wake, RpcError> {
    match got {
        Err(_) => Ok(Wake::Done),
        Ok(Err(RecvError::Closed)) => Err(RpcError::internal("the app is shutting down")),
        Ok(Err(RecvError::Lagged(_)) | Ok(Event::SessionEnded(_) | Event::MonoRun(_))) => {
            Ok(Wake::Read)
        }
        Ok(Ok(_)) => Ok(Wake::Wait),
    }
}

pub(super) async fn session_wait(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let id: i64 = field(p, "id")?;
    let secs = field::<Option<u64>>(p, "timeout")?.unwrap_or(WAIT_MAX);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs.min(WAIT_MAX));
    let mut bus = state.bus.subscribe();
    let mut read = true;
    loop {
        if read {
            let (now, _) = progress_now(state, session, id).await?;
            if now.settled() || tokio::time::Instant::now() >= deadline {
                return serde_json::to_value(now).map_err(super::internal);
            }
        }
        let got = tokio::time::timeout_at(deadline, bus.recv()).await;
        read = match wake(&got)? {
            Wake::Read => true,
            Wake::Wait => false,
            Wake::Done => {
                let (now, _) = progress_now(state, session, id).await?;
                return serde_json::to_value(now).map_err(super::internal);
            }
        };
    }
}

pub(super) async fn session_result(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let id: i64 = field(p, "id")?;
    let (mut now, path) = progress_now(state, session, id).await?;
    if let Some(path) = path {
        let text = tokio::task::spawn_blocking(move || tail_of(&path, TAIL_MAX))
            .await
            .map_err(super::panicked)?;
        now.result = ops::last_result(&text).map(|r| r.chars().take(RESULT_MAX).collect());
    }
    serde_json::to_value(now).map_err(super::internal)
}

pub(super) fn tail_of(path: &std::path::Path, max: u64) -> String {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(max);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = f.take(max).read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    if from == 0 {
        return text.into_owned();
    }
    text.split_once('\n')
        .map(|(_, rest)| rest.to_owned())
        .unwrap_or_default()
}

pub(super) fn pick_tool(s: &Store, repos: &[RepoId], name: &str) -> Result<Tool, RpcError> {
    let (project, bare) = match name.split_once('/') {
        Some((p, n)) => (Some(p), n),
        None => (None, name),
    };
    let mut found: Vec<Tool> = Vec::new();
    for t in tools::enabled(s.conn(), repos)? {
        if t.kind != ToolKind::HttpApi || !t.name.eq_ignore_ascii_case(bare) {
            continue;
        }
        if let Some(p) = project {
            let repo = mono_core::store::repos::get(s.conn(), t.repo)?;
            if !repo.is_some_and(|r| r.name.eq_ignore_ascii_case(p)) {
                continue;
            }
        }
        found.push(t);
    }
    match found.len() {
        0 => Err(RpcError::invalid_params("no HTTP API tool by that name")),
        1 => Ok(found.remove(0)),
        _ => Err(RpcError::invalid_params(
            "several projects have a tool by that name; call it as project/name",
        )),
    }
}

pub(super) async fn report_append(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let repo: String = field(p, "repo")?;
    let text = text_of(&field::<String>(p, "text")?, "text")?;
    with_store(state, move |s| {
        let sc = scope(s, session)?;
        let repo = resolve_repo(s, &repo)?;
        if !sc.repos.contains(&repo.id) {
            return Err(RpcError::refused(
                "the project is not in this session's scope",
            ));
        }
        let at = time::OffsetDateTime::now_utc();
        let id = notes::append(
            s.conn(),
            repo.id,
            Some(sc.session),
            "report",
            &Redacted::archive(&text),
            at,
        )?;
        Ok(json!({"id": id, "project": repo.id}))
    })
    .await
}

#[cfg(test)]
mod tests;
