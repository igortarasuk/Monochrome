use rusqlite::{Connection, params};

use super::codec::{Result, opt, uuid_text};
use crate::domain::RepoId;

pub fn get(conn: &Connection, repo: RepoId) -> Result<Option<bool>> {
    opt(conn.query_row_and_then(
        "SELECT mr FROM repo_mode WHERE repo = ?1",
        params![uuid_text(repo.0)],
        |r| Ok(r.get::<_, bool>(0)?),
    ))
}

pub fn set(conn: &Connection, repo: RepoId, mr: bool) -> Result<()> {
    conn.execute(
        "INSERT INTO repo_mode (repo, mr) VALUES (?1, ?2) \
         ON CONFLICT(repo) DO UPDATE SET mr = excluded.mr",
        params![uuid_text(repo.0), mr],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Repo, RepoMeta};
    use crate::store::{Store, repos};

    #[test]
    fn a_mode_is_stored_per_repo_and_replaced() {
        let store = Store::open_in_memory().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: "/src/acme".into(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        assert_eq!(get(store.conn(), repo.id).unwrap(), None);
        set(store.conn(), repo.id, true).unwrap();
        assert_eq!(get(store.conn(), repo.id).unwrap(), Some(true));
        set(store.conn(), repo.id, false).unwrap();
        assert_eq!(get(store.conn(), repo.id).unwrap(), Some(false));
        assert_eq!(
            get(store.conn(), RepoId::new()).unwrap(),
            None,
            "another repo"
        );
    }
}
