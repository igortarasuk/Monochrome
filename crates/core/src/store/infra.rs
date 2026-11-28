use rusqlite::{Connection, Row, params};

use super::codec::{
    Result, atomic, enum_col, enum_text, json_col, json_text, opt, opt_uuid_col, uuid_col,
    uuid_text,
};
use crate::domain::{InfraNode, InfraNodeId, RepoId};
use crate::redact::Redacted;

const COLUMNS: &str = "id, kind, name, location, access, check_cmd, links, provenance, \
     repo, logs, notes";

fn from_row(row: &Row) -> Result<InfraNode> {
    Ok(InfraNode {
        id: InfraNodeId(uuid_col(row, 0, "infra_node.id")?),
        kind: enum_col(row, 1, "infra_node.kind")?,
        name: row.get(2)?,
        location: row.get(3)?,
        access: row.get(4)?,
        check: row.get(5)?,
        links: json_col(row, 6, "infra_node.links")?,
        provenance: json_col(row, 7, "infra_node.provenance")?,
        repo: opt_uuid_col(row, 8, "infra_node.repo")?.map(RepoId),
        logs: row.get(9)?,
        notes: row.get(10)?,
    })
}

pub fn insert(conn: &Connection, n: &InfraNode) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO infra_node ({COLUMNS}) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
        ),
        params![
            uuid_text(n.id.0),
            enum_text(&n.kind)?,
            n.name,
            Redacted::precise(&n.location),
            Redacted::precise(&n.access),
            n.check.as_deref().map(Redacted::precise),
            json_text(&n.links)?,
            json_text(&n.provenance)?,
            n.repo.map(|r| uuid_text(r.0)),
            Redacted::precise(&n.logs),
            Redacted::precise(&n.notes)
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: InfraNodeId) -> Result<Option<InfraNode>> {
    opt(conn.query_row_and_then(
        &format!("SELECT {COLUMNS} FROM infra_node WHERE id = ?1"),
        params![uuid_text(id.0)],
        from_row,
    ))
}

pub fn list(conn: &Connection) -> Result<Vec<InfraNode>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM infra_node ORDER BY kind, name"
    ))?;
    stmt.query_and_then([], from_row)?.collect()
}

pub fn for_repo(conn: &Connection, repo: RepoId) -> Result<Vec<InfraNode>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM infra_node \
         WHERE repo = ?1 OR repo IS NULL ORDER BY kind, name"
    ))?;
    stmt.query_and_then(params![uuid_text(repo.0)], from_row)?
        .collect()
}

pub fn update(conn: &Connection, n: &InfraNode) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE infra_node SET kind = ?2, name = ?3, location = ?4, access = ?5, \
         check_cmd = ?6, links = ?7, provenance = ?8, repo = ?9, logs = ?10, \
         notes = ?11 WHERE id = ?1",
        params![
            uuid_text(n.id.0),
            enum_text(&n.kind)?,
            n.name,
            Redacted::precise(&n.location),
            Redacted::precise(&n.access),
            n.check.as_deref().map(Redacted::precise),
            json_text(&n.links)?,
            json_text(&n.provenance)?,
            n.repo.map(|r| uuid_text(r.0)),
            Redacted::precise(&n.logs),
            Redacted::precise(&n.notes)
        ],
    )?;
    Ok(changed > 0)
}

pub fn delete(conn: &Connection, id: InfraNodeId) -> Result<bool> {
    atomic(conn, || {
        let key = uuid_text(id.0);
        conn.execute(
            "UPDATE infra_node SET links = ( \
                 SELECT json_group_array(value) FROM json_each(infra_node.links) \
                 WHERE value <> ?1) \
             WHERE EXISTS (SELECT 1 FROM json_each(infra_node.links) WHERE value = ?1)",
            params![key],
        )?;
        Ok(conn.execute("DELETE FROM infra_node WHERE id = ?1", params![key])? > 0)
    })
}

fn like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 2);
    out.push('%');
    for ch in q.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

