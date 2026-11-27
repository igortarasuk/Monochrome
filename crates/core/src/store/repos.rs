use rusqlite::{Connection, Row, params};

use super::codec::{Result, opt, path_col, path_text, uuid_col, uuid_text};
use crate::domain::{Repo, RepoId, RepoMeta};

fn from_row(row: &Row) -> Result<Repo> {
    Ok(Repo {
        id: RepoId(uuid_col(row, 0, "repo.id")?),
        path: path_col(row, 1)?,
        name: row.get(2)?,
        default_branch: row.get(3)?,
        allow_direct_commits: row.get(4)?,
        meta: RepoMeta {
            colour: row.get(5)?,
            glyph: row.get(6)?,
            logo_path: opt_path_col(row, 7)?,
            background_path: opt_path_col(row, 8)?,
            pinned: row.get(9)?,
            archived: row.get(10)?,
            muted_until: row.get(11)?,
        },
    })
}

fn opt_path_col(row: &Row, idx: usize) -> Result<Option<std::path::PathBuf>> {
    let s: Option<String> = row.get(idx)?;
    Ok(s.map(Into::into))
}

fn opt_path_text(p: Option<&std::path::Path>) -> Result<Option<String>> {
    p.map(path_text).transpose()
}

const COLUMNS: &str = "id, path, name, default_branch, allow_direct_commits, colour, glyph, \
                       logo_path, background_path, pinned, archived, muted_until";

pub fn insert(conn: &Connection, r: &Repo) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO repo ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
        ),
        params![
            uuid_text(r.id.0),
            path_text(&r.path)?,
            r.name,
            r.default_branch,
            r.allow_direct_commits,
            r.meta.colour,
            r.meta.glyph,
            opt_path_text(r.meta.logo_path.as_deref())?,
            opt_path_text(r.meta.background_path.as_deref())?,
            r.meta.pinned,
            r.meta.archived,
            r.meta.muted_until
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: RepoId) -> Result<Option<Repo>> {
    opt(conn.query_row_and_then(
        &format!("SELECT {COLUMNS} FROM repo WHERE id = ?1"),
        params![uuid_text(id.0)],
        from_row,
    ))
}

pub fn get_by_path(conn: &Connection, path: &std::path::Path) -> Result<Option<Repo>> {
    opt(conn.query_row_and_then(
        &format!("SELECT {COLUMNS} FROM repo WHERE path = ?1"),
        params![path_text(path)?],
        from_row,
    ))
}

pub fn list(conn: &Connection) -> Result<Vec<Repo>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM repo ORDER BY name, id"))?;
    stmt.query_and_then([], from_row)?.collect()
}

pub fn update(conn: &Connection, r: &Repo) -> Result<bool> {
    let n = conn.execute(
        "UPDATE repo SET path = ?2, name = ?3, default_branch = ?4, allow_direct_commits = ?5, \
         colour = ?6, glyph = ?7, logo_path = ?8, background_path = ?9, pinned = ?10, \
         archived = ?11, muted_until = ?12 WHERE id = ?1",
        params![
            uuid_text(r.id.0),
            path_text(&r.path)?,
            r.name,
            r.default_branch,
            r.allow_direct_commits,
            r.meta.colour,
            r.meta.glyph,
            opt_path_text(r.meta.logo_path.as_deref())?,
            opt_path_text(r.meta.background_path.as_deref())?,
            r.meta.pinned,
            r.meta.archived,
            r.meta.muted_until
        ],
    )?;
    Ok(n > 0)
}

pub fn set_default_branch(conn: &Connection, id: RepoId, branch: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE repo SET default_branch = ?2 WHERE id = ?1",
        params![uuid_text(id.0), branch],
    )?;
    Ok(n > 0)
}

pub fn set_allow_direct_commits(conn: &Connection, id: RepoId, allow: bool) -> Result<bool> {
    let n = conn.execute(
        "UPDATE repo SET allow_direct_commits = ?2 WHERE id = ?1",
        params![uuid_text(id.0), allow],
    )?;
    Ok(n > 0)
}

