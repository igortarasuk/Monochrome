use std::path::{Path, PathBuf};

use rusqlite::{Connection, Row, params};
use time::OffsetDateTime;

mod search;
pub use search::{Excerpt, Found, MAX_TRANSCRIPT, SessionHit, search};

use super::codec::{
    Result, opt, opt_ts_col, opt_uuid_col, path_col, path_text, ts_col, ts_text, uuid_col,
    uuid_text,
};
use crate::domain::{RepoId, Session, SessionId, TaskId, WorkstreamId};
use crate::redact::Redacted;

pub const TRANSCRIPTS: &str = "sessions";

pub fn transcript_path(store_dir: &Path, id: SessionId) -> PathBuf {
    store_dir.join(TRANSCRIPTS).join(format!("{}.jsonl", id.0))
}

fn from_row(row: &Row) -> Result<Session> {
    Ok(Session {
        id: SessionId(uuid_col(row, 0, "session.id")?),
        workstream: opt_uuid_col(row, 1, "session.workstream")?.map(WorkstreamId),
        harness: row.get(2)?,
        model: row.get(3)?,
        started_at: ts_col(row, 4, "session.started_at")?,
        ended_at: opt_ts_col(row, 5, "session.ended_at")?,
        transcript_path: path_col(row, 6)?,
    })
}

pub fn insert(conn: &Connection, s: &Session) -> Result<()> {
    conn.execute(
        "INSERT INTO session (id, workstream, harness, model, started_at, ended_at, transcript_path) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            uuid_text(s.id.0),
            s.workstream.map(|w| uuid_text(w.0)),
            s.harness,
            s.model,
            ts_text(s.started_at)?,
            s.ended_at.map(ts_text).transpose()?,
            path_text(&s.transcript_path)?
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: SessionId) -> Result<Option<Session>> {
    opt(conn.query_row_and_then(
        "SELECT id, workstream, harness, model, started_at, ended_at, transcript_path \
         FROM session WHERE id = ?1",
        params![uuid_text(id.0)],
        from_row,
    ))
}

pub fn for_workstream(conn: &Connection, ws: WorkstreamId) -> Result<Vec<Session>> {
    let mut stmt = conn.prepare(
        "SELECT id, workstream, harness, model, started_at, ended_at, transcript_path \
         FROM session WHERE workstream = ?1 ORDER BY id",
    )?;
    stmt.query_and_then(params![uuid_text(ws.0)], from_row)?
        .collect()
}

pub fn running(conn: &Connection) -> Result<Vec<Session>> {
    let mut stmt = conn.prepare(
        "SELECT id, workstream, harness, model, started_at, ended_at, transcript_path \
         FROM session WHERE ended_at IS NULL ORDER BY id",
    )?;
    stmt.query_and_then([], from_row)?.collect()
}

pub fn update(conn: &Connection, s: &Session) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET workstream = ?2, harness = ?3, model = ?4, started_at = ?5, \
         ended_at = ?6, transcript_path = ?7 WHERE id = ?1",
        params![
            uuid_text(s.id.0),
            s.workstream.map(|w| uuid_text(w.0)),
            s.harness,
            s.model,
            ts_text(s.started_at)?,
            s.ended_at.map(ts_text).transpose()?,
            path_text(&s.transcript_path)?
        ],
    )?;
    Ok(n > 0)
}

pub fn end(conn: &Connection, id: SessionId, at: OffsetDateTime) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET ended_at = ?2, interrupted = 0 WHERE id = ?1",
        params![uuid_text(id.0), ts_text(at)?],
    )?;
    Ok(n > 0)
}

pub fn close_orphans(conn: &Connection, now: OffsetDateTime) -> Result<usize> {
    let mut closed = 0;
    for s in running(conn)? {
        let at = std::fs::metadata(&s.transcript_path)
            .and_then(|m| m.modified())
            .map_or(now, |t| OffsetDateTime::from(t).min(now))
            .max(s.started_at);
        closed += conn.execute(
            "UPDATE session SET ended_at = ?2, interrupted = 1 \
             WHERE id = ?1 AND ended_at IS NULL",
            params![uuid_text(s.id.0), ts_text(at)?],
        )?;
    }
    Ok(closed)
}

pub fn delete(conn: &Connection, id: SessionId) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM session WHERE id = ?1",
        params![uuid_text(id.0)],
    )? > 0)
}

pub fn rename(conn: &Connection, id: SessionId, name: Option<&str>) -> Result<bool> {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let n = conn.execute(
        "UPDATE session SET name = ?2 WHERE id = ?1",
        params![uuid_text(id.0), name.map(Redacted::precise)],
    )?;
    Ok(n > 0)
}

