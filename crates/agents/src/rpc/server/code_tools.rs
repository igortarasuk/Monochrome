use std::path::PathBuf;
use std::sync::Arc;

use mono_core::domain::SessionId;
use mono_core::store::{Store, sessions};
use serde_json::{Map, Value};

use super::caller::Caller;
use super::{State, blocking, field};
use crate::code::{self, Ask, CallsAsk, NoteAsk};
use crate::rpc::proto::RpcError;

struct Place {
    dir: PathBuf,
    db: PathBuf,
    repo: Option<String>,
}

fn index_path(conn: &rusqlite::Connection) -> Option<PathBuf> {
    let main = conn.path().filter(|p| !p.is_empty())?;
    Some(PathBuf::from(main).with_file_name("code.db"))
}

fn place(store: &std::sync::Mutex<Store>, session: SessionId) -> Result<Place, RpcError> {
    let s = store
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = sessions::workdir(s.conn(), session)?
        .ok_or_else(|| RpcError::refused("the session has no project folder"))?;
    let db = index_path(s.conn())
        .ok_or_else(|| RpcError::internal("the store has no file for the code index"))?;
    let repo = sessions::repo_of(s.conn(), session)?.map(|r| r.0.to_string());
    Ok(Place { dir, db, repo })
}

fn session_of(who: &Caller, tool: &str) -> Result<SessionId, RpcError> {
    who.session()
        .ok_or_else(|| RpcError::refused(&format!("{tool} needs a session")))
}

pub(super) async fn search(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = session_of(&who, "code_search")?;
    let query: String = field(p, "query")?;
    let path: Option<String> = field(p, "path")?;
    let limit: Option<i64> = field(p, "limit")?;
    let store = state.store.clone();
    let git = state.git.clone();
    let embedder = state.embedder.get();
    blocking(move || {
        let at = place(&store, session)?;
        let ask = Ask {
            query,
            path,
            limit,
            repo: at.repo,
        };
        code::search(&at.db, &git, &at.dir, embedder.as_ref(), &ask)
            .map_err(|e| RpcError::internal(&e))
    })
    .await
}

pub(super) async fn note(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = session_of(&who, "code_note")?;
    let path: String = field(p, "path")?;
    let symbol: Option<String> = field(p, "symbol")?;
    let text: String = field(p, "text")?;
    let store = state.store.clone();
    let git = state.git.clone();
    let embedder = state.embedder.get();
    blocking(move || {
        let at = place(&store, session)?;
        let repo = at
            .repo
            .ok_or_else(|| RpcError::refused("the session has no project"))?;
        let ask = NoteAsk {
            repo,
            session: Some(session.0.to_string()),
            path,
            symbol,
            text,
        };
        code::note(&at.db, &git, &at.dir, embedder.as_ref(), &ask)
            .map_err(|e| RpcError::invalid_params(&e))
    })
    .await
}

pub(super) async fn calls(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = session_of(&who, "code_calls")?;
    let ask = CallsAsk {
        name: field(p, "name")?,
        path: field(p, "path")?,
    };
    let store = state.store.clone();
    let git = state.git.clone();
    blocking(move || {
        let at = place(&store, session)?;
        code::calls(&at.db, &git, &at.dir, &ask).map_err(|e| RpcError::internal(&e))
    })
    .await
}
