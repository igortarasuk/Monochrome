use std::collections::HashSet;

use rusqlite::{Connection, Row, params};

use super::codec::{
    Error, MAX_DEPTH, Result, atomic, enum_col, enum_text, json_col, json_text, now_text, opt,
    opt_uuid_col, uuid_col, uuid_text,
};
use crate::domain::{Stage, Task, TaskId};
use crate::redact::Redacted;

fn from_row(row: &Row) -> Result<Task> {
    Ok(Task {
        id: TaskId(uuid_col(row, 0, "task.id")?),
        parent: opt_uuid_col(row, 1, "task.parent")?.map(TaskId),
        source: json_col(row, 2, "task.source")?,
        title: row.get(3)?,
        purpose: row.get(4)?,
        stage: enum_col(row, 5, "task.stage")?,
        tags: json_col(row, 6, "task.tags")?,
        blocked_by: json_col(row, 7, "task.blocked_by")?,
    })
}

fn check_parent(conn: &Connection, id: TaskId, parent: Option<TaskId>) -> Result<()> {
    let Some(parent) = parent else { return Ok(()) };
    if parent == id || subtree(conn, id)?.iter().any(|t| t.id == parent) {
        return Err(Error::Cycle);
    }
    Ok(())
}

/// Title and purpose name hashes, ids and branches the agent acts on: precise masking.
fn masked(text: &str) -> Redacted {
    Redacted::precise(text)
}

/// The task as `insert` and `update` store it, so a caller comparing text from outside with a
/// stored task compares like with like.
pub fn as_stored(t: &Task) -> Task {
    Task {
        title: masked(&t.title).into_string(),
        purpose: masked(&t.purpose).into_string(),
        ..t.clone()
    }
}