pub fn set_archived(conn: &Connection, id: SessionId, at: Option<OffsetDateTime>) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET archived_at = ?2 WHERE id = ?1",
        params![uuid_text(id.0), at.map(ts_text).transpose()?],
    )?;
    Ok(n > 0)
}

pub fn ids_of_repo(conn: &Connection, repo: RepoId) -> Result<Vec<SessionId>> {
    let mut stmt = conn.prepare("SELECT id FROM session WHERE repo = ?1 ORDER BY id")?;
    stmt.query_and_then(params![uuid_text(repo.0)], |row| {
        Ok(SessionId(uuid_col(row, 0, "session.id")?))
    })?
    .collect()
}

pub fn forget(conn: &Connection, store_dir: &Path, id: SessionId) -> Result<bool> {
    let Some(s) = get(conn, id)? else {
        return Ok(false);
    };
    let gone = delete(conn, id)?;
    let root = store_dir.join(TRANSCRIPTS);
    let inside = |p: &Path| {
        let (Ok(real), Ok(base)) = (p.canonicalize(), root.canonicalize()) else {
            return false;
        };
        real.starts_with(base)
    };
    for path in [
        s.transcript_path.with_extension("mcp.json"),
        s.transcript_path,
    ] {
        if !inside(&path) {
            continue;
        }
        if let Err(e) = std::fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), "session file not removed: {e}");
        }
    }
    Ok(gone)
}

pub fn repo_of(conn: &Connection, id: SessionId) -> Result<Option<RepoId>> {
    opt(conn.query_row_and_then(
        "SELECT COALESCE(s.repo, w.repo) FROM session s \
         LEFT JOIN workstream w ON w.id = s.workstream WHERE s.id = ?1",
        params![uuid_text(id.0)],
        |row| opt_uuid_col(row, 0, "session.repo").map(|r| r.map(RepoId)),
    ))
    .map(Option::flatten)
}

pub fn workdir(conn: &Connection, id: SessionId) -> Result<Option<PathBuf>> {
    opt(conn.query_row_and_then(
        "SELECT CASE WHEN s.worktree_removed_at IS NULL THEN s.worktree END, r.path \
         FROM session s LEFT JOIN workstream w ON w.id = s.workstream \
         LEFT JOIN repo r ON r.id = COALESCE(s.repo, w.repo) WHERE s.id = ?1",
        params![uuid_text(id.0)],
        |row| -> Result<Option<PathBuf>> {
            let own: Option<String> = row.get(0)?;
            let repo: Option<String> = row.get(1)?;
            Ok(own.or(repo).map(PathBuf::from))
        },
    ))
    .map(Option::flatten)
}

pub fn repo_pairs(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, COALESCE(s.repo, w.repo) FROM session s \
         LEFT JOIN workstream w ON w.id = s.workstream \
         WHERE COALESCE(s.repo, w.repo) IS NOT NULL",
    )?;
    stmt.query_and_then([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub repo: RepoId,
    pub branch: Option<String>,
    pub title: String,
    pub profile: Option<String>,
}

pub fn set_origin(conn: &Connection, id: SessionId, o: &Origin) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET repo = ?2, base_branch = ?3, title = ?4, profile = ?5 WHERE id = ?1",
        params![
            uuid_text(id.0),
            uuid_text(o.repo.0),
            o.branch,
            Redacted::precise(&o.title),
            o.profile
        ],
    )?;
    Ok(n > 0)
}

pub fn set_profile(conn: &Connection, id: SessionId, profile: Option<&str>) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET profile = ?2 WHERE id = ?1",
        params![uuid_text(id.0), profile],
    )?;
    Ok(n > 0)
}

pub fn profile_of(conn: &Connection, id: SessionId) -> Result<Option<String>> {
    let found = opt(conn
        .query_row(
            "SELECT profile FROM session WHERE id = ?1",
            params![uuid_text(id.0)],
            |row| row.get::<_, Option<String>>(0),
        )
        .map_err(Into::into))?;
    Ok(found.flatten())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: SessionId,
    pub model: String,
    pub title: Option<String>,
    pub branch: Option<String>,
    pub profile: Option<String>,
    pub started_at: OffsetDateTime,
    pub ended_at: Option<OffsetDateTime>,
    pub worktree: Option<PathBuf>,
    pub removed_worktree: Option<PathBuf>,
    pub synced_tip: Option<String>,
    pub synced_head: Option<String>,
    pub interrupted: bool,
    pub name: Option<String>,
    pub archived: bool,
}

