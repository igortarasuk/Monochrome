use rusqlite::{Connection, Row, params};

use super::codec::{
    Result, enum_col, enum_text, json_col, json_text, opt, opt_json_col, uuid_col, uuid_text,
};
use crate::domain::{RepoId, Tool, ToolId};

const COLUMNS: &str = "id, repo, name, kind, target, args, secrets, enabled, rpc_reads";

fn from_row(row: &Row) -> Result<Tool> {
    Ok(Tool {
        id: ToolId(uuid_col(row, 0, "infra_tool.id")?),
        repo: RepoId(uuid_col(row, 1, "infra_tool.repo")?),
        name: row.get(2)?,
        kind: enum_col(row, 3, "infra_tool.kind")?,
        target: row.get(4)?,
        args: json_col(row, 5, "infra_tool.args")?,
        secrets: json_col(row, 6, "infra_tool.secrets")?,
        enabled: row.get(7)?,
        rpc_reads: opt_json_col(row, 8, "infra_tool.rpc_reads")?,
    })
}

pub fn insert(conn: &Connection, t: &Tool) -> Result<()> {
    conn.execute(
        &format!("INSERT INTO infra_tool ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"),
        params![
            uuid_text(t.id.0),
            uuid_text(t.repo.0),
            t.name,
            enum_text(&t.kind)?,
            t.target,
            json_text(&t.args)?,
            json_text(&t.secrets)?,
            t.enabled,
            t.rpc_reads.as_ref().map(json_text).transpose()?
        ],
    )?;
    Ok(())
}

pub fn update(conn: &Connection, t: &Tool) -> Result<bool> {
    let n = conn.execute(
        "UPDATE infra_tool SET name = ?2, kind = ?3, target = ?4, args = ?5, \
         secrets = ?6, enabled = ?7, rpc_reads = ?8 WHERE id = ?1",
        params![
            uuid_text(t.id.0),
            t.name,
            enum_text(&t.kind)?,
            t.target,
            json_text(&t.args)?,
            json_text(&t.secrets)?,
            t.enabled,
            t.rpc_reads.as_ref().map(json_text).transpose()?
        ],
    )?;
    Ok(n > 0)
}

pub fn delete(conn: &Connection, id: ToolId) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM infra_tool WHERE id = ?1",
        params![uuid_text(id.0)],
    )? > 0)
}

pub fn get(conn: &Connection, id: ToolId) -> Result<Option<Tool>> {
    opt(conn.query_row_and_then(
        &format!("SELECT {COLUMNS} FROM infra_tool WHERE id = ?1"),
        params![uuid_text(id.0)],
        from_row,
    ))
}

pub fn for_repo(conn: &Connection, repo: RepoId) -> Result<Vec<Tool>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM infra_tool WHERE repo = ?1 ORDER BY name"
    ))?;
    stmt.query_and_then(params![uuid_text(repo.0)], from_row)?
        .collect()
}

pub fn enabled(conn: &Connection, repos: &[RepoId]) -> Result<Vec<Tool>> {
    let mut out = Vec::new();
    for r in repos {
        out.extend(for_repo(conn, *r)?.into_iter().filter(|t| t.enabled));
    }
    Ok(out)
}

pub fn named(conn: &Connection, repos: &[RepoId], name: &str) -> Result<Option<Tool>> {
    Ok(enabled(conn, repos)?
        .into_iter()
        .find(|t| t.name.eq_ignore_ascii_case(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ToolKind, ToolSecret};
    use crate::store::{Store, repos};

    fn sample(repo: RepoId, name: &str, kind: ToolKind) -> Tool {
        Tool {
            id: ToolId::new(),
            repo,
            name: name.into(),
            kind,
            target: "https://zabbix.example.com/api".into(),
            args: Vec::new(),
            secrets: vec![ToolSecret {
                name: "ZABBIX_TOKEN".into(),
                var: "Authorization".into(),
                env: false,
            }],
            enabled: true,
            rpc_reads: None,
        }
    }

    #[test]
    fn a_tool_round_trips_and_goes_with_its_project() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let r = repos::tests::sample("/src/acme");
        repos::insert(c, &r).unwrap();
        let mut t = sample(r.id, "zabbix", ToolKind::HttpApi);
        insert(c, &t).unwrap();
        assert_eq!(get(c, t.id).unwrap(), Some(t.clone()));
        t.kind = ToolKind::McpStdio;
        t.target = "/usr/bin/acme-mcp".into();
        t.args = vec!["--read-only".into()];
        t.rpc_reads = Some(vec!["*.get".into()]);
        t.secrets[0].env = true;
        t.enabled = false;
        assert!(update(c, &t).unwrap());
        assert_eq!(for_repo(c, r.id).unwrap(), vec![t.clone()]);
        assert!(enabled(c, &[r.id]).unwrap().is_empty());
        repos::delete(c, r.id).unwrap();
        assert_eq!(get(c, t.id).unwrap(), None);
        assert!(!delete(c, t.id).unwrap());
    }

    #[test]
    fn names_are_unique_per_project_in_any_case() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b) = (
            repos::tests::sample("/src/acme"),
            repos::tests::sample("/src/beta"),
        );
        repos::insert(c, &a).unwrap();
        repos::insert(c, &b).unwrap();
        insert(c, &sample(a.id, "zabbix", ToolKind::HttpApi)).unwrap();
        let err = insert(c, &sample(a.id, "ZABBIX", ToolKind::McpHttp)).unwrap_err();
        assert!(err.is_unique_violation());
        let k8s = sample(b.id, "k8s", ToolKind::McpStdio);
        insert(c, &k8s).unwrap();
        insert(c, &sample(b.id, "zabbix", ToolKind::HttpApi)).unwrap();
        let all = enabled(c, &[b.id, a.id]).unwrap();
        let names: Vec<_> = all.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["k8s", "zabbix", "zabbix"]);
        assert_eq!(named(c, &[b.id], "K8S").unwrap(), Some(k8s));
        assert_eq!(named(c, &[a.id], "k8s").unwrap(), None);
    }
}
