use rusqlite::{Connection, Row, params};

use super::codec::{
    Result, enum_col, enum_text, json_text, opt, opt_json_col, uuid_col, uuid_text,
};
use crate::domain::{MergeRequest, RepoId, TaskId, Workstream, WorkstreamId};

fn from_row(row: &Row) -> Result<Workstream> {
    Ok(Workstream {
        id: WorkstreamId(uuid_col(row, 0, "workstream.id")?),
        task: TaskId(uuid_col(row, 1, "workstream.task")?),
        repo: RepoId(uuid_col(row, 2, "workstream.repo")?),
        branch: row.get(3)?,
        merge_request: opt_json_col(row, 4, "workstream.merge_request")?,
        stage: enum_col(row, 5, "workstream.stage")?,
    })
}

fn mr_text(w: &Workstream) -> Result<Option<String>> {
    w.merge_request.as_ref().map(json_text).transpose()
}

pub fn insert(conn: &Connection, w: &Workstream) -> Result<()> {
    conn.execute(
        "INSERT INTO workstream (id, task, repo, branch, merge_request, stage) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            uuid_text(w.id.0),
            uuid_text(w.task.0),
            uuid_text(w.repo.0),
            w.branch,
            mr_text(w)?,
            enum_text(&w.stage)?
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: WorkstreamId) -> Result<Option<Workstream>> {
    opt(conn.query_row_and_then(
        "SELECT id, task, repo, branch, merge_request, stage FROM workstream WHERE id = ?1",
        params![uuid_text(id.0)],
        from_row,
    ))
}

pub fn by_repo_branch(conn: &Connection, repo: RepoId, branch: &str) -> Result<Option<Workstream>> {
    opt(conn.query_row_and_then(
        "SELECT id, task, repo, branch, merge_request, stage FROM workstream \
         WHERE repo = ?1 AND branch = ?2",
        params![uuid_text(repo.0), branch],
        from_row,
    ))
}

pub fn for_task(conn: &Connection, task: TaskId) -> Result<Vec<Workstream>> {
    let mut stmt = conn.prepare(
        "SELECT id, task, repo, branch, merge_request, stage FROM workstream \
         WHERE task = ?1 ORDER BY id",
    )?;
    stmt.query_and_then(params![uuid_text(task.0)], from_row)?
        .collect()
}

pub fn for_repo(conn: &Connection, repo: RepoId) -> Result<Vec<Workstream>> {
    let mut stmt = conn.prepare(
        "SELECT id, task, repo, branch, merge_request, stage FROM workstream \
         WHERE repo = ?1 ORDER BY id",
    )?;
    stmt.query_and_then(params![uuid_text(repo.0)], from_row)?
        .collect()
}

pub fn update(conn: &Connection, w: &Workstream) -> Result<bool> {
    let n = conn.execute(
        "UPDATE workstream SET task = ?2, repo = ?3, branch = ?4, merge_request = ?5, \
         stage = ?6 WHERE id = ?1",
        params![
            uuid_text(w.id.0),
            uuid_text(w.task.0),
            uuid_text(w.repo.0),
            w.branch,
            mr_text(w)?,
            enum_text(&w.stage)?
        ],
    )?;
    Ok(n > 0)
}

pub fn set_merge_request(
    conn: &Connection,
    id: WorkstreamId,
    mr: Option<&MergeRequest>,
) -> Result<bool> {
    let text = mr.map(json_text).transpose()?;
    let n = conn.execute(
        "UPDATE workstream SET merge_request = ?2 WHERE id = ?1",
        params![uuid_text(id.0), text],
    )?;
    Ok(n > 0)
}

pub fn delete(conn: &Connection, id: WorkstreamId) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM workstream WHERE id = ?1",
        params![uuid_text(id.0)],
    )? > 0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::domain::{MergeRequest, MergeRequestState, Repo, Stage, Task};
    use crate::store::{Store, repos, tasks};

    fn seed(s: &Store) -> (Repo, Task) {
        let r = repos::tests::sample("/src/acme");
        repos::insert(s.conn(), &r).unwrap();
        let t = tasks::tests::sample("t", None);
        tasks::insert(s.conn(), &t).unwrap();
        (r, t)
    }

    pub(crate) fn sample(task: TaskId, repo: RepoId, branch: &str) -> Workstream {
        Workstream {
            id: WorkstreamId::new(),
            task,
            repo,
            branch: branch.into(),
            merge_request: None,
            stage: Stage::Doing,
        }
    }

    #[test]
    fn crud_round_trip_with_merge_request() {
        let s = Store::open_in_memory().unwrap();
        let (r, t) = seed(&s);
        let c = s.conn();
        let mut w = sample(t.id, r.id, "local/x");
        insert(c, &w).unwrap();
        assert_eq!(get(c, w.id).unwrap(), Some(w.clone()));
        w.merge_request = Some(MergeRequest {
            url: "https://example.com/mr/7".into(),
            number: 7,
            state: MergeRequestState::Approved,
        });
        w.stage = Stage::Review;
        assert!(update(c, &w).unwrap());
        assert_eq!(get(c, w.id).unwrap(), Some(w.clone()));
        assert_eq!(for_task(c, t.id).unwrap(), vec![w.clone()]);
        assert_eq!(for_repo(c, r.id).unwrap(), vec![w.clone()]);
        assert!(delete(c, w.id).unwrap());
        assert!(!delete(c, w.id).unwrap());
        assert!(!update(c, &w).unwrap());
    }

    #[test]
    fn set_merge_request_touches_only_its_column() {
        let s = Store::open_in_memory().unwrap();
        let (r, t) = seed(&s);
        let c = s.conn();
        let mut w = sample(t.id, r.id, "b");
        insert(c, &w).unwrap();
        w.stage = Stage::Review;
        assert!(update(c, &w).unwrap());
        let mr = MergeRequest {
            url: "https://example.com/mr/7".into(),
            number: 7,
            state: MergeRequestState::Open,
        };
        assert!(set_merge_request(c, w.id, Some(&mr)).unwrap());
        let got = get(c, w.id).unwrap().unwrap();
        assert_eq!(got.merge_request, Some(mr));
        assert_eq!((got.stage, got.branch.as_str()), (Stage::Review, "b"));
        assert!(set_merge_request(c, w.id, None).unwrap());
        assert_eq!(get(c, w.id).unwrap().unwrap().merge_request, None);
        assert!(!set_merge_request(c, WorkstreamId::new(), None).unwrap());
    }

    #[test]
    fn repo_branch_is_unique() {
        let s = Store::open_in_memory().unwrap();
        let (r, t) = seed(&s);
        let t2 = tasks::tests::sample("t2", None);
        tasks::insert(s.conn(), &t2).unwrap();
        insert(s.conn(), &sample(t.id, r.id, "b")).unwrap();
        let err = insert(s.conn(), &sample(t2.id, r.id, "b")).unwrap_err();
        assert!(err.is_unique_violation());
        let r2 = repos::tests::sample("/src/other");
        repos::insert(s.conn(), &r2).unwrap();
        insert(s.conn(), &sample(t2.id, r2.id, "b")).unwrap();
    }

    #[test]
    fn by_repo_branch_finds_exact_match() {
        let s = Store::open_in_memory().unwrap();
        let (r, t) = seed(&s);
        let w = sample(t.id, r.id, "feat");
        insert(s.conn(), &w).unwrap();
        assert_eq!(by_repo_branch(s.conn(), r.id, "feat").unwrap(), Some(w));
        assert_eq!(by_repo_branch(s.conn(), r.id, "fea").unwrap(), None);
        assert_eq!(
            by_repo_branch(s.conn(), RepoId::new(), "feat").unwrap(),
            None
        );
    }

    #[test]
    fn dangling_references_are_refused() {
        let s = Store::open_in_memory().unwrap();
        let (r, t) = seed(&s);
        let err = insert(s.conn(), &sample(TaskId::new(), r.id, "b")).unwrap_err();
        assert!(err.is_foreign_key_violation());
        let err = insert(s.conn(), &sample(t.id, RepoId::new(), "b")).unwrap_err();
        assert!(err.is_foreign_key_violation());
    }

    #[test]
    fn deleting_task_or_repo_cascades() {
        let s = Store::open_in_memory().unwrap();
        let (r, t) = seed(&s);
        let w1 = sample(t.id, r.id, "a");
        insert(s.conn(), &w1).unwrap();
        tasks::delete(s.conn(), t.id).unwrap();
        assert_eq!(get(s.conn(), w1.id).unwrap(), None);

        let t2 = tasks::tests::sample("t2", None);
        tasks::insert(s.conn(), &t2).unwrap();
        let w2 = sample(t2.id, r.id, "b");
        insert(s.conn(), &w2).unwrap();
        repos::delete(s.conn(), r.id).unwrap();
        assert_eq!(get(s.conn(), w2.id).unwrap(), None);
    }
}