pub(super) const LISTED_COLUMNS: &str = "id, model, title, base_branch, profile, started_at, \
     ended_at, CASE WHEN worktree_removed_at IS NULL THEN worktree END, synced_tip, \
     synced_head, CASE WHEN worktree_removed_at IS NOT NULL THEN worktree END, interrupted, \
     name, archived_at IS NOT NULL";

pub(super) fn listed(row: &Row) -> Result<Listed> {
    Ok(Listed {
        id: SessionId(uuid_col(row, 0, "session.id")?),
        model: row.get(1)?,
        title: row.get(2)?,
        branch: row.get(3)?,
        profile: row.get(4)?,
        started_at: ts_col(row, 5, "session.started_at")?,
        ended_at: opt_ts_col(row, 6, "session.ended_at")?,
        worktree: row.get::<_, Option<String>>(7)?.map(Into::into),
        synced_tip: row.get(8)?,
        synced_head: row.get(9)?,
        removed_worktree: row.get::<_, Option<String>>(10)?.map(Into::into),
        interrupted: row.get(11)?,
        name: row.get(12)?,
        archived: row.get(13)?,
    })
}

pub const LISTED_MAX: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub id: SessionId,
    pub title: Option<String>,
    pub repo: Option<String>,
    pub profile_dir: Option<String>,
}

pub fn named(conn: &Connection, id: SessionId) -> Result<Option<Named>> {
    use rusqlite::OptionalExtension as _;
    Ok(conn
        .query_row(
            "SELECT COALESCE(s.name, s.title), r.name, s.profile_dir FROM session s \
             LEFT JOIN repo r ON r.id = s.repo WHERE s.id = ?1",
            params![uuid_text(id.0)],
            |r| {
                Ok(Named {
                    id,
                    title: r.get(0)?,
                    repo: r.get(1)?,
                    profile_dir: r.get(2)?,
                })
            },
        )
        .optional()?)
}

pub fn count_by_profile(conn: &Connection) -> Result<Vec<(String, usize)>> {
    let mut stmt = conn.prepare(
        "SELECT profile, count(*) FROM session WHERE profile IS NOT NULL GROUP BY profile",
    )?;
    let rows = stmt.query_map([], |r| {
        let n: i64 = r.get(1)?;
        Ok((r.get(0)?, usize::try_from(n).unwrap_or(0)))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn for_repo(conn: &Connection, repo: RepoId) -> Result<Vec<Listed>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {LISTED_COLUMNS} FROM session WHERE repo = ?1 \
             ORDER BY started_at DESC, id DESC LIMIT ?2"
    ))?;
    let max = i64::try_from(LISTED_MAX).unwrap_or(i64::MAX);
    stmt.query_and_then(params![uuid_text(repo.0), max], listed)?
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub task: Option<String>,
    pub worktree_branch: Option<String>,
    pub transcript_path: PathBuf,
}

pub fn about(conn: &Connection, id: SessionId) -> Result<Option<About>> {
    let mut stmt = conn.prepare(
        "SELECT t.title, s.worktree_branch, s.transcript_path FROM session s \
         LEFT JOIN workstream w ON s.workstream = w.id \
         LEFT JOIN task t ON w.task = t.id WHERE s.id = ?1",
    )?;
    let mut rows = stmt.query_and_then(params![uuid_text(id.0)], |row| {
        Ok(About {
            task: row.get(0)?,
            worktree_branch: row.get(1)?,
            transcript_path: path_col(row, 2)?,
        })
    })?;
    rows.next().transpose()
}

pub fn set_worktree(
    conn: &Connection,
    id: SessionId,
    path: &Path,
    branch: Option<&str>,
) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET worktree = ?2, worktree_branch = ?3, worktree_removed_at = NULL \
         WHERE id = ?1",
        params![uuid_text(id.0), path_text(path)?, branch],
    )?;
    Ok(n > 0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenWorktree {
    pub session: SessionId,
    pub task: Option<TaskId>,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub started_at: OffsetDateTime,
    pub synced_tip: Option<String>,
}

pub fn open_worktrees(conn: &Connection, repo: RepoId) -> Result<Vec<OpenWorktree>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, w.task, s.worktree, s.worktree_branch, s.started_at, s.synced_tip \
         FROM session s LEFT JOIN workstream w ON w.id = s.workstream \
         WHERE s.repo = ?1 AND s.worktree IS NOT NULL AND s.worktree_removed_at IS NULL \
         ORDER BY s.started_at DESC, s.id DESC",
    )?;
    stmt.query_and_then(params![uuid_text(repo.0)], |row| {
        Ok(OpenWorktree {
            session: SessionId(uuid_col(row, 0, "session.id")?),
            task: opt_uuid_col(row, 1, "workstream.task")?.map(TaskId),
            path: path_col(row, 2)?,
            branch: row.get(3)?,
            started_at: ts_col(row, 4, "session.started_at")?,
            synced_tip: row.get(5)?,
        })
    })?
    .collect()
}

