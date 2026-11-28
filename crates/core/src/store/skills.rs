use rusqlite::{Connection, OptionalExtension, Row, params};

use super::codec::{Result, json_col, json_text, now_text, opt, opt_uuid_col, uuid_col, uuid_text};
use crate::domain::{RepoId, Skill, SkillId};
use crate::memory::Audience;
use crate::redact::Redacted;

fn from_row(row: &Row) -> Result<Skill> {
    Ok(Skill {
        id: SkillId(uuid_col(row, 0, "skill.id")?),
        repo: opt_uuid_col(row, 1, "skill.repo")?.map(RepoId),
        name: row.get(2)?,
        body: row.get(3)?,
        sources: json_col(row, 4, "skill.sources")?,
        stale: row.get(5)?,
    })
}

pub fn insert(conn: &Connection, s: &Skill) -> Result<()> {
    conn.execute(
        "INSERT INTO skill (id, repo, name, body, sources, stale, updated_at, profile) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, \
         (SELECT min(profile) FROM repo_profile WHERE repo = ?2 HAVING count(*) = 1))",
        params![
            uuid_text(s.id.0),
            s.repo.map(|r| uuid_text(r.0)),
            s.name,
            Redacted::precise(&s.body),
            json_text(&s.sources)?,
            s.stale,
            now_text()?
        ],
    )?;
    Ok(())
}

pub fn insert_as(conn: &Connection, s: &Skill, profile: Option<&str>) -> Result<()> {
    conn.execute(
        "INSERT INTO skill (id, repo, name, body, sources, stale, updated_at, profile) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            uuid_text(s.id.0),
            s.repo.map(|r| uuid_text(r.0)),
            s.name,
            Redacted::precise(&s.body),
            json_text(&s.sources)?,
            s.stale,
            now_text()?,
            profile
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: SkillId) -> Result<Option<Skill>> {
    opt(conn.query_row_and_then(
        "SELECT id, repo, name, body, sources, stale FROM skill WHERE id = ?1",
        params![uuid_text(id.0)],
        from_row,
    ))
}

pub fn get_by_name(conn: &Connection, repo: Option<RepoId>, name: &str) -> Result<Option<Skill>> {
    opt(conn.query_row_and_then(
        "SELECT id, repo, name, body, sources, stale FROM skill \
         WHERE repo IS ?1 AND name = ?2 ORDER BY id LIMIT 1",
        params![repo.map(|r| uuid_text(r.0)), name],
        from_row,
    ))
}

pub fn list(conn: &Connection) -> Result<Vec<Skill>> {
    list_as(conn, &super::profiles::Profiled::Any)
}

pub fn list_as(conn: &Connection, who: &super::profiles::Profiled) -> Result<Vec<Skill>> {
    let mut stmt = conn.prepare(
        "SELECT id, repo, name, body, sources, stale FROM skill \
         WHERE (?1 OR profile IS ?2) ORDER BY name, id",
    )?;
    stmt.query_and_then(params![who.any(), who.profile()], from_row)?
        .collect()
}

pub fn get_by_name_as(
    conn: &Connection,
    repo: Option<RepoId>,
    who: &super::profiles::Profiled,
    name: &str,
) -> Result<Option<Skill>> {
    opt(conn.query_row_and_then(
        "SELECT id, repo, name, body, sources, stale FROM skill \
         WHERE repo IS ?1 AND name = ?2 AND (?3 OR profile IS ?4) ORDER BY id LIMIT 1",
        params![repo.map(|r| uuid_text(r.0)), name, who.any(), who.profile()],
        from_row,
    ))
}

pub fn set_profile(conn: &Connection, id: SkillId, profile: Option<&str>) -> Result<bool> {
    let n = conn.execute(
        "UPDATE skill SET profile = ?2 WHERE id = ?1",
        params![uuid_text(id.0), profile],
    )?;
    Ok(n > 0)
}

pub fn for_repo(conn: &Connection, repo: RepoId) -> Result<Vec<Skill>> {
    let mut stmt = conn.prepare(
        "SELECT id, repo, name, body, sources, stale FROM skill WHERE repo = ?1 \
         ORDER BY name, id",
    )?;
    stmt.query_and_then(params![uuid_text(repo.0)], from_row)?
        .collect()
}

pub fn stale(conn: &Connection) -> Result<Vec<Skill>> {
    let mut stmt = conn.prepare(
        "SELECT id, repo, name, body, sources, stale FROM skill WHERE stale = 1 \
         ORDER BY name, id",
    )?;
    stmt.query_and_then([], from_row)?.collect()
}

pub fn update(conn: &Connection, s: &Skill) -> Result<bool> {
    let n = conn.execute(
        "UPDATE skill SET repo = ?2, name = ?3, body = ?4, sources = ?5, stale = ?6, \
         updated_at = ?7 WHERE id = ?1",
        params![
            uuid_text(s.id.0),
            s.repo.map(|r| uuid_text(r.0)),
            s.name,
            Redacted::precise(&s.body),
            json_text(&s.sources)?,
            s.stale,
            now_text()?
        ],
    )?;
    Ok(n > 0)
}

pub fn set_stale(conn: &Connection, id: SkillId, stale: bool) -> Result<bool> {
    let n = conn.execute(
        "UPDATE skill SET stale = ?2, updated_at = ?3 WHERE id = ?1",
        params![uuid_text(id.0), stale, now_text()?],
    )?;
    Ok(n > 0)
}

pub fn set_audience(conn: &Connection, id: SkillId, to: Audience) -> Result<bool> {
    let n = conn.execute(
        "UPDATE skill SET audience = ?2 WHERE id = ?1",
        params![uuid_text(id.0), to.as_str()],
    )?;
    Ok(n > 0)
}

pub fn audience(conn: &Connection, id: SkillId) -> Result<Option<Audience>> {
    let word: Option<Option<String>> = conn
        .query_row(
            "SELECT audience FROM skill WHERE id = ?1",
            params![uuid_text(id.0)],
            |r| r.get(0),
        )
        .optional()?;
    Ok(word.flatten().as_deref().and_then(Audience::parse))
}

pub fn for_team(conn: &Connection, profile: Option<&str>) -> Result<Vec<SkillId>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM skill WHERE audience = 'team' AND origin IS NULL AND stale = 0 \
         AND repo IS NOT NULL AND profile IS ?1 ORDER BY id",
    )?;
    let ids: Vec<String> = stmt
        .query_map(params![profile], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids
        .iter()
        .filter_map(|t| uuid::Uuid::parse_str(t).ok().map(SkillId))
        .collect())
}

