use std::path::PathBuf;
use std::sync::Arc;

use mono_core::store::sessions;
use serde_json::{Map, Value};

use super::caller::Caller;
use super::{State, blocking, field};
use crate::code::{self, Ask, CallsAsk};
use crate::rpc::proto::RpcError;

pub(super) async fn search(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who
        .session()
        .ok_or_else(|| RpcError::refused("code_search needs a session"))?;
    let ask = Ask {
        query: field(p, "query")?,
        path: field(p, "path")?,
        limit: field(p, "limit")?,
    };
    let store = state.store.clone();
    let git = state.git.clone();
    let embedder = state.embedder.get();
    blocking(move || {
        let (dir, db) = {
            let s = store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (sessions::workdir(s.conn(), session)?, index_path(s.conn()))
        };
        let dir = dir.ok_or_else(|| RpcError::refused("the session has no project folder"))?;
        let db =
            db.ok_or_else(|| RpcError::internal("the store has no file for the code index"))?;
        code::search(&db, &git, &dir, embedder.as_ref(), &ask).map_err(|e| RpcError::internal(&e))
    })
    .await
}

pub(super) async fn calls(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who
        .session()
        .ok_or_else(|| RpcError::refused("code_calls needs a session"))?;
    let ask = CallsAsk {
        name: field(p, "name")?,
        path: field(p, "path")?,
    };
    let store = state.store.clone();
    let git = state.git.clone();
    blocking(move || {
        let (dir, db) = {
            let s = store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (sessions::workdir(s.conn(), session)?, index_path(s.conn()))
        };
        let dir = dir.ok_or_else(|| RpcError::refused("the session has no project folder"))?;
        let db =
            db.ok_or_else(|| RpcError::internal("the store has no file for the code index"))?;
        code::calls(&db, &git, &dir, &ask).map_err(|e| RpcError::internal(&e))
    })
    .await
}

fn index_path(conn: &rusqlite::Connection) -> Option<PathBuf> {
    let main = conn.path().filter(|p| !p.is_empty())?;
    Some(PathBuf::from(main).with_file_name("code.db"))
}