pub fn set_synced(
    conn: &Connection,
    id: SessionId,
    tip: &str,
    head: &str,
    at: OffsetDateTime,
) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET synced_tip = ?2, synced_head = ?3, synced_at = ?4 WHERE id = ?1",
        params![uuid_text(id.0), tip, head, ts_text(at)?],
    )?;
    Ok(n > 0)
}

pub fn worktree_removed(conn: &Connection, id: SessionId, at: OffsetDateTime) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET worktree_removed_at = ?2 WHERE id = ?1 AND worktree IS NOT NULL",
        params![uuid_text(id.0), ts_text(at)?],
    )?;
    Ok(n > 0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub repo: Option<RepoId>,
    pub title: Option<String>,
    pub branch: Option<String>,
}

pub fn placed(conn: &Connection, id: SessionId) -> Result<Option<Placed>> {
    opt(conn.query_row_and_then(
        "SELECT COALESCE(s.repo, w.repo), s.title, COALESCE(s.worktree_branch, s.base_branch) \
         FROM session s LEFT JOIN workstream w ON w.id = s.workstream WHERE s.id = ?1",
        params![uuid_text(id.0)],
        |row| {
            Ok(Placed {
                repo: opt_uuid_col(row, 0, "session.repo")?.map(RepoId),
                title: row.get(1)?,
                branch: row.get(2)?,
            })
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Store, repos, tasks, workstreams};
    use time::macros::datetime;

    #[test]
    fn a_transcript_lies_under_sessions_by_id() {
        let id = SessionId::new();
        let p = transcript_path(Path::new("/data"), id);
        assert_eq!(
            p,
            Path::new("/data/sessions").join(format!("{}.jsonl", id.0))
        );
    }

    fn sample(ws: Option<WorkstreamId>) -> Session {
        Session {
            id: SessionId::new(),
            workstream: ws,
            harness: "harness-a".into(),
            model: "model-a".into(),
            started_at: datetime!(2026-01-02 03:04:05 UTC),
            ended_at: None,
            transcript_path: "/data/t/1.jsonl".into(),
        }
    }

    fn seed_ws(s: &Store) -> crate::domain::Workstream {
        let r = repos::tests::sample("/src/acme");
        repos::insert(s.conn(), &r).unwrap();
        let t = tasks::tests::sample("t", None);
        tasks::insert(s.conn(), &t).unwrap();
        let w = workstreams::tests::sample(t.id, r.id, "b");
        workstreams::insert(s.conn(), &w).unwrap();
        w
    }

    #[test]
    fn placed_names_the_repo_title_and_the_branch_the_session_worked_on() {
        let s = Store::open_in_memory().unwrap();
        let r = repos::tests::sample("/src/acme");
        repos::insert(s.conn(), &r).unwrap();
        let row = sample(None);
        insert(s.conn(), &row).unwrap();
        let bare = placed(s.conn(), row.id).unwrap().unwrap();
        assert_eq!((bare.repo, bare.title, bare.branch), (None, None, None));
        let o = Origin {
            repo: r.id,
            branch: Some("main".into()),
            title: "fix the login".into(),
            profile: None,
        };
        set_origin(s.conn(), row.id, &o).unwrap();
        let got = placed(s.conn(), row.id).unwrap().unwrap();
        assert_eq!(got.repo, Some(r.id));
        assert_eq!(got.title.as_deref(), Some("fix the login"));
        assert_eq!(got.branch.as_deref(), Some("main"));
        set_worktree(s.conn(), row.id, Path::new("/w/x"), Some("mono/x")).unwrap();
        let wt = placed(s.conn(), row.id).unwrap().unwrap();
        assert_eq!(wt.branch.as_deref(), Some("mono/x"));
        assert!(placed(s.conn(), SessionId::new()).unwrap().is_none());
    }

    #[test]
    fn crud_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let w = seed_ws(&s);
        let c = s.conn();
        let mut x = sample(Some(w.id));
        insert(c, &x).unwrap();
        assert_eq!(get(c, x.id).unwrap(), Some(x.clone()));
        x.model = "model-b".into();
        x.ended_at = Some(datetime!(2026-01-02 04:00:00 UTC));
        assert!(update(c, &x).unwrap());
        assert_eq!(get(c, x.id).unwrap(), Some(x.clone()));
        assert_eq!(for_workstream(c, w.id).unwrap(), vec![x.clone()]);
        assert!(delete(c, x.id).unwrap());
        assert!(!delete(c, x.id).unwrap());
        assert!(!update(c, &x).unwrap());
        assert_eq!(get(c, x.id).unwrap(), None);
    }

    #[test]
    fn about_names_the_task_the_own_branch_and_the_transcript() {
        let s = Store::open_in_memory().unwrap();
        let w = seed_ws(&s);
        let c = s.conn();
        let (bound, own) = (sample(Some(w.id)), sample(None));
        insert(c, &bound).unwrap();
        insert(c, &own).unwrap();
        set_worktree(c, own.id, Path::new("/w/0a0b0c0d"), Some("mc/0a0b0c0d")).unwrap();
        let a = about(c, bound.id).unwrap().unwrap();
        assert_eq!((a.task.as_deref(), a.worktree_branch), (Some("t"), None));
        assert_eq!(a.transcript_path, bound.transcript_path);
        let b = about(c, own.id).unwrap().unwrap();
        assert_eq!(
            (b.task, b.worktree_branch.as_deref()),
            (None, Some("mc/0a0b0c0d"))
        );
        assert_eq!(about(c, SessionId::new()).unwrap(), None);
    }

    #[test]
    fn end_and_running() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b) = (sample(None), sample(None));
        insert(c, &a).unwrap();
        insert(c, &b).unwrap();
        let at = datetime!(2026-02-01 00:00:00 UTC);
        assert!(end(c, a.id, at).unwrap());
        assert_eq!(get(c, a.id).unwrap().unwrap().ended_at, Some(at));
        assert_eq!(running(c).unwrap(), vec![b]);
        assert!(!end(c, SessionId::new(), at).unwrap());
    }

    #[test]
    fn a_crashed_row_is_closed_as_interrupted_at_its_last_write() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = repos::tests::sample("/src/acme");
        repos::insert(c, &r).unwrap();
        let (mut written, mut missing, mut done) = (sample(None), sample(None), sample(None));
        written.transcript_path = dir.path().join("w.jsonl");
        let last = datetime!(2026-01-02 05:00:00 UTC);
        let f = std::fs::File::create(&written.transcript_path).unwrap();
        f.set_modified(last.into()).unwrap();
        missing.transcript_path = dir.path().join("gone.jsonl");
        done.ended_at = Some(datetime!(2026-01-02 04:00:00 UTC));
        for x in [&written, &missing, &done] {
            insert(c, x).unwrap();
            let o = Origin {
                repo: r.id,
                branch: None,
                title: "t".into(),
                profile: None,
            };
            set_origin(c, x.id, &o).unwrap();
        }
        let now = datetime!(2026-03-01 00:00:00 UTC);
        assert_eq!(close_orphans(c, now).unwrap(), 2);
        assert_eq!(running(c).unwrap(), vec![], "nothing is left running");
        let ended = |id| get(c, id).unwrap().unwrap().ended_at;
        assert_eq!(ended(written.id), Some(last), "its last write");
        assert_eq!(ended(missing.id), Some(now), "no file: now");
        assert_eq!(ended(done.id), done.ended_at, "an ended row is kept");
        let listed = for_repo(c, r.id).unwrap();
        let cut = |id| listed.iter().find(|l| l.id == id).unwrap().interrupted;
        assert!(cut(written.id) && cut(missing.id));
        assert!(!cut(done.id), "it ended by its own run");
        assert_eq!(close_orphans(c, now).unwrap(), 0, "idempotent");
        assert!(reopen_and_end(c, written.id));
        let listed = for_repo(c, r.id).unwrap();
        let cut = |id| listed.iter().find(|l| l.id == id).unwrap().interrupted;
        assert!(!cut(written.id), "a clean end clears the mark");
    }

    fn reopen_and_end(c: &Connection, id: SessionId) -> bool {
        let mut row = get(c, id).unwrap().unwrap();
        row.ended_at = None;
        update(c, &row).unwrap();
        end(c, id, datetime!(2026-03-02 00:00:00 UTC)).unwrap()
    }

    #[test]
    fn a_last_write_outside_the_run_is_held_inside_it() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (mut early, mut late) = (sample(None), sample(None));
        early.transcript_path = dir.path().join("e.jsonl");
        late.transcript_path = dir.path().join("l.jsonl");
        let stamp = |p: &Path, t: OffsetDateTime| {
            let f = std::fs::File::create(p).unwrap();
            f.set_modified(t.into()).unwrap();
        };
        stamp(&early.transcript_path, datetime!(2025-01-01 00:00:00 UTC));
        stamp(&late.transcript_path, datetime!(2027-01-01 00:00:00 UTC));
        insert(c, &early).unwrap();
        insert(c, &late).unwrap();
        let now = datetime!(2026-03-01 00:00:00 UTC);
        assert_eq!(close_orphans(c, now).unwrap(), 2);
        let ended = |id| get(c, id).unwrap().unwrap().ended_at;
        assert_eq!(ended(early.id), Some(early.started_at), "not before start");
        assert_eq!(ended(late.id), Some(now), "not after now");
    }

    #[test]
    fn dangling_workstream_is_refused() {
        let s = Store::open_in_memory().unwrap();
        let err = insert(s.conn(), &sample(Some(WorkstreamId::new()))).unwrap_err();
        assert!(err.is_foreign_key_violation());
    }

    #[test]
    fn deleting_workstream_clears_the_link_but_keeps_the_session() {
        let s = Store::open_in_memory().unwrap();
        let w = seed_ws(&s);
        let x = sample(Some(w.id));
        insert(s.conn(), &x).unwrap();
        workstreams::delete(s.conn(), w.id).unwrap();
        assert_eq!(get(s.conn(), x.id).unwrap().unwrap().workstream, None);
    }

    #[test]
    fn deleting_task_cascades_workstream_but_session_survives() {
        let s = Store::open_in_memory().unwrap();
        let w = seed_ws(&s);
        let x = sample(Some(w.id));
        insert(s.conn(), &x).unwrap();
        tasks::delete(s.conn(), w.task).unwrap();
        assert_eq!(workstreams::get(s.conn(), w.id).unwrap(), None);
        let kept = get(s.conn(), x.id).unwrap().unwrap();
        assert_eq!(kept.workstream, None);
    }

    #[test]
    fn origin_lists_a_repos_sessions_newest_first() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = repos::tests::sample("/src/acme");
        repos::insert(c, &r).unwrap();
        let (mut a, mut b, other) = (sample(None), sample(None), sample(None));
        b.started_at = datetime!(2026-01-03 00:00:00 UTC);
        a.ended_at = Some(datetime!(2026-01-02 05:00:00 UTC));
        for x in [&a, &b, &other] {
            insert(c, x).unwrap();
        }
        assert_eq!(for_repo(c, r.id).unwrap(), vec![]);
        let o = Origin {
            repo: r.id,
            branch: Some("ENG-1-login".into()),
            title: "Fix the login".into(),
            profile: None,
        };
        assert!(set_origin(c, a.id, &o).unwrap());
        let o2 = Origin {
            branch: None,
            profile: Some("work".into()),
            ..o.clone()
        };
        assert!(set_origin(c, b.id, &o2).unwrap());
        assert!(!set_origin(c, SessionId::new(), &o).unwrap());
        let got = for_repo(c, r.id).unwrap();
        assert_eq!(got.iter().map(|l| l.id).collect::<Vec<_>>(), [b.id, a.id]);
        assert_eq!(got[1].branch.as_deref(), Some("ENG-1-login"));
        assert_eq!(got[1].title.as_deref(), Some("Fix the login"));
        assert_eq!(got[1].ended_at, a.ended_at);
        assert_eq!(got[0].profile.as_deref(), Some("work"));
        assert_eq!(got[0].model, "model-a");
        repos::delete(c, r.id).unwrap();
        assert!(get(c, a.id).unwrap().is_some(), "the row outlives the repo");
    }

    #[test]
    fn a_restart_changes_only_the_profile_of_its_row() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = repos::tests::sample("/src/acme");
        repos::insert(c, &r).unwrap();
        let a = sample(None);
        insert(c, &a).unwrap();
        let o = Origin {
            repo: r.id,
            branch: Some("ENG-1-login".into()),
            title: "Fix the login".into(),
            profile: None,
        };
        set_origin(c, a.id, &o).unwrap();
        assert_eq!(profile_of(c, a.id).unwrap(), None);
        assert!(set_profile(c, a.id, Some("work")).unwrap());
        assert_eq!(profile_of(c, a.id).unwrap().as_deref(), Some("work"));
        assert_eq!(profile_of(c, SessionId::new()).unwrap(), None, "no row");
        let got = &for_repo(c, r.id).unwrap()[0];
        assert_eq!(got.profile.as_deref(), Some("work"));
        assert_eq!(got.branch.as_deref(), Some("ENG-1-login"), "kept");
        assert_eq!(got.title.as_deref(), Some("Fix the login"), "kept");
        assert!(set_profile(c, a.id, None).unwrap());
        assert_eq!(for_repo(c, r.id).unwrap()[0].profile, None, "cleared");
        assert!(!set_profile(c, SessionId::new(), None).unwrap());
    }

    #[test]
    fn a_repo_lists_at_most_its_newest_sessions() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = repos::tests::sample("/src/acme");
        repos::insert(c, &r).unwrap();
        let o = Origin {
            repo: r.id,
            branch: None,
            title: "t".into(),
            profile: None,
        };
        let base = datetime!(2026-01-01 00:00:00 UTC);
        for i in 0..=LISTED_MAX {
            let mut x = sample(None);
            x.started_at = base + time::Duration::minutes(i64::try_from(i).unwrap());
            insert(c, &x).unwrap();
            set_origin(c, x.id, &o).unwrap();
        }
        let got = for_repo(c, r.id).unwrap();
        assert_eq!(got.len(), LISTED_MAX);
        assert!(got[0].started_at > got[LISTED_MAX - 1].started_at);
        assert!(
            got.iter().all(|l| l.started_at != base),
            "the oldest is dropped"
        );
    }

    #[test]
    fn a_session_repo_is_its_origin_else_its_workstreams() {
        let s = Store::open_in_memory().unwrap();
        let w = seed_ws(&s);
        let c = s.conn();
        let (via_ws, via_origin, none) = (sample(Some(w.id)), sample(None), sample(None));
        for x in [&via_ws, &via_origin, &none] {
            insert(c, x).unwrap();
        }
        let o = Origin {
            repo: w.repo,
            branch: None,
            title: "t".into(),
            profile: None,
        };
        set_origin(c, via_origin.id, &o).unwrap();
        assert_eq!(repo_of(c, via_ws.id).unwrap(), Some(w.repo));
        assert_eq!(repo_of(c, via_origin.id).unwrap(), Some(w.repo));
        assert_eq!(repo_of(c, none.id).unwrap(), None);
        assert_eq!(repo_of(c, SessionId::new()).unwrap(), None);
        let mut pairs = repo_pairs(c).unwrap();
        pairs.sort();
        let rid = uuid_text(w.repo.0);
        let mut want = vec![
            (uuid_text(via_ws.id.0), rid.clone()),
            (uuid_text(via_origin.id.0), rid),
        ];
        want.sort();
        assert_eq!(pairs, want);
    }

    #[test]
    fn worktrees_are_recorded_listed_by_task_and_removed() {
        let s = Store::open_in_memory().unwrap();
        let w = seed_ws(&s);
        let c = s.conn();
        let (a, mut b, none) = (sample(Some(w.id)), sample(None), sample(None));
        b.started_at = datetime!(2026-01-03 00:00:00 UTC);
        for x in [&a, &b, &none] {
            insert(c, x).unwrap();
            let o = Origin {
                repo: w.repo,
                branch: None,
                title: "t".into(),
                profile: None,
            };
            set_origin(c, x.id, &o).unwrap();
        }
        let wt = Path::new("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
        assert!(set_worktree(c, a.id, wt, Some("b")).unwrap());
        let other = Path::new("/srv/acme/widget/.monochrome-worktrees/1a1b1c1d");
        assert!(set_worktree(c, b.id, other, None).unwrap());
        assert!(!set_worktree(c, SessionId::new(), wt, None).unwrap());
        let open = open_worktrees(c, w.repo).unwrap();
        assert_eq!(open.len(), 2);
        assert_eq!((open[0].session, open[0].task), (b.id, None));
        assert_eq!(open[1].task, Some(w.task), "through the workstream");
        assert_eq!(open[1].branch.as_deref(), Some("b"));
        assert_eq!(open[1].path, wt);
        let listed = for_repo(c, w.repo).unwrap();
        let of = |id| listed.iter().find(|l| l.id == id).unwrap().worktree.clone();
        assert_eq!(of(a.id).as_deref(), Some(wt));
        assert_eq!(of(none.id), None);
        let at = datetime!(2026-01-04 00:00:00 UTC);
        assert!(worktree_removed(c, a.id, at).unwrap());
        assert!(!worktree_removed(c, none.id, at).unwrap(), "it had none");
        assert_eq!(open_worktrees(c, w.repo).unwrap().len(), 1);
        let listed = for_repo(c, w.repo).unwrap();
        let row = |id| listed.iter().find(|l| l.id == id).unwrap();
        assert_eq!(row(a.id).worktree, None);
        assert_eq!(
            row(a.id).removed_worktree.as_deref(),
            Some(wt),
            "it ran there"
        );
        assert_eq!(row(b.id).removed_worktree, None, "still kept");
        assert_eq!(row(none.id).removed_worktree, None, "ran at the root");
    }

    #[test]
    fn a_sync_is_recorded_on_the_row_and_read_back() {
        let s = Store::open_in_memory().unwrap();
        let w = seed_ws(&s);
        let c = s.conn();
        let a = sample(Some(w.id));
        insert(c, &a).unwrap();
        let o = Origin {
            repo: w.repo,
            branch: None,
            title: "t".into(),
            profile: None,
        };
        set_origin(c, a.id, &o).unwrap();
        let wt = Path::new("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
        set_worktree(c, a.id, wt, Some("b")).unwrap();
        assert_eq!(open_worktrees(c, w.repo).unwrap()[0].synced_tip, None);
        let at = datetime!(2026-01-04 00:00:00 UTC);
        assert!(set_synced(c, a.id, "aa11", "bb22", at).unwrap());
        assert!(!set_synced(c, SessionId::new(), "aa11", "bb22", at).unwrap());
        let open = open_worktrees(c, w.repo).unwrap();
        assert_eq!(open[0].synced_tip.as_deref(), Some("aa11"));
        let listed = &for_repo(c, w.repo).unwrap()[0];
        assert_eq!(listed.synced_tip.as_deref(), Some("aa11"));
        assert_eq!(listed.synced_head.as_deref(), Some("bb22"));
    }

    #[test]
    fn a_branch_title_is_stored_as_written() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = repos::tests::sample("/src/acme");
        repos::insert(c, &r).unwrap();
        for title in [
            "Session on ENG-1-teleport-lab-rotate",
            "ENG-1 Rotate the teleport lab host certificates",
        ] {
            let x = sample(None);
            insert(c, &x).unwrap();
            let o = Origin {
                repo: r.id,
                branch: Some("ENG-1-teleport-lab-rotate".into()),
                title: title.into(),
                profile: None,
            };
            set_origin(c, x.id, &o).unwrap();
            let got = for_repo(c, r.id).unwrap();
            let row = got.iter().find(|l| l.id == x.id).unwrap();
            assert_eq!(row.title.as_deref(), Some(title));
        }
    }

    fn listed_in(c: &Connection, repo: RepoId) -> Session {
        let x = sample(None);
        insert(c, &x).unwrap();
        let o = Origin {
            repo,
            branch: Some("main".into()),
            title: "Session on main".into(),
            profile: None,
        };
        set_origin(c, x.id, &o).unwrap();
        x
    }

    #[test]
    fn a_rename_and_an_archive_are_listed_and_undone() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = repos::tests::sample("/src/acme");
        repos::insert(c, &r).unwrap();
        let x = listed_in(c, r.id);
        let row = |c| for_repo(c, r.id).unwrap().remove(0);
        assert_eq!((row(c).name, row(c).archived), (None, false));
        assert!(rename(c, x.id, Some("  zabbix proxy firewall ")).unwrap());
        assert_eq!(row(c).name.as_deref(), Some("zabbix proxy firewall"));
        assert_eq!(
            row(c).title.as_deref(),
            Some("Session on main"),
            "origin kept"
        );
        let n = named(c, x.id).unwrap().unwrap();
        assert_eq!(n.title.as_deref(), Some("zabbix proxy firewall"));
        assert!(rename(c, x.id, Some("   ")).unwrap());
        assert_eq!(row(c).name, None, "a blank name restores the title");
        assert!(set_archived(c, x.id, Some(datetime!(2026-01-04 00:00:00 UTC))).unwrap());
        assert!(row(c).archived);
        assert!(set_archived(c, x.id, None).unwrap());
        assert!(!row(c).archived);
        assert!(!rename(c, SessionId::new(), Some("x")).unwrap());
    }

    #[test]
    fn forget_drops_the_row_and_its_files_under_sessions_only() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = repos::tests::sample("/src/acme");
        repos::insert(c, &r).unwrap();
        let inside = listed_in(c, r.id);
        let outside = listed_in(c, r.id);
        std::fs::create_dir_all(dir.path().join(TRANSCRIPTS)).unwrap();
        let own = transcript_path(dir.path(), inside.id);
        let stray = dir.path().join("elsewhere.jsonl");
        for (x, path) in [(&inside, &own), (&outside, &stray)] {
            std::fs::write(path, "{}").unwrap();
            let mut row = get(c, x.id).unwrap().unwrap();
            row.transcript_path.clone_from(path);
            update(c, &row).unwrap();
        }
        std::fs::write(own.with_extension("mcp.json"), "{}").unwrap();
        assert_eq!(ids_of_repo(c, r.id).unwrap().len(), 2);
        assert!(forget(c, dir.path(), inside.id).unwrap());
        assert!(get(c, inside.id).unwrap().is_none());
        assert!(!own.exists() && !own.with_extension("mcp.json").exists());
        assert!(forget(c, dir.path(), outside.id).unwrap());
        assert!(stray.exists(), "a file outside sessions is never removed");
        assert!(!forget(c, dir.path(), inside.id).unwrap(), "already gone");
        assert!(ids_of_repo(c, r.id).unwrap().is_empty());
    }
}
