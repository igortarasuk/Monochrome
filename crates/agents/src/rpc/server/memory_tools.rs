use std::sync::Arc;

use mono_core::domain::{SessionId, TaskId};
use serde_json::{Map, Value};

use super::{State, blocking, field, with_store};
use crate::memory::tools::{self, Note, Search, ToolError};
use crate::rpc::proto::RpcError;

pub(super) fn tool_error(e: ToolError) -> RpcError {
    match e {
        ToolError::Invalid(why) => RpcError::invalid_params(why),
        ToolError::Refused(why) => RpcError::refused(why),
        ToolError::Failed(e) => RpcError::internal(&e.to_string()),
    }
}

fn paths(p: &Map<String, Value>) -> Result<Vec<String>, RpcError> {
    Ok(field::<Option<Vec<String>>>(p, "paths")?.unwrap_or_default())
}

pub(super) async fn note_write(
    state: &Arc<State>,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session: Option<SessionId> = field(p, "session")?;
    let note = Note {
        kind: field(p, "kind")?,
        text: field(p, "text")?,
        paths: paths(p)?,
        audience: field(p, "audience")?,
    };
    let git = state.git.clone();
    let store = state.store.clone();
    let now = time::OffsetDateTime::now_utc();
    let key = session.map(|s| s.0.to_string());
    let own = state.gate.as_ref().map(|g| g.rules_for(key.as_deref()));
    blocking(move || {
        let rules = own
            .as_deref()
            .unwrap_or(mono_core::redact::Rules::builtin());
        tools::write_note_shared(&git, &store, session, rules, &note, now).map_err(tool_error)
    })
    .await
}

pub(super) async fn task_note(
    state: &Arc<State>,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session: Option<SessionId> = field(p, "session")?;
    let task: TaskId = field(p, "task")?;
    let text: String = field(p, "text")?;
    let now = time::OffsetDateTime::now_utc();
    with_store(state, move |s| {
        tools::task_note(s, session, task, &text, now).map_err(tool_error)
    })
    .await
}

pub(super) async fn search(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let session: Option<SessionId> = field(p, "session")?;
    let q = Search {
        query: field(p, "query")?,
        paths: paths(p)?,
        limit: field(p, "limit")?,
    };
    let embedder = state.embedder.get();
    with_store(state, move |s| {
        tools::search_near(s, session, &q, embedder.as_deref()).map_err(tool_error)
    })
    .await
}

#[cfg(test)]
mod tests;