pub fn set_name(conn: &Connection, id: RepoId, name: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE repo SET name = ?2 WHERE id = ?1",
        params![uuid_text(id.0), name],
    )?;
    Ok(n > 0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Meta {
    Colour(Option<String>),
    Glyph(Option<String>),
    LogoPath(Option<std::path::PathBuf>),
    BackgroundPath(Option<std::path::PathBuf>),
    Pinned(bool),
    Archived(bool),
    MutedUntil(Option<String>),
}

pub fn set_meta(conn: &Connection, id: RepoId, meta: &Meta) -> Result<bool> {
    let id = uuid_text(id.0);
    let n = match meta {
        Meta::Colour(v) => {
            conn.execute("UPDATE repo SET colour = ?2 WHERE id = ?1", params![id, v])?
        }
        Meta::Glyph(v) => {
            conn.execute("UPDATE repo SET glyph = ?2 WHERE id = ?1", params![id, v])?
        }
        Meta::LogoPath(v) => conn.execute(
            "UPDATE repo SET logo_path = ?2 WHERE id = ?1",
            params![id, opt_path_text(v.as_deref())?],
        )?,
        Meta::BackgroundPath(v) => conn.execute(
            "UPDATE repo SET background_path = ?2 WHERE id = ?1",
            params![id, opt_path_text(v.as_deref())?],
        )?,
        Meta::Pinned(v) => {
            conn.execute("UPDATE repo SET pinned = ?2 WHERE id = ?1", params![id, v])?
        }
        Meta::Archived(v) => conn.execute(
            "UPDATE repo SET archived = ?2 WHERE id = ?1",
            params![id, v],
        )?,
        Meta::MutedUntil(v) => conn.execute(
            "UPDATE repo SET muted_until = ?2 WHERE id = ?1",
            params![id, v],
        )?,
    };
    Ok(n > 0)
}

pub fn delete(conn: &Connection, id: RepoId) -> Result<bool> {
    Ok(conn.execute("DELETE FROM repo WHERE id = ?1", params![uuid_text(id.0)])? > 0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::store::Store;

    pub(crate) fn sample(path: &str) -> Repo {
        Repo {
            id: RepoId::new(),
            path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        }
    }

    #[test]
    fn crud_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let mut r = sample("/src/acme");
        insert(c, &r).unwrap();
        assert_eq!(get(c, r.id).unwrap(), Some(r.clone()));
        assert_eq!(get_by_path(c, &r.path).unwrap(), Some(r.clone()));
        r.allow_direct_commits = true;
        r.default_branch = "trunk".into();
        assert!(update(c, &r).unwrap());
        assert_eq!(get(c, r.id).unwrap(), Some(r.clone()));
        assert!(delete(c, r.id).unwrap());
        assert!(!delete(c, r.id).unwrap());
        assert_eq!(get(c, r.id).unwrap(), None);
        assert!(!update(c, &r).unwrap());
    }

    #[test]
    fn policy_columns_are_set_one_at_a_time() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = sample("/src/acme");
        insert(c, &r).unwrap();
        assert!(set_default_branch(c, r.id, "trunk").unwrap());
        let got = get(c, r.id).unwrap().unwrap();
        assert_eq!(got.default_branch, "trunk");
        assert!(!got.allow_direct_commits);
        assert!(set_allow_direct_commits(c, r.id, true).unwrap());
        let got = get(c, r.id).unwrap().unwrap();
        assert!(got.allow_direct_commits);
        assert_eq!(got.default_branch, "trunk");
        let gone = RepoId::new();
        assert!(!set_default_branch(c, gone, "x").unwrap());
        assert!(!set_allow_direct_commits(c, gone, true).unwrap());
    }

    fn identity() -> RepoMeta {
        RepoMeta {
            colour: Some("lane3".into()),
            glyph: Some("crab".into()),
            logo_path: Some("/img/logo.png".into()),
            background_path: Some("/img/back.png".into()),
            pinned: true,
            archived: true,
            muted_until: Some("forever".into()),
        }
    }

    #[test]
    fn every_identity_column_round_trips_through_insert_get_list_and_update() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let mut r = sample("/src/acme");
        r.meta = identity();
        insert(c, &r).unwrap();
        assert_eq!(get(c, r.id).unwrap(), Some(r.clone()));
        assert_eq!(get_by_path(c, &r.path).unwrap(), Some(r.clone()));
        assert_eq!(list(c).unwrap(), vec![r.clone()]);
        r.meta = RepoMeta::default();
        assert!(update(c, &r).unwrap());
        assert_eq!(get(c, r.id).unwrap().unwrap().meta, RepoMeta::default());
    }

    #[test]
    fn identity_columns_are_set_one_at_a_time_and_the_name_alone() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = sample("/src/acme");
        insert(c, &r).unwrap();
        let all = identity();
        for meta in [
            Meta::Colour(all.colour.clone()),
            Meta::Glyph(all.glyph.clone()),
            Meta::LogoPath(all.logo_path.clone()),
            Meta::BackgroundPath(all.background_path.clone()),
            Meta::Pinned(true),
            Meta::Archived(true),
            Meta::MutedUntil(all.muted_until.clone()),
        ] {
            assert!(set_meta(c, r.id, &meta).unwrap(), "{meta:?}");
        }
        assert_eq!(get(c, r.id).unwrap().unwrap().meta, all);
        assert!(set_meta(c, r.id, &Meta::LogoPath(None)).unwrap());
        assert!(set_meta(c, r.id, &Meta::Pinned(false)).unwrap());
        let got = get(c, r.id).unwrap().unwrap().meta;
        assert_eq!((got.logo_path, got.pinned), (None, false));
        assert_eq!(got.colour, all.colour);
        assert!(set_name(c, r.id, "Acme").unwrap());
        let got = get(c, r.id).unwrap().unwrap();
        assert_eq!(
            (got.name.as_str(), got.path.as_path()),
            ("Acme", r.path.as_path())
        );
        assert!(!set_name(c, RepoId::new(), "x").unwrap());
        assert!(!set_meta(c, RepoId::new(), &Meta::Pinned(true)).unwrap());
    }

    #[test]
    fn a_path_that_is_not_utf8_is_refused_in_an_identity_column() {
        use std::os::unix::ffi::OsStrExt;
        let s = Store::open_in_memory().unwrap();
        let r = sample("/src/acme");
        insert(s.conn(), &r).unwrap();
        let bad = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/x\xff"));
        assert!(set_meta(s.conn(), r.id, &Meta::LogoPath(Some(bad))).is_err());
    }

    #[test]
    fn list_is_ordered_by_name() {
        let s = Store::open_in_memory().unwrap();
        let (b, a) = (sample("/src/b"), sample("/src/a"));
        insert(s.conn(), &b).unwrap();
        insert(s.conn(), &a).unwrap();
        assert_eq!(list(s.conn()).unwrap(), vec![a, b]);
    }

    #[test]
    fn path_is_unique() {
        let s = Store::open_in_memory().unwrap();
        insert(s.conn(), &sample("/src/a")).unwrap();
        let err = insert(s.conn(), &sample("/src/a")).unwrap_err();
        assert!(err.is_unique_violation());
    }
}
