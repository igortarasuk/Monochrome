use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};

use super::codec::{
    Error, Result, enum_col, enum_text, json_col, json_text, now_text, opt, opt_uuid_col, ts_col,
    ts_text, uuid_col, uuid_text,
};
use crate::domain::{Secret, SecretAudit, SecretId};
use crate::redact::Redacted;

fn from_row(row: &Row) -> Result<Secret> {
    Ok(Secret {
        id: SecretId(uuid_col(row, 0, "secret.id")?),
        name: row.get(1)?,
        scope: json_col(row, 2, "secret.scope")?,
        approval: enum_col(row, 3, "secret.approval")?,
        created_at: ts_col(row, 4, "secret.created_at")?,
        delivery: enum_col(row, 5, "secret.delivery")?,
        note: row.get(6)?,
        allow_shell: row.get(7)?,
        profile: row.get(8)?,
    })
}

fn audit_from_row(row: &Row) -> Result<SecretAudit> {
    Ok(SecretAudit {
        id: row.get(0)?,
        secret: SecretId(uuid_col(row, 1, "secret_audit.secret")?),
        session: opt_uuid_col(row, 2, "secret_audit.session")?.map(crate::domain::SessionId),
        action: enum_col(row, 3, "secret_audit.action")?,
        argv: row.get(4)?,
        at: ts_col(row, 5, "secret_audit.at")?,
        exit_code: row.get(6)?,
        reason: row.get(7)?,
    })
}

pub fn insert(conn: &Connection, s: &Secret) -> Result<()> {
    conn.execute(
        "INSERT INTO secret (id, name, scope, approval, created_at, delivery, note, \
         allow_shell, profile) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            uuid_text(s.id.0),
            s.name,
            json_text(&s.scope)?,
            enum_text(&s.approval)?,
            ts_text(s.created_at)?,
            enum_text(&s.delivery)?,
            Redacted::precise(&s.note),
            s.allow_shell,
            s.profile
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: SecretId) -> Result<Option<Secret>> {
    opt(conn.query_row_and_then(
        "SELECT id, name, scope, approval, created_at, delivery, note, allow_shell, profile FROM secret WHERE id = ?1",
        params![uuid_text(id.0)],
        from_row,
    ))
}

pub fn get_by_name(conn: &Connection, name: &str) -> Result<Option<Secret>> {
    opt(conn.query_row_and_then(
        "SELECT id, name, scope, approval, created_at, delivery, note, allow_shell, profile FROM secret WHERE name = ?1",
        params![name],
        from_row,
    ))
}

pub fn list(conn: &Connection) -> Result<Vec<Secret>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, scope, approval, created_at, delivery, note, allow_shell, profile FROM secret \
         ORDER BY name",
    )?;
    stmt.query_and_then([], from_row)?.collect()
}

pub fn update(conn: &Connection, s: &Secret) -> Result<bool> {
    let n = conn.execute(
        "UPDATE secret SET name = ?2, scope = ?3, approval = ?4, created_at = ?5, \
         delivery = ?6, note = ?7, allow_shell = ?8, profile = ?9 WHERE id = ?1",
        params![
            uuid_text(s.id.0),
            s.name,
            json_text(&s.scope)?,
            enum_text(&s.approval)?,
            ts_text(s.created_at)?,
            enum_text(&s.delivery)?,
            Redacted::precise(&s.note),
            s.allow_shell,
            s.profile
        ],
    )?;
    Ok(n > 0)
}

pub fn delete(conn: &Connection, id: SecretId) -> Result<bool> {
    Ok(conn.execute("DELETE FROM secret WHERE id = ?1", params![uuid_text(id.0)])? > 0)
}

