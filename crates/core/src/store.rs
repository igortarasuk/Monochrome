use std::path::Path;

use anyhow::Context;
use rusqlite::Connection;

pub mod code_index;
mod codec;
pub mod events;
pub mod infra;
pub mod instance;
pub mod location;
pub mod logkeys;
pub mod logs;
pub mod memory;
pub mod migration;
pub mod mono_runs;
pub mod monos;
pub mod notes;
pub mod planning;
pub mod profiles;
pub mod remask;
pub mod repo_mode;
pub mod repos;
pub mod review_comments;
pub mod secrets;
pub mod sessions;
pub mod settings;
pub mod shares;
pub mod skill_review;
pub mod skills;
pub mod tasks;
pub mod teams;
pub mod tenancy;
pub mod tools;
pub mod vectors;
pub mod workstreams;

pub use codec::{Error, Result, atomic};

pub struct Store {
    conn: Connection,
}

const BUSY: std::time::Duration = std::time::Duration::from_secs(10);

const LADDER: migration::Ladder = migration::Ladder {
    name: "the main database",
    base: 34,
    steps: &[
        migration::Step::Sql(include_str!("../migrations/0001_schema.sql")),
        migration::Step::Sql(include_str!("../migrations/0002_audience.sql")),
        migration::Step::Sql(include_str!("../migrations/0003_session_name.sql")),
    ],
};

const REPAIRS: &[(&str, &str, &str)] = &[
    ("review_comment", "anchor_before", "TEXT"),
    ("review_comment", "anchor_after", "TEXT"),
];

type Schema = std::collections::BTreeMap<String, Vec<String>>;

fn schema(conn: &Connection) -> rusqlite::Result<Schema> {
    let mut tables = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let names: Vec<String> = tables
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Schema::new();
    for name in names {
        let list = columns(conn, &name)?;
        out.insert(name, list);
    }
    Ok(out)
}

fn columns(conn: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut cols = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
    cols.query_map([table], |r| r.get(0))?.collect()
}

fn fresh_schema() -> anyhow::Result<Schema> {
    Ok(schema(Store::open_in_memory()?.conn())?)
}

fn differences(have: &Schema, want: &Schema) -> Vec<String> {
    let mut out = Vec::new();
    for (table, cols) in want {
        match have.get(table) {
            None => out.push(format!("{table}: missing")),
            Some(got) => {
                let lacks: Vec<&str> = cols
                    .iter()
                    .filter(|c| !got.contains(c))
                    .map(String::as_str)
                    .collect();
                let extra: Vec<&str> = got
                    .iter()
                    .filter(|c| !cols.contains(c))
                    .map(String::as_str)
                    .collect();
                if !lacks.is_empty() || !extra.is_empty() {
                    out.push(format!(
                        "{table}: lacks [{}], extra [{}]",
                        lacks.join(", "),
                        extra.join(", ")
                    ));
                }
            }
        }
    }
    out.extend(
        (have.keys())
            .filter(|t| !want.contains_key(*t))
            .map(|t| format!("{t}: not in the migrations")),
    );
    out
}

fn private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

fn wal(conn: &Connection) -> rusqlite::Result<()> {
    let start = std::time::Instant::now();
    loop {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Ok(_) => return Ok(()),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::DatabaseBusy && start.elapsed() < BUSY =>
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(e),
        }
    }
}