pub fn insert(conn: &Connection, t: &Task) -> Result<()> {
    check_parent(conn, t.id, t.parent)?;
    conn.execute(
        "INSERT INTO task (id, parent, source, title, purpose, stage, tags, blocked_by, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            uuid_text(t.id.0),
            t.parent.map(|p| uuid_text(p.0)),
            json_text(&t.source)?,
            masked(&t.title),
            masked(&t.purpose),
            enum_text(&t.stage)?,
            json_text(&t.tags)?,
            json_text(&t.blocked_by)?,
            now_text()?
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: TaskId) -> Result<Option<Task>> {
    opt(conn.query_row_and_then(
        "SELECT id, parent, source, title, purpose, stage, tags, blocked_by FROM task \
         WHERE id = ?1",
        params![uuid_text(id.0)],
        from_row,
    ))
}

pub fn list(conn: &Connection) -> Result<Vec<Task>> {
    let mut stmt = conn.prepare(
        "SELECT id, parent, source, title, purpose, stage, tags, blocked_by FROM task \
         ORDER BY id",
    )?;
    stmt.query_and_then([], from_row)?.collect()
}

pub fn roots(conn: &Connection) -> Result<Vec<Task>> {
    let mut stmt = conn.prepare(
        "SELECT id, parent, source, title, purpose, stage, tags, blocked_by FROM task \
         WHERE parent IS NULL ORDER BY id",
    )?;
    stmt.query_and_then([], from_row)?.collect()
}

pub fn update(conn: &Connection, t: &Task) -> Result<bool> {
    check_parent(conn, t.id, t.parent)?;
    let n = conn.execute(
        "UPDATE task SET parent = ?2, source = ?3, title = ?4, purpose = ?5, stage = ?6, \
         tags = ?7, blocked_by = ?8, updated_at = ?9 WHERE id = ?1",
        params![
            uuid_text(t.id.0),
            t.parent.map(|p| uuid_text(p.0)),
            json_text(&t.source)?,
            masked(&t.title),
            masked(&t.purpose),
            enum_text(&t.stage)?,
            json_text(&t.tags)?,
            json_text(&t.blocked_by)?,
            now_text()?
        ],
    )?;
    Ok(n > 0)
}

pub fn set_purpose(conn: &Connection, id: TaskId, purpose: &Redacted) -> Result<bool> {
    let n = conn.execute(
        "UPDATE task SET purpose = ?2, updated_at = ?3 WHERE id = ?1",
        params![uuid_text(id.0), purpose, now_text()?],
    )?;
    Ok(n > 0)
}

pub fn set_stage(conn: &Connection, id: TaskId, stage: Stage) -> Result<bool> {
    let n = conn.execute(
        "UPDATE task SET stage = ?2, updated_at = ?3 WHERE id = ?1",
        params![uuid_text(id.0), enum_text(&stage)?, now_text()?],
    )?;
    Ok(n > 0)
}

pub fn delete(conn: &Connection, id: TaskId) -> Result<bool> {
    atomic(conn, || {
        let key = uuid_text(id.0);
        conn.execute(
            "UPDATE task SET blocked_by = ( \
                 SELECT json_group_array(value) FROM json_each(task.blocked_by) \
                 WHERE value <> ?1) \
             WHERE EXISTS (SELECT 1 FROM json_each(task.blocked_by) WHERE value = ?1)",
            params![key],
        )?;
        Ok(conn.execute("DELETE FROM task WHERE id = ?1", params![key])? > 0)
    })
}

pub fn children(conn: &Connection, parent: TaskId) -> Result<Vec<Task>> {
    let mut stmt = conn.prepare(
        "SELECT id, parent, source, title, purpose, stage, tags, blocked_by FROM task \
         WHERE parent = ?1 ORDER BY id",
    )?;
    stmt.query_and_then(params![uuid_text(parent.0)], from_row)?
        .collect()
}

pub fn ancestors(conn: &Connection, id: TaskId) -> Result<Vec<Task>> {
    let mut seen = HashSet::from([id]);
    let mut out = Vec::new();
    let mut cur = get(conn, id)?.and_then(|t| t.parent);
    while let Some(pid) = cur {
        if !seen.insert(pid) {
            break;
        }
        if out.len() >= MAX_DEPTH {
            return Err(Error::DepthExceeded);
        }
        let Some(p) = get(conn, pid)? else { break };
        cur = p.parent;
        out.push(p);
    }
    Ok(out)
}

pub fn subtree(conn: &Connection, id: TaskId) -> Result<Vec<Task>> {
    let Some(root) = get(conn, id)? else {
        return Ok(Vec::new());
    };
    let mut seen = HashSet::from([id]);
    let mut out = vec![root];
    let mut level = 0..1;
    let mut depth = 0;
    while !level.is_empty() {
        depth += 1;
        if depth > MAX_DEPTH {
            return Err(Error::DepthExceeded);
        }
        let start = out.len();
        for i in level {
            let parent = out[i].id;
            for c in children(conn, parent)? {
                if seen.insert(c.id) {
                    out.push(c);
                }
            }
        }
        level = start..out.len();
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::domain::TaskSource;
    use crate::store::Store;

    pub(crate) fn sample(title: &str, parent: Option<TaskId>) -> Task {
        Task {
            id: TaskId::new(),
            parent,
            source: TaskSource::Local,
            title: title.into(),
            purpose: String::new(),
            stage: Stage::Todo,
            tags: vec![],
            blocked_by: vec![],
        }
    }

    fn ids(v: &[Task]) -> Vec<TaskId> {
        v.iter().map(|t| t.id).collect()
    }

    #[test]
    fn crud_round_trip_with_json_columns() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let other = sample("other", None);
        insert(c, &other).unwrap();
        let mut t = sample("ENG-1", None);
        t.source = TaskSource::Linear {
            identifier: "ENG-1".into(),
            url: "https://example.com/ENG-1".into(),
        };
        t.tags = vec!["infra".into(), "q4".into()];
        t.blocked_by = vec![other.id];
        t.purpose = "why".into();
        insert(c, &t).unwrap();
        assert_eq!(get(c, t.id).unwrap(), Some(t.clone()));

        t.stage = Stage::Review;
        t.title = "renamed".into();
        t.tags.clear();
        assert!(update(c, &t).unwrap());
        assert_eq!(get(c, t.id).unwrap(), Some(t.clone()));

        assert_eq!(list(c).unwrap().len(), 2);
        assert!(delete(c, t.id).unwrap());
        assert!(!delete(c, t.id).unwrap());
        assert_eq!(get(c, t.id).unwrap(), None);
        assert!(!update(c, &t).unwrap());
    }

    #[test]
    fn purpose_and_stage_are_set_one_column_at_a_time() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let mut t = sample("t", None);
        t.tags = vec!["kept".into()];
        insert(c, &t).unwrap();
        assert!(set_purpose(c, t.id, &Redacted::precise("why")).unwrap());
        assert!(set_stage(c, t.id, Stage::Doing).unwrap());
        let got = get(c, t.id).unwrap().unwrap();
        assert_eq!((got.purpose.as_str(), got.stage), ("why", Stage::Doing));
        assert_eq!(got.tags, ["kept"]);
        assert!(!set_purpose(c, TaskId::new(), &Redacted::precise("x")).unwrap());
        assert!(!set_stage(c, TaskId::new(), Stage::Todo).unwrap());
    }

    #[test]
    fn update_stamps_updated_at() {
        let s = Store::open_in_memory().unwrap();
        let t = sample("a", None);
        insert(s.conn(), &t).unwrap();
        s.conn()
            .execute("UPDATE task SET updated_at = 'old'", [])
            .unwrap();
        update(s.conn(), &t).unwrap();
        let v: String = s
            .conn()
            .query_row("SELECT updated_at FROM task", [], |r| r.get(0))
            .unwrap();
        assert_ne!(v, "old");
    }

    #[test]
    fn missing_parent_is_a_foreign_key_violation() {
        let s = Store::open_in_memory().unwrap();
        let err = insert(s.conn(), &sample("a", Some(TaskId::new()))).unwrap_err();
        assert!(err.is_foreign_key_violation());
    }

    #[test]
    fn tree_queries() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let root = sample("root", None);
        insert(c, &root).unwrap();
        let a = sample("a", Some(root.id));
        insert(c, &a).unwrap();
        let b = sample("b", Some(root.id));
        insert(c, &b).unwrap();
        let a1 = sample("a1", Some(a.id));
        insert(c, &a1).unwrap();
        let stray = sample("stray", None);
        insert(c, &stray).unwrap();

        assert_eq!(ids(&children(c, root.id).unwrap()), vec![a.id, b.id]);
        assert!(children(c, a1.id).unwrap().is_empty());
        assert_eq!(ids(&ancestors(c, a1.id).unwrap()), vec![a.id, root.id]);
        assert!(ancestors(c, root.id).unwrap().is_empty());
        assert_eq!(
            ids(&subtree(c, root.id).unwrap()),
            vec![root.id, a.id, b.id, a1.id]
        );
        assert_eq!(ids(&subtree(c, a.id).unwrap()), vec![a.id, a1.id]);
        assert!(subtree(c, TaskId::new()).unwrap().is_empty());
        assert_eq!(ids(&roots(c).unwrap()), vec![root.id, stray.id]);
    }

    #[test]
    fn cyclic_parent_is_refused() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let a = sample("a", None);
        insert(c, &a).unwrap();
        let b = sample("b", Some(a.id));
        insert(c, &b).unwrap();
        let g = sample("g", Some(b.id));
        insert(c, &g).unwrap();
        let mut a2 = a.clone();
        a2.parent = Some(a.id);
        assert!(matches!(update(c, &a2), Err(Error::Cycle)));
        a2.parent = Some(g.id);
        assert!(matches!(update(c, &a2), Err(Error::Cycle)));
        let mut selfish = sample("s", None);
        selfish.parent = Some(selfish.id);
        assert!(matches!(insert(c, &selfish), Err(Error::Cycle)));
        assert_eq!(get(c, a.id).unwrap().unwrap().parent, None);
        let mut g2 = g;
        g2.parent = Some(a.id);
        assert!(update(c, &g2).unwrap());
    }

    #[test]
    fn walks_stop_on_corrupt_cycle_and_cap_depth() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let a = sample("a", None);
        insert(c, &a).unwrap();
        let b = sample("b", Some(a.id));
        insert(c, &b).unwrap();
        c.execute(
            "UPDATE task SET parent = ?1 WHERE id = ?2",
            params![uuid_text(b.id.0), uuid_text(a.id.0)],
        )
        .unwrap();
        assert_eq!(ids(&ancestors(c, a.id).unwrap()), vec![b.id]);
        assert_eq!(ids(&subtree(c, a.id).unwrap()), vec![a.id, b.id]);

        let mut parent = None;
        let mut first = None;
        for i in 0..=MAX_DEPTH + 1 {
            let t = sample(&i.to_string(), parent);
            insert(c, &t).unwrap();
            first.get_or_insert(t.id);
            parent = Some(t.id);
        }
        assert!(matches!(
            ancestors(c, parent.unwrap()),
            Err(Error::DepthExceeded)
        ));
        assert!(matches!(
            subtree(c, first.unwrap()),
            Err(Error::DepthExceeded)
        ));
    }

    #[test]
    fn delete_removes_id_from_blocked_by() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (x, y) = (sample("x", None), sample("y", None));
        insert(c, &x).unwrap();
        insert(c, &y).unwrap();
        let mut a = sample("a", None);
        a.blocked_by = vec![x.id, y.id];
        let mut b = sample("b", None);
        b.blocked_by = vec![x.id];
        let free = sample("free", None);
        for t in [&a, &b, &free] {
            insert(c, t).unwrap();
        }
        assert!(delete(c, x.id).unwrap());
        assert_eq!(get(c, a.id).unwrap().unwrap().blocked_by, vec![y.id]);
        assert!(get(c, b.id).unwrap().unwrap().blocked_by.is_empty());
        assert!(get(c, free.id).unwrap().unwrap().blocked_by.is_empty());
        assert!(!delete(c, x.id).unwrap());
    }

    #[test]
    fn deleting_parent_orphans_children() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let p = sample("p", None);
        insert(c, &p).unwrap();
        let k = sample("k", Some(p.id));
        insert(c, &k).unwrap();
        delete(c, p.id).unwrap();
        assert_eq!(get(c, k.id).unwrap().unwrap().parent, None);
    }

    #[test]
    fn tasks_that_differ_by_a_hash_keep_it_and_get_their_own_branches() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b) = (
            "9fceb02d0ae598e95dc970b74767f19372d61af8",
            "3f2a9c1e8b7d6a5f4e3d2c1b0a9f8e7d6c5b4a39",
        );
        let first = sample(&format!("Revert {a}"), None);
        let second = sample(&format!("Revert {b}"), None);
        insert(c, &first).unwrap();
        insert(c, &second).unwrap();
        let (first, second) = (
            get(c, first.id).unwrap().unwrap(),
            get(c, second.id).unwrap().unwrap(),
        );
        assert_eq!(first.title, format!("Revert {a}"));
        let name = crate::rules::branch_name::for_task;
        assert_ne!(name(&first), name(&second));
        let mut keyed = sample("Rotate ghp_FAKEfakeFAKEfake0123456789abcdefABCD now", None);
        keyed.purpose = "TOKEN=abc123fake".into();
        insert(c, &keyed).unwrap();
        let stored = get(c, keyed.id).unwrap().unwrap();
        assert!(!stored.title.contains("FAKEfake"), "{}", stored.title);
        assert!(!stored.purpose.contains("abc123fake"), "{}", stored.purpose);
        assert_eq!(as_stored(&keyed), stored);
    }
}
