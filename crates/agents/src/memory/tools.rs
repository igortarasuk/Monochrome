use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use mono_core::domain::{Repo, RepoId, SessionId, TaskId};
use mono_core::embed::{Embedder, Role};
use mono_core::memory::{Audience, Draft, Evidence, Kind, Link, Record, RecordId, Source};
use mono_core::redact::{Ctx, Rules, redact_text};
use mono_core::store::{Store, memory, notes, repos, sessions, tasks, workstreams};
use mono_git::run::Git;
use serde::Serialize;
use time::OffsetDateTime;

use super::Error;
use super::ingest::worktree_blobs;
use super::reduce::relative;

pub const TEXT_MAX: usize = 2_000;
pub const PATHS_MAX: usize = 20;
pub const SEARCH_DEFAULT: usize = 5;
pub const SEARCH_MAX: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    pub kind: String,
    pub text: String,
    pub paths: Vec<String>,
    pub audience: Option<Audience>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    pub query: String,
    pub paths: Vec<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("{0}")]
    Refused(&'static str),
    #[error(transparent)]
    Failed(#[from] Error),
}

impl From<mono_core::store::Error> for ToolError {
    fn from(e: mono_core::store::Error) -> Self {
        Self::Failed(e.into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub id: String,
    pub kind: Kind,
    pub text: String,
    pub paths: Vec<String>,
    pub stale: bool,
    pub pinned: bool,
    pub source: Source,
}

impl From<&Record> for Shown {
    fn from(r: &Record) -> Self {
        Self {
            id: r.id.to_string(),
            kind: r.kind,
            text: r.text.clone(),
            paths: r.links.iter().map(|l| l.path.clone()).collect(),
            stale: r.stale,
            pinned: r.pinned,
            source: r.source,
        }
    }
}

const NO_SESSION: ToolError = ToolError::Refused("memory tools need a session");

fn scope(store: &Store, id: SessionId) -> Result<(Repo, Vec<PathBuf>), ToolError> {
    let conn = store.conn();
    let repo = sessions::repo_of(conn, id)?
        .map(|r| repos::get(conn, r))
        .transpose()?
        .flatten()
        .ok_or(ToolError::Refused("the session has no project"))?;
    let listed = sessions::for_repo(conn, repo.id)?;
    let own = listed.into_iter().find(|s| s.id == id);
    let mut roots: Vec<PathBuf> = own
        .and_then(|s| s.worktree.or(s.removed_worktree))
        .into_iter()
        .collect();
    roots.push(repo.path.clone());
    Ok((repo, roots))
}

fn relative_paths(roots: &[PathBuf], paths: &[String]) -> Result<Vec<String>, ToolError> {
    if paths.len() > PATHS_MAX {
        return Err(ToolError::Invalid("at most 20 paths"));
    }
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let found = roots
            .iter()
            .find_map(|r| relative(&r.to_string_lossy(), p))
            .ok_or(ToolError::Invalid("a path lies outside the project"))?;
        out.push(found);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct Checked {
    repo: RepoId,
    session: SessionId,
    kind: Kind,
    text: String,
    paths: Vec<String>,
    cwd: PathBuf,
    audience: Option<Audience>,
}

impl Checked {
    pub(crate) fn repo(&self) -> RepoId {
        self.repo
    }
}

pub fn check_note(
    store: &Store,
    session: Option<SessionId>,
    note: &Note,
) -> Result<Checked, ToolError> {
    let kind = Kind::parse(&note.kind).ok_or(ToolError::Invalid(
        "kind is decision, gotcha, convention or note",
    ))?;
    let text = checked_text(&note.text)?;
    let session = session.ok_or(NO_SESSION)?;
    let (repo, roots) = scope(store, session)?;
    let paths = relative_paths(&roots, &note.paths)?;
    let cwd = roots
        .iter()
        .find(|r| r.is_dir())
        .unwrap_or(&repo.path)
        .clone();
    Ok(Checked {
        repo: repo.id,
        session,
        kind,
        text,
        paths,
        cwd,
        audience: note.audience,
    })
}

fn checked_text(text: &str) -> Result<String, ToolError> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > TEXT_MAX {
        return Err(ToolError::Invalid("text must hold 1 to 2000 characters"));
    }
    Ok(text.to_owned())
}

pub fn hash_note(git: &Git, c: &Checked) -> Result<BTreeMap<String, Option<String>>, ToolError> {
    Ok(worktree_blobs(git, &c.cwd, &c.paths)?)
}

pub fn store_note(
    store: &Store,
    c: &Checked,
    blobs: &BTreeMap<String, Option<String>>,
    event: &str,
    rules: &Rules,
    now: OffsetDateTime,
) -> Result<Shown, ToolError> {
    let mut draft = draft(c, blobs, event, rules, Source::Agent);
    let conn = store.conn();
    if let Some(cause) = mono_core::store::events::latest(conn, c.session)? {
        draft.evidence.push(Evidence {
            event: cause.to_string(),
            excerpt: String::new(),
        });
    }
    let id = savepoint(conn, || {
        let ids = memory::insert(conn, c.repo, now, std::slice::from_ref(&draft))?;
        let id = ids
            .first()
            .cloned()
            .ok_or(ToolError::Refused("the note was not kept"))?;
        file_note(store, c.repo, &draft, event, now)?;
        memory::set_audience(conn, &id, c.audience.unwrap_or(Audience::Team))?;
        Ok(id)
    })?;
    let stored = memory::get(conn, &id)?.ok_or(ToolError::Refused("the note was not kept"))?;
    Ok(Shown::from(&stored))
}

pub(crate) fn draft(
    c: &Checked,
    blobs: &BTreeMap<String, Option<String>>,
    event: &str,
    rules: &Rules,
    source: Source,
) -> Draft {
    Draft {
        id: RecordId {
            actor: String::new(),
            clock: 0,
        },
        parent: None,
        session: Some(c.session),
        kind: c.kind,
        source,
        text: redact_text(
            &rules
                .home()
                .mask(&rules.apply(&c.text, &Ctx::archive()).text),
        ),
        links: c
            .paths
            .iter()
            .map(|path| Link {
                blob: blobs.get(path).cloned().flatten(),
                path: path.clone(),
            })
            .collect(),
        evidence: vec![Evidence {
            event: format!("{}#{event}", c.session.0),
            excerpt: String::new(),
        }],
    }
}

fn savepoint<T>(
    conn: &rusqlite::Connection,
    f: impl FnOnce() -> Result<T, ToolError>,
) -> Result<T, ToolError> {
    let fail = |e: rusqlite::Error| ToolError::from(mono_core::store::Error::from(e));
    conn.execute_batch("SAVEPOINT note_write").map_err(fail)?;
    match f() {
        Ok(v) => {
            conn.execute_batch("RELEASE note_write").map_err(fail)?;
            Ok(v)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO note_write; RELEASE note_write");
            Err(e)
        }
    }
}

fn file_note(
    store: &Store,
    repo: RepoId,
    draft: &Draft,
    event: &str,
    now: OffsetDateTime,
) -> Result<(), ToolError> {
    let n = notes::NewNote {
        title: String::new(),
        body: draft.text.clone(),
        kind: draft.kind.as_str().to_owned(),
        source: notes::Source::Agent,
        session: draft.session,
        event: draft.session.map(|s| format!("{}#{event}", s.0)),
    };
    notes::insert(store.conn(), repo, now, &n)?;
    Ok(())
}

pub fn write_note(
    git: &Git,
    store: &Store,
    session: Option<SessionId>,
    rules: &Rules,
    note: &Note,
    now: OffsetDateTime,
) -> Result<Shown, ToolError> {
    let c = check_note(store, session, note)?;
    let blobs = hash_note(git, &c)?;
    store_note(store, &c, &blobs, "note.write", rules, now)
}

pub fn write_note_shared(
    git: &Git,
    store: &Mutex<Store>,
    session: Option<SessionId>,
    rules: &Rules,
    note: &Note,
    now: OffsetDateTime,
) -> Result<Shown, ToolError> {
    let lock = || store.lock().unwrap_or_else(PoisonError::into_inner);
    let c = check_note(&lock(), session, note)?;
    let blobs = hash_note(git, &c)?;
    store_note(&lock(), &c, &blobs, "note.write", rules, now)
}

pub fn task_note(
    store: &Store,
    session: Option<SessionId>,
    task: TaskId,
    text: &str,
    now: OffsetDateTime,
) -> Result<Shown, ToolError> {
    let text = checked_text(text)?;
    let conn = store.conn();
    if tasks::get(conn, task)?.is_none() {
        return Err(ToolError::Invalid("no such task"));
    }
    let homes: Vec<RepoId> = workstreams::for_task(conn, task)?
        .iter()
        .map(|w| w.repo)
        .collect();
    let repo = match session {
        Some(s) => scope(store, s)?.0.id,
        None => *homes
            .first()
            .ok_or(ToolError::Refused("the task has no project"))?,
    };
    if !homes.is_empty() && !homes.contains(&repo) {
        return Err(ToolError::Refused("the task belongs to another project"));
    }
    let draft = Draft {
        id: RecordId {
            actor: String::new(),
            clock: 0,
        },
        parent: None,
        session,
        kind: Kind::Note,
        source: Source::Agent,
        text: redact_text(&text),
        links: Vec::new(),
        evidence: vec![Evidence {
            event: format!(
                "{}#task.note",
                session.map(|s| s.0.to_string()).unwrap_or_default()
            ),
            excerpt: String::new(),
        }],
    };
    atomic_note(store, repo, task, &draft, now)
}

fn atomic_note(
    store: &Store,
    repo: RepoId,
    task: TaskId,
    draft: &Draft,
    now: OffsetDateTime,
) -> Result<Shown, ToolError> {
    let conn = store.conn();
    let id = memory::insert_for_task(conn, repo, task, now, draft)?;
    let stored = memory::get(conn, &id)?.ok_or(ToolError::Refused("the note was not kept"))?;
    Ok(Shown::from(&stored))
}

pub fn search(
    store: &Store,
    session: Option<SessionId>,
    s: &Search,
) -> Result<Vec<Shown>, ToolError> {
    search_near(store, session, s, None)
}

fn asked_vector(e: &dyn Embedder, text: &str) -> Option<Vec<f32>> {
    if text.trim().is_empty() {
        return None;
    }
    match e.embed(Role::Query, &[text]) {
        Ok(mut v) => v.pop(),
        Err(err) => {
            tracing::debug!("memory search without vectors: {err}");
            None
        }
    }
}

pub fn search_near(
    store: &Store,
    session: Option<SessionId>,
    s: &Search,
    embedder: Option<&dyn Embedder>,
) -> Result<Vec<Shown>, ToolError> {
    let limit = match s.limit {
        None => SEARCH_DEFAULT,
        Some(n) if (1..=20).contains(&n) => usize::try_from(n).unwrap_or(SEARCH_DEFAULT),
        Some(_) => return Err(ToolError::Invalid("limit is 1 to 20")),
    };
    let (repo, roots) = scope(store, session.ok_or(NO_SESSION)?)?;
    let q = memory::Query {
        text: s.query.clone(),
        paths: relative_paths(&roots, &s.paths)?,
        limit: limit.min(SEARCH_MAX),
        fresh_only: false,
    };
    let who =
        mono_core::store::profiles::Profiled::of_session(store.conn(), session.ok_or(NO_SESSION)?)?;
    let asked = embedder.and_then(|e| asked_vector(e, &s.query).map(|v| (e.tag(), v)));
    let near = asked.as_ref().map(|(tag, v)| memory::Near {
        tag,
        query: v.as_slice(),
    });
    let found = memory::recall_near(store.conn(), repo.id, (&who, &q), near)?;
    let ids: Vec<_> = found.iter().map(|r| r.id.clone()).collect();
    memory::bump_uses(store.conn(), &ids)?;
    Ok(found.iter().map(Shown::from).collect())
}

#[cfg(test)]
mod tests;
