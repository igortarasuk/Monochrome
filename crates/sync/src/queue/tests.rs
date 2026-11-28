use super::*;

const OLD_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS outbox (
  seq INTEGER PRIMARY KEY,
  tenant TEXT NOT NULL,
  session TEXT,
  actor TEXT NOT NULL,
  clock INTEGER NOT NULL CHECK (clock >= 0),
  kind TEXT NOT NULL,
  body TEXT NOT NULL,
  UNIQUE (tenant, actor, clock)
);
CREATE TABLE IF NOT EXISTS inbox (
  seq INTEGER PRIMARY KEY,
  tenant TEXT NOT NULL,
  actor TEXT NOT NULL,
  clock INTEGER NOT NULL,
  kind TEXT NOT NULL,
  body TEXT NOT NULL,
  origin TEXT,
  UNIQUE (tenant, actor, clock)
);
CREATE TABLE IF NOT EXISTS mark (
  tenant TEXT NOT NULL,
  actor TEXT NOT NULL,
  clock INTEGER NOT NULL,
  PRIMARY KEY (tenant, actor)
);
CREATE TABLE IF NOT EXISTS live (
  tenant TEXT NOT NULL,
  session TEXT NOT NULL,
  owner_pid INTEGER NOT NULL,
  fencing INTEGER,
  expires_at TEXT,
  ended INTEGER NOT NULL DEFAULT 0 CHECK (ended IN (0, 1)),
  problem TEXT,
  PRIMARY KEY (tenant, session)
);
CREATE TABLE IF NOT EXISTS lost (
  tenant TEXT NOT NULL,
  session TEXT NOT NULL,
  PRIMARY KEY (tenant, session)
);
CREATE TABLE IF NOT EXISTS status (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
";

fn layout(path: &Path) -> Vec<(String, String, Option<String>)> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn version(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_queue_built_the_old_way_keeps_its_rows_and_opens_as_a_fresh_one() {
    let fresh = tempfile::tempdir().unwrap();
    drop(Queue::open(fresh.path()).unwrap());
    let old = tempfile::tempdir().unwrap();
    {
        let conn = Connection::open(old.path().join(FILE)).unwrap();
        conn.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        conn.execute_batch(OLD_SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO outbox (tenant, actor, clock, kind, body) \
             VALUES ('t1', 'a', 1, 'event', '{}')",
            [],
        )
        .unwrap();
    }
    let q = Queue::open(old.path()).unwrap();
    assert_eq!(q.pending(10).unwrap().len(), 1);
    drop(q);
    assert_eq!(version(&old.path().join(FILE)), 1);
    assert_eq!(version(&fresh.path().join(FILE)), 1);
    assert_eq!(
        layout(&old.path().join(FILE)),
        layout(&fresh.path().join(FILE))
    );
}

#[test]
fn a_queue_from_a_newer_build_is_refused_untouched() {
    let dir = tempfile::tempdir().unwrap();
    drop(Queue::open(dir.path()).unwrap());
    let path = dir.path().join(FILE);
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 2)
        .unwrap();
    let said = Queue::open(dir.path()).unwrap_err().to_string();
    assert_eq!(
        said,
        "the sync queue is at schema 2, newer than this build understands (1); \
         update Monochrome before opening it"
    );
    assert_eq!(version(&path), 2);
}