pub fn find(conn: &Connection, query: &str) -> Result<Vec<InfraNode>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM infra_node \
         WHERE name LIKE ?1 ESCAPE '\\' OR location LIKE ?1 ESCAPE '\\' \
            OR access LIKE ?1 ESCAPE '\\' OR logs LIKE ?1 ESCAPE '\\' \
            OR notes LIKE ?1 ESCAPE '\\' \
         ORDER BY kind, name"
    ))?;
    stmt.query_and_then(params![like_pattern(query)], from_row)?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Author, InfraKind, Provenance};
    use crate::store::Store;
    use time::macros::datetime;

    fn sample(kind: InfraKind, name: &str, location: &str, access: &str) -> InfraNode {
        InfraNode {
            id: InfraNodeId::new(),
            kind,
            name: name.into(),
            location: location.into(),
            access: access.into(),
            check: None,
            links: vec![],
            provenance: Provenance {
                author: Author::Engineer,
                session: None,
                at: datetime!(2026-03-04 05:06:07 UTC),
            },
            repo: None,
            logs: String::new(),
            notes: String::new(),
        }
    }

    #[test]
    fn logs_and_notes_are_masked_when_stored() {
        let s = Store::open_in_memory().unwrap();
        let token = format!("ghp_{}", "a1B2c3D4e5".repeat(4).get(..36).unwrap());
        let mut n = sample(InfraKind::Host, "h", "", "");
        n.notes = format!("root token {token}");
        n.logs = format!("curl -H 'x: {token}'");
        insert(s.conn(), &n).unwrap();
        let got = get(s.conn(), n.id).unwrap().unwrap();
        assert!(!got.notes.contains(&token) && !got.logs.contains(&token));
        assert!(got.notes.starts_with("root token "));
        assert!(update(s.conn(), &n).unwrap());
        assert!(!get(s.conn(), n.id).unwrap().unwrap().notes.contains(&token));
    }

    #[test]
    fn a_project_sees_its_nodes_and_the_shared_ones() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b) = (
            crate::store::repos::tests::sample("/src/acme"),
            crate::store::repos::tests::sample("/src/beta"),
        );
        crate::store::repos::insert(c, &a).unwrap();
        crate::store::repos::insert(c, &b).unwrap();
        let mut mine = sample(InfraKind::Host, "zbx-proxy-1", "dc-1", "");
        mine.repo = Some(a.id);
        mine.logs = "journalctl -u zabbix-proxy".into();
        mine.notes = "Spams alerts when the queue grows.".into();
        let mut theirs = sample(InfraKind::Host, "k8s-node", "", "");
        theirs.repo = Some(b.id);
        let shared = sample(InfraKind::Domain, "example.com", "", "");
        for n in [&mine, &theirs, &shared] {
            insert(c, n).unwrap();
        }
        let seen: Vec<_> = for_repo(c, a.id).unwrap();
        assert_eq!(seen, vec![shared.clone(), mine.clone()]);
        assert_eq!(find(c, "queue").unwrap(), vec![mine.clone()]);
        assert_eq!(find(c, "journalctl").unwrap(), vec![mine]);
        crate::store::repos::delete(c, a.id).unwrap();
        assert_eq!(for_repo(c, a.id).unwrap(), vec![shared]);
    }

    #[test]
    fn crud_round_trip_with_json_columns() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let other = sample(InfraKind::Host, "h1", "", "");
        insert(c, &other).unwrap();
        let mut n = sample(InfraKind::Service, "api", "eu-1", "role:ops");
        n.check = Some("curl -f https://example.com/health".into());
        n.links = vec![other.id];
        n.provenance.author = Author::Agent {
            harness: "h".into(),
            model: "m".into(),
        };
        n.provenance.session = Some(crate::domain::SessionId::new());
        insert(c, &n).unwrap();
        assert_eq!(get(c, n.id).unwrap(), Some(n.clone()));
        n.check = None;
        n.location = "eu-2".into();
        assert!(update(c, &n).unwrap());
        assert_eq!(get(c, n.id).unwrap(), Some(n.clone()));
        assert_eq!(list(c).unwrap().len(), 2);
        assert!(delete(c, n.id).unwrap());
        assert!(!delete(c, n.id).unwrap());
        assert!(!update(c, &n).unwrap());
    }

    #[test]
    fn provenance_time_is_rfc3339_text() {
        let s = Store::open_in_memory().unwrap();
        let n = sample(InfraKind::Host, "a", "", "");
        insert(s.conn(), &n).unwrap();
        let raw: String = s
            .conn()
            .query_row("SELECT provenance FROM infra_node", [], |r| r.get(0))
            .unwrap();
        assert!(raw.contains("\"at\":\"2026-03-04T05:06:07Z\""), "{raw}");
    }

    #[test]
    fn delete_removes_id_from_links() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b) = (
            sample(InfraKind::Host, "a", "", ""),
            sample(InfraKind::Host, "b", "", ""),
        );
        insert(c, &a).unwrap();
        insert(c, &b).unwrap();
        let mut n = sample(InfraKind::Service, "n", "", "");
        n.links = vec![a.id, b.id];
        insert(c, &n).unwrap();
        assert!(delete(c, a.id).unwrap());
        assert_eq!(get(c, n.id).unwrap().unwrap().links, vec![b.id]);
        assert!(delete(c, b.id).unwrap());
        assert!(get(c, n.id).unwrap().unwrap().links.is_empty());
    }

    #[test]
    fn kind_and_name_are_unique() {
        let s = Store::open_in_memory().unwrap();
        insert(s.conn(), &sample(InfraKind::Host, "a", "", "")).unwrap();
        let err = insert(s.conn(), &sample(InfraKind::Host, "a", "x", "")).unwrap_err();
        assert!(err.is_unique_violation());
        insert(s.conn(), &sample(InfraKind::Service, "a", "", "")).unwrap();
    }

    #[test]
    fn find_searches_name_location_and_access() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let by_name = sample(InfraKind::Host, "Bastion-1", "", "");
        let by_loc = sample(InfraKind::Service, "x", "dc-bastion", "");
        let by_acc = sample(InfraKind::Database, "y", "", "via bastion");
        let none = sample(InfraKind::Queue, "z", "eu", "role");
        for n in [&by_name, &by_loc, &by_acc, &none] {
            insert(c, n).unwrap();
        }
        let found: Vec<_> = find(c, "bastion")
            .unwrap()
            .into_iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(found, vec![by_acc.id, by_name.id, by_loc.id]);
        assert!(find(c, "nothing").unwrap().is_empty());
    }

    #[test]
    fn find_treats_wildcards_literally() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        insert(c, &sample(InfraKind::Host, "a_b", "", "")).unwrap();
        insert(c, &sample(InfraKind::Host, "axb", "", "")).unwrap();
        insert(c, &sample(InfraKind::Host, "50%", "", "")).unwrap();
        assert_eq!(find(c, "a_b").unwrap().len(), 1);
        assert_eq!(find(c, "%").unwrap().len(), 1);
        assert_eq!(find(c, "\\").unwrap().len(), 0);
        assert_eq!(find(c, "").unwrap().len(), 3);
    }
}