impl Store {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        private_file(path).with_context(|| format!("create {}", path.display()))?;
        let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        conn.busy_timeout(BUSY)?;
        wal(&conn).context("journal mode")?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let mut store = Self { conn };
        store.migrate()?;
        store.repair()?;
        Ok(store)
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let mut store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&mut self) -> anyhow::Result<()> {
        Ok(LADDER.apply(&mut self.conn)?)
    }

    fn repair(&mut self) -> anyhow::Result<()> {
        let missing = |conn: &Connection| -> rusqlite::Result<Vec<(&str, &str, &str)>> {
            let mut out = Vec::new();
            for &(table, column, decl) in REPAIRS {
                let have = columns(conn, table)?;
                if !have.is_empty() && !have.iter().any(|c| c == column) {
                    out.push((table, column, decl));
                }
            }
            Ok(out)
        };
        if missing(&self.conn)?.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for (table, column, decl) in missing(&tx)? {
            tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))
                .context(format!("repair {table}.{column}"))?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn drift(&self) -> anyhow::Result<Vec<String>> {
        Ok(differences(&schema(&self.conn)?, &fresh_schema()?))
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_repair_names_a_column_a_fresh_file_has() {
        let fresh = fresh_schema().unwrap();
        for (table, column, _) in REPAIRS {
            let cols = fresh.get(*table).unwrap_or_else(|| panic!("{table}"));
            assert!(cols.iter().any(|c| c == column), "{table}.{column}");
        }
        let empty = Store::open_in_memory().unwrap();
        assert!(empty.drift().unwrap().is_empty(), "a fresh file matches");
        empty
            .conn()
            .execute_batch("CREATE TABLE stray (x)")
            .unwrap();
        let said = empty.drift().unwrap();
        assert_eq!(said, ["stray: not in the migrations"]);
        let mut want = fresh.clone();
        want.insert("ghost".into(), vec!["x".into()]);
        assert_eq!(differences(&fresh, &want), ["ghost: missing"]);
    }

    #[test]
    fn concurrent_first_opens_of_a_fresh_database_all_succeed() {
        for round in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("m.db");
            let handles: Vec<_> = (0..4)
                .map(|_| {
                    let p = path.clone();
                    std::thread::spawn(move || match Store::open(&p) {
                        Ok(_) => Ok(()),
                        Err(e) => Err(format!("{e:#}")),
                    })
                })
                .collect();
            for h in handles {
                let r = h.join().unwrap();
                assert!(r.is_ok(), "round {round}: {r:?}");
            }
        }
    }

    #[test]
    fn migrations_apply_on_fresh_database() {
        let store = Store::open_in_memory().unwrap();
        let v: i64 = store
            .conn()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, LADDER.latest());
    }

    #[test]
    fn a_database_from_a_newer_build_is_refused_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db");
        drop(Store::open(&path).unwrap());
        let newer = LADDER.latest() + 1;
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", newer).unwrap();
        drop(conn);
        let err = Store::open(&path).err().expect("must refuse");
        let said = format!("{err:#}");
        assert!(said.contains(&format!("schema {newer}")), "{said}");
        assert!(said.contains("newer"), "{said}");
        let conn = Connection::open(&path).unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, newer, "version left alone");
    }

    #[test]
    fn a_baseline_file_gains_the_later_steps_and_matches_a_fresh_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db");
        {
            let old = Connection::open(&path).unwrap();
            old.execute_batch(include_str!("../migrations/0001_schema.sql"))
                .unwrap();
            old.pragma_update(None, "user_version", 34).unwrap();
        }
        let store = Store::open(&path).unwrap();
        let v: i64 = store
            .conn()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, 36);
        assert!(store.drift().unwrap().is_empty());
    }

    #[test]
    fn a_file_below_the_baseline_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db");
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 12).unwrap();
        drop(conn);
        let said = format!("{:#}", Store::open(&path).err().expect("must refuse"));
        assert!(said.contains("older than the baseline 34"), "{said}");
    }

    #[test]
    fn a_column_lost_at_the_top_version_is_repaired_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db");
        drop(Store::open(&path).unwrap());
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("ALTER TABLE review_comment DROP COLUMN anchor_after")
            .unwrap();
        drop(conn);
        let store = Store::open(&path).unwrap();
        assert!(store.drift().unwrap().is_empty());
    }

    #[test]
    fn the_database_file_is_owner_only_new_or_old() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.db");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        drop(Store::open(&path).unwrap());
        assert_eq!(mode(&path), 0o600);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(Store::open(&path).unwrap());
        assert_eq!(mode(&path), 0o600, "an older file is tightened");
    }
}