pub fn audit(conn: &Connection, a: &SecretAudit) -> Result<i64> {
    conn.execute(
        "INSERT INTO secret_audit (secret, session, action, argv, at, exit_code, reason) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            uuid_text(a.secret.0),
            a.session.map(|s| uuid_text(s.0)),
            enum_text(&a.action)?,
            a.argv.as_deref().map(Redacted::argv),
            ts_text(a.at)?,
            a.exit_code,
            a.reason.as_deref().map(Redacted::archive)
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn audit_for(conn: &Connection, secret: SecretId) -> Result<Vec<SecretAudit>> {
    let mut stmt = conn.prepare(
        "SELECT id, secret, session, action, argv, at, exit_code, reason FROM secret_audit \
         WHERE secret = ?1 ORDER BY id",
    )?;
    stmt.query_and_then(params![uuid_text(secret.0)], audit_from_row)?
        .collect()
}

pub fn history(conn: &Connection, secret: SecretId, limit: usize) -> Result<Vec<SecretAudit>> {
    let mut stmt = conn.prepare(
        "SELECT id, secret, session, action, argv, at, exit_code, reason FROM secret_audit \
         WHERE secret = ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    stmt.query_and_then(params![uuid_text(secret.0), limit], audit_from_row)?
        .collect()
}

pub fn last_used(conn: &Connection) -> Result<Vec<(SecretId, time::OffsetDateTime)>> {
    let mut stmt = conn.prepare(
        "SELECT secret, at FROM secret_audit WHERE id IN \
         (SELECT MAX(id) FROM secret_audit \
         WHERE action NOT IN ('denied', 'policy') GROUP BY secret)",
    )?;
    stmt.query_and_then([], |row| {
        Ok((
            SecretId(uuid_col(row, 0, "secret_audit.secret")?),
            ts_col(row, 1, "secret_audit.at")?,
        ))
    })?
    .collect()
}

pub trait SecretSource: Send + Sync {
    fn get(&self, name: &str) -> std::result::Result<Option<String>, String>;
    fn put(&self, name: &str, value: &str) -> std::result::Result<(), String>;
    fn remove(&self, name: &str) -> std::result::Result<bool, String>;
    fn contains(&self, name: &str) -> std::result::Result<bool, String>;
}

static SOURCES: Mutex<BTreeMap<PathBuf, Arc<dyn SecretSource>>> = Mutex::new(BTreeMap::new());

pub type SourceOpener = Arc<dyn Fn() + Send + Sync>;

static OPENERS: Mutex<BTreeMap<PathBuf, SourceOpener>> = Mutex::new(BTreeMap::new());

pub fn install_opener(db: &Path, opener: SourceOpener) {
    OPENERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(source_key(db), opener);
}

fn source_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn install_source(db: &Path, source: Arc<dyn SecretSource>) {
    SOURCES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(source_key(db), source);
}

pub fn remove_source(db: &Path) -> bool {
    SOURCES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&source_key(db))
        .is_some()
}

fn source_for(conn: &Connection) -> Option<Arc<dyn SecretSource>> {
    let path = conn.path().filter(|p| !p.is_empty())?;
    let installed = || {
        SOURCES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    };
    let openers = OPENERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let sources = installed();
    if sources.is_empty() && openers.is_empty() {
        return None;
    }
    let key = source_key(Path::new(path));
    if let Some(found) = sources.get(&key) {
        return Some(found.clone());
    }
    openers.get(&key)?();
    installed().get(&key).cloned()
}

fn source_error(detail: String) -> Error {
    Error::Source(detail)
}

pub fn set_value(conn: &Connection, name: &str, value: &str) -> Result<()> {
    if let Some(source) = source_for(conn) {
        return source.put(name, value).map_err(source_error);
    }
    conn.execute(
        "INSERT INTO secret_value (name, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT (name) DO UPDATE SET value = excluded.value, \
         updated_at = excluded.updated_at",
        params![name, value, now_text()?],
    )?;
    Ok(())
}

pub fn value(conn: &Connection, name: &str) -> Result<Option<String>> {
    match source_for(conn) {
        Some(source) => source.get(name).map_err(source_error),
        None => plain_value(conn, name),
    }
}

pub fn has_value(conn: &Connection, name: &str) -> Result<bool> {
    if let Some(source) = source_for(conn) {
        return source.contains(name).map_err(source_error);
    }
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM secret_value WHERE name = ?1)",
        params![name],
        |r| r.get(0),
    )?)
}