pub fn delete(conn: &Connection, id: SkillId) -> Result<bool> {
    Ok(conn.execute("DELETE FROM skill WHERE id = ?1", params![uuid_text(id.0)])? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::SkillSource;
    use crate::store::{Store, repos};

    fn sample(repo: Option<RepoId>, name: &str) -> Skill {
        Skill {
            id: SkillId::new(),
            repo,
            name: name.into(),
            body: "body".into(),
            sources: vec![],
            stale: false,
        }
    }

    #[test]
    fn crud_round_trip_with_sources() {
        let s = Store::open_in_memory().unwrap();
        let r = repos::tests::sample("/src/acme");
        repos::insert(s.conn(), &r).unwrap();
        let c = s.conn();
        let mut k = sample(Some(r.id), "deploy");
        k.sources = vec![SkillSource {
            repo: r.id,
            path: "ci.yml".into(),
            blob: "abc123".into(),
        }];
        insert(c, &k).unwrap();
        assert_eq!(get(c, k.id).unwrap(), Some(k.clone()));
        assert_eq!(
            get_by_name(c, Some(r.id), "deploy").unwrap(),
            Some(k.clone())
        );
        assert_eq!(get_by_name(c, None, "deploy").unwrap(), None);
        assert_eq!(for_repo(c, r.id).unwrap(), vec![k.clone()]);
        k.body = "new".into();
        k.sources.clear();
        assert!(update(c, &k).unwrap());
        assert_eq!(get(c, k.id).unwrap(), Some(k.clone()));
        assert!(delete(c, k.id).unwrap());
        assert!(!delete(c, k.id).unwrap());
        assert!(!update(c, &k).unwrap());
    }

    #[test]
    fn stale_flag() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b) = (sample(None, "a"), sample(None, "b"));
        insert(c, &a).unwrap();
        insert(c, &b).unwrap();
        assert!(set_stale(c, b.id, true).unwrap());
        assert_eq!(stale(c).unwrap().len(), 1);
        assert_eq!(stale(c).unwrap()[0].id, b.id);
        assert!(set_stale(c, b.id, false).unwrap());
        assert!(stale(c).unwrap().is_empty());
        assert!(!set_stale(c, SkillId::new(), true).unwrap());
        assert_eq!(list(c).unwrap().len(), 2);
    }

    #[test]
    fn name_is_unique_per_repo() {
        let s = Store::open_in_memory().unwrap();
        let (r1, r2) = (repos::tests::sample("/a"), repos::tests::sample("/b"));
        repos::insert(s.conn(), &r1).unwrap();
        repos::insert(s.conn(), &r2).unwrap();
        insert(s.conn(), &sample(Some(r1.id), "x")).unwrap();
        let err = insert(s.conn(), &sample(Some(r1.id), "x")).unwrap_err();
        assert!(err.is_unique_violation());
        insert(s.conn(), &sample(Some(r2.id), "x")).unwrap();
    }

    #[test]
    fn global_names_are_unique() {
        let s = Store::open_in_memory().unwrap();
        insert(s.conn(), &sample(None, "x")).unwrap();
        let err = insert(s.conn(), &sample(None, "x")).unwrap_err();
        assert!(err.is_unique_violation());
        insert(s.conn(), &sample(None, "y")).unwrap();
    }

    #[test]
    fn deleting_repo_cascades_to_its_skills() {
        let s = Store::open_in_memory().unwrap();
        let r = repos::tests::sample("/a");
        repos::insert(s.conn(), &r).unwrap();
        let scoped = sample(Some(r.id), "x");
        let global = sample(None, "y");
        insert(s.conn(), &scoped).unwrap();
        insert(s.conn(), &global).unwrap();
        repos::delete(s.conn(), r.id).unwrap();
        assert_eq!(get(s.conn(), scoped.id).unwrap(), None);
        assert!(get(s.conn(), global.id).unwrap().is_some());
    }
}
