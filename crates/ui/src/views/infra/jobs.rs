use std::path::Path;
use std::sync::Arc;

use mono_core::domain::{InfraNode, InfraNodeId, RepoId, Tool, ToolId};
use mono_core::store::{Store, infra, monos, repos, tools};

use super::model::{InfraDoc, User};
use crate::views::board::jobs::open;

fn line(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn refused(e: &mono_core::store::Error, what: &str) -> String {
    if e.is_unique_violation() {
        format!("a {what} with this name exists")
    } else {
        e.to_string()
    }
}

pub(crate) fn load(db: Option<&Path>, repo: RepoId) -> Result<Arc<InfraDoc>, String> {
    let store = open(db)?;
    read(&store, repo).map(Arc::new)
}

pub(crate) fn read(store: &Store, repo: RepoId) -> Result<InfraDoc, String> {
    let c = store.conn();
    repos::get(c, repo)
        .map_err(line)?
        .ok_or_else(|| "the project is gone".to_owned())?;
    let users = monos::list(c)
        .map_err(line)?
        .into_iter()
        .filter(|m| m.projects.contains(&repo))
        .map(|m| User {
            name: m.name,
            archived: m.archived,
        })
        .collect();
    Ok(InfraDoc {
        repo,
        nodes: infra::for_repo(c, repo).map_err(line)?,
        tools: tools::for_repo(c, repo).map_err(line)?,
        users,
    })
}

pub(crate) fn save_node(db: Option<&Path>, n: &InfraNode) -> Result<String, String> {
    let store = open(db)?;
    let c = store.conn();
    let known = infra::get(c, n.id).map_err(line)?.is_some();
    let done = if known {
        infra::update(c, n)
    } else {
        infra::insert(c, n).map(|()| true)
    };
    done.map_err(|e| refused(&e, "node of this kind"))?;
    Ok(format!("saved {}", n.name))
}

pub(crate) fn delete_node(db: Option<&Path>, id: InfraNodeId) -> Result<String, String> {
    let store = open(db)?;
    if infra::delete(store.conn(), id).map_err(line)? {
        Ok("node deleted".into())
    } else {
        Err("the node is gone".into())
    }
}

pub(crate) fn save_tool(db: Option<&Path>, t: &Tool) -> Result<String, String> {
    let store = open(db)?;
    let c = store.conn();
    let known = tools::get(c, t.id).map_err(line)?.is_some();
    let done = if known {
        tools::update(c, t)
    } else {
        tools::insert(c, t).map(|()| true)
    };
    done.map_err(|e| refused(&e, "tool"))?;
    Ok(format!("saved {}; new sessions get it", t.name))
}

pub(crate) fn delete_tool(db: Option<&Path>, id: ToolId) -> Result<String, String> {
    let store = open(db)?;
    if tools::delete(store.conn(), id).map_err(line)? {
        Ok("tool deleted".into())
    } else {
        Err("the tool is gone".into())
    }
}