pub fn clear_value(conn: &Connection, name: &str) -> Result<bool> {
    match source_for(conn) {
        Some(source) => source.remove(name).map_err(source_error),
        None => plain_clear(conn, name),
    }
}

pub fn plain_names(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM secret_value ORDER BY name")?;
    let names = stmt.query_map([], |r| r.get(0))?;
    Ok(names.collect::<rusqlite::Result<_>>()?)
}

pub fn plain_value(conn: &Connection, name: &str) -> Result<Option<String>> {
    opt(conn
        .query_row(
            "SELECT value FROM secret_value WHERE name = ?1",
            params![name],
            |r| r.get(0),
        )
        .map_err(Into::into))
}

pub fn plain_clear(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn.execute("DELETE FROM secret_value WHERE name = ?1", params![name])? > 0)
}

/// Runs `f` in one transaction with freed pages overwritten, so cleared plain values do not stay
/// in the file.
pub fn atomic_secure_delete<T, E: From<Error>>(
    conn: &Connection,
    f: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<T, E> {
    conn.execute_batch("PRAGMA secure_delete = ON")
        .map_err(|e| E::from(Error::from(e)))?;
    super::atomic(conn, f)
}

pub fn truncate_wal(conn: &Connection) -> Result<()> {
    Ok(conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultActor {
    Engineer,
    App,
    Broker,
    Migration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultAction {
    Set,
    Get,
    Remove,
    Names,
    Migrate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultOutcome {
    Ok,
    Absent,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultAudit {
    pub id: i64,
    pub name: Option<String>,
    pub actor: VaultActor,
    pub action: VaultAction,
    pub outcome: VaultOutcome,
    pub at: time::OffsetDateTime,
}

pub fn vault_audit(
    conn: &Connection,
    name: Option<&str>,
    actor: VaultActor,
    action: VaultAction,
    outcome: VaultOutcome,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO vault_audit (name, actor, action, outcome, at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            name,
            enum_text(&actor)?,
            enum_text(&action)?,
            enum_text(&outcome)?,
            now_text()?
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn vault_audit_list(conn: &Connection) -> Result<Vec<VaultAudit>> {
    let mut stmt =
        conn.prepare("SELECT id, name, actor, action, outcome, at FROM vault_audit ORDER BY id")?;
    stmt.query_and_then([], |row| {
        Ok(VaultAudit {
            id: row.get(0)?,
            name: row.get(1)?,
            actor: enum_col(row, 2, "vault_audit.actor")?,
            action: enum_col(row, 3, "vault_audit.action")?,
            outcome: enum_col(row, 4, "vault_audit.outcome")?,
            at: ts_col(row, 5, "vault_audit.at")?,
        })
    })?
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{RepoId, SecretAction, SecretApproval, SecretDelivery, SessionId};
    use crate::store::Store;
    use time::macros::datetime;

    fn sample(name: &str) -> Secret {
        Secret {
            id: SecretId::new(),
            name: name.into(),
            scope: vec![],
            approval: SecretApproval::AlwaysAsk,
            created_at: datetime!(2026-05-06 07:08:09 UTC),
            delivery: SecretDelivery::Broker,
            note: String::new(),
            allow_shell: false,
            profile: None,
        }
    }

    fn entry(secret: SecretId, action: SecretAction) -> SecretAudit {
        SecretAudit {
            id: 0,
            secret,
            session: Some(SessionId::new()),
            action,
            argv: Some("deploy --env stage".into()),
            at: datetime!(2026-05-06 08:00:00 UTC),
            exit_code: None,
            reason: None,
        }
    }

    #[test]
    fn crud_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let mut x = sample("DEPLOY_TOKEN");
        x.scope = vec![RepoId::new(), RepoId::new()];
        x.approval = SecretApproval::RunOnly;
        x.note = "deploys acme to stage".into();
        insert(c, &x).unwrap();
        assert_eq!(get(c, x.id).unwrap(), Some(x.clone()));
        assert_eq!(get_by_name(c, "DEPLOY_TOKEN").unwrap(), Some(x.clone()));
        assert_eq!(get_by_name(c, "nope").unwrap(), None);
        x.approval = SecretApproval::Allow;
        x.scope.clear();
        x.note.clear();
        assert!(update(c, &x).unwrap());
        assert_eq!(get(c, x.id).unwrap(), Some(x.clone()));
        assert_eq!(list(c).unwrap(), vec![x.clone()]);
        assert!(delete(c, x.id).unwrap());
        assert!(!delete(c, x.id).unwrap());
        assert!(!update(c, &x).unwrap());
    }

    #[test]
    fn the_delivery_round_trips_and_defaults_to_the_broker() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let mut x = sample("KUBECONFIG");
        insert(c, &x).unwrap();
        assert_eq!(
            get(c, x.id).unwrap().unwrap().delivery,
            SecretDelivery::Broker
        );
        x.delivery = SecretDelivery::File;
        assert!(update(c, &x).unwrap());
        assert_eq!(
            get(c, x.id).unwrap().unwrap().delivery,
            SecretDelivery::File
        );
        let mut json = serde_json::to_value(&x).unwrap();
        json.as_object_mut().unwrap().remove("delivery");
        let old: Secret = serde_json::from_value(json).unwrap();
        assert_eq!(old.delivery, SecretDelivery::Broker, "an older value reads");
    }

    #[test]
    fn allow_shell_round_trips_and_defaults_to_refused() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let mut x = sample("DEPLOY_TOKEN");
        insert(c, &x).unwrap();
        assert!(!get(c, x.id).unwrap().unwrap().allow_shell);
        x.allow_shell = true;
        assert!(update(c, &x).unwrap());
        assert!(get_by_name(c, "DEPLOY_TOKEN").unwrap().unwrap().allow_shell);
        assert!(list(c).unwrap()[0].allow_shell);
        let mut json = serde_json::to_value(&x).unwrap();
        json.as_object_mut().unwrap().remove("allow_shell");
        let old: Secret = serde_json::from_value(json).unwrap();
        assert!(!old.allow_shell, "an older value reads as refused");
    }

    #[test]
    fn history_is_newest_first_and_capped() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let a = sample("A");
        insert(c, &a).unwrap();
        for action in [SecretAction::Run, SecretAction::Copy, SecretAction::Env] {
            audit(c, &entry(a.id, action)).unwrap();
        }
        let rows = history(c, a.id, 2).unwrap();
        let actions: Vec<SecretAction> = rows.iter().map(|r| r.action).collect();
        assert_eq!(actions, [SecretAction::Env, SecretAction::Copy]);
        assert!(history(c, SecretId::new(), 5).unwrap().is_empty());
    }

    #[test]
    fn last_used_is_the_newest_use_and_skips_denials_and_policy() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b, never) = (sample("A"), sample("B"), sample("C"));
        for x in [&a, &b, &never] {
            insert(c, x).unwrap();
        }
        let at = |h: u8| datetime!(2026-05-06 00:00:00 UTC) + time::Duration::hours(h.into());
        let mut ran = entry(a.id, SecretAction::Run);
        ran.at = at(1);
        audit(c, &ran).unwrap();
        let mut copied = entry(a.id, SecretAction::Copy);
        copied.at = at(2);
        audit(c, &copied).unwrap();
        let mut denied = entry(a.id, SecretAction::Denied);
        denied.at = at(3);
        audit(c, &denied).unwrap();
        audit(c, &entry(never.id, SecretAction::Denied)).unwrap();
        audit(c, &entry(never.id, SecretAction::Policy)).unwrap();
        let mut changed = entry(a.id, SecretAction::Policy);
        changed.at = at(5);
        audit(c, &changed).unwrap();
        let mut given = entry(b.id, SecretAction::Env);
        given.at = at(4);
        audit(c, &given).unwrap();
        let mut used = last_used(c).unwrap();
        used.sort_by_key(|(_, t)| *t);
        assert_eq!(used, vec![(a.id, at(2)), (b.id, at(4))]);
    }

    #[test]
    fn name_is_unique() {
        let s = Store::open_in_memory().unwrap();
        insert(s.conn(), &sample("A")).unwrap();
        assert!(
            insert(s.conn(), &sample("A"))
                .unwrap_err()
                .is_unique_violation()
        );
    }

    #[test]
    fn audit_appends_in_order_and_cascades() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let (a, b) = (sample("A"), sample("B"));
        insert(c, &a).unwrap();
        insert(c, &b).unwrap();
        let id1 = audit(c, &entry(a.id, SecretAction::Run)).unwrap();
        let id2 = audit(c, &entry(a.id, SecretAction::Denied)).unwrap();
        audit(c, &entry(b.id, SecretAction::Reveal)).unwrap();
        assert!(id2 > id1);
        let rows = audit_for(c, a.id).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, id1);
        assert_eq!(rows[0].action, SecretAction::Run);
        assert_eq!(rows[1].action, SecretAction::Denied);
        assert_eq!(rows[0].argv.as_deref(), Some("deploy --env stage"));
        let mut ran = entry(b.id, SecretAction::Run);
        ran.exit_code = Some(3);
        ran.reason = Some("timed out".into());
        audit(c, &ran).unwrap();
        let last = audit_for(c, b.id).unwrap().pop().unwrap();
        assert_eq!(
            (last.exit_code, last.reason.as_deref()),
            (Some(3), Some("timed out"))
        );

        delete(c, a.id).unwrap();
        assert!(audit_for(c, a.id).unwrap().is_empty());
        assert_eq!(audit_for(c, b.id).unwrap().len(), 2);
    }

    #[test]
    fn audit_of_unknown_secret_is_refused() {
        let s = Store::open_in_memory().unwrap();
        let err = audit(s.conn(), &entry(SecretId::new(), SecretAction::Run)).unwrap_err();
        assert!(err.is_foreign_key_violation());
    }

    #[test]
    fn values_round_trip_replace_and_clear() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        assert_eq!(value(c, "linear.token").unwrap(), None);
        assert!(!has_value(c, "linear.token").unwrap());
        set_value(c, "linear.token", "first").unwrap();
        set_value(c, "linear.token", "second").unwrap();
        assert_eq!(value(c, "linear.token").unwrap().as_deref(), Some("second"));
        assert!(has_value(c, "linear.token").unwrap());
        assert!(!has_value(c, "other").unwrap());
        assert!(clear_value(c, "linear.token").unwrap());
        assert!(!clear_value(c, "linear.token").unwrap());
        assert_eq!(value(c, "linear.token").unwrap(), None);
    }

    #[test]
    fn a_value_never_appears_in_the_secret_list() {
        let s = Store::open_in_memory().unwrap();
        set_value(s.conn(), "linear.token", "tok").unwrap();
        assert!(list(s.conn()).unwrap().is_empty());
    }

    #[derive(Default)]
    struct Fake {
        values: Mutex<BTreeMap<String, String>>,
        fail: bool,
    }

    impl SecretSource for Fake {
        fn get(&self, name: &str) -> std::result::Result<Option<String>, String> {
            if self.fail {
                return Err("vault file /x/secrets.vault is locked".into());
            }
            Ok(self.values.lock().unwrap().get(name).cloned())
        }
        fn put(&self, name: &str, value: &str) -> std::result::Result<(), String> {
            if self.fail {
                return Err("vault file /x/secrets.vault is locked".into());
            }
            self.values
                .lock()
                .unwrap()
                .insert(name.into(), value.into());
            Ok(())
        }
        fn remove(&self, name: &str) -> std::result::Result<bool, String> {
            Ok(self.values.lock().unwrap().remove(name).is_some())
        }
        fn contains(&self, name: &str) -> std::result::Result<bool, String> {
            Ok(self.values.lock().unwrap().contains_key(name))
        }
    }

    #[test]
    fn plain_rows_are_listed_read_and_deleted_directly() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        set_value(c, "b", "2").unwrap();
        set_value(c, "a", "1").unwrap();
        assert_eq!(plain_names(c).unwrap(), vec!["a", "b"]);
        assert_eq!(plain_value(c, "a").unwrap().as_deref(), Some("1"));
        assert!(plain_clear(c, "a").unwrap());
        assert!(!plain_clear(c, "a").unwrap());
        assert_eq!(plain_names(c).unwrap(), vec!["b"]);
    }

    #[test]
    fn an_installed_source_serves_only_its_own_file() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.db"), dir.path().join("b.db"));
        let (sa, sb) = (Store::open(&a).unwrap(), Store::open(&b).unwrap());
        let fake = Arc::new(Fake::default());
        install_source(&dir.path().join(".").join("a.db"), fake.clone());

        set_value(sa.conn(), "linear.token", "in-source").unwrap();
        assert!(plain_names(sa.conn()).unwrap().is_empty());
        assert_eq!(
            fake.values
                .lock()
                .unwrap()
                .get("linear.token")
                .map(String::as_str),
            Some("in-source")
        );
        assert!(has_value(sa.conn(), "linear.token").unwrap());
        let again = Store::open(&a).unwrap();
        let read = value(again.conn(), "linear.token").unwrap();
        assert_eq!(read.as_deref(), Some("in-source"));

        set_value(sb.conn(), "linear.token", "plain").unwrap();
        assert_eq!(plain_names(sb.conn()).unwrap(), vec!["linear.token"]);

        assert!(clear_value(sa.conn(), "linear.token").unwrap());
        assert!(!has_value(sa.conn(), "linear.token").unwrap());
        assert!(remove_source(&a));
        assert!(!remove_source(&a));
        assert_eq!(value(sa.conn(), "linear.token").unwrap(), None);
    }

    #[test]
    fn a_source_key_for_a_missing_path_is_the_path_itself() {
        let missing = Path::new("/nonexistent/acme/m.db");
        assert_eq!(source_key(missing), missing);
        assert!(!remove_source(missing));
    }

    #[test]
    fn a_failing_source_is_a_store_error_naming_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("f.db");
        let s = Store::open(&db).unwrap();
        install_source(
            &db,
            Arc::new(Fake {
                fail: true,
                ..Fake::default()
            }),
        );
        let err = value(s.conn(), "linear.token").unwrap_err().to_string();
        assert!(err.starts_with("secret source: vault"), "{err}");
        assert!(set_value(s.conn(), "linear.token", "tok-value").is_err());
        remove_source(&db);
    }

    #[test]
    fn vault_audit_rows_round_trip_in_order() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let one = vault_audit(
            c,
            Some("linear.token"),
            VaultActor::Engineer,
            VaultAction::Set,
            VaultOutcome::Ok,
        )
        .unwrap();
        let two = vault_audit(
            c,
            None,
            VaultActor::App,
            VaultAction::Names,
            VaultOutcome::Ok,
        )
        .unwrap();
        vault_audit(
            c,
            Some("gone"),
            VaultActor::Broker,
            VaultAction::Get,
            VaultOutcome::Absent,
        )
        .unwrap();
        assert!(two > one);
        let rows = vault_audit_list(c).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name.as_deref(), Some("linear.token"));
        assert_eq!(rows[0].actor, VaultActor::Engineer);
        assert_eq!(rows[1].name, None);
        assert_eq!(rows[1].action, VaultAction::Names);
        assert_eq!(rows[2].outcome, VaultOutcome::Absent);
    }
}
