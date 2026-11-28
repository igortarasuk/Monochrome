use time::Duration;

use super::*;

fn row(actor: &str, clock: u64) -> Row {
    Row {
        actor: actor.into(),
        clock,
        kind: "event".into(),
        body: "{}".into(),
        origin: None,
    }
}

#[test]
fn a_log_keeps_each_row_once_and_reads_past_each_actors_mark() {
    let dir = tempfile::tempdir().unwrap();
    let logs = SqliteLogs::new(dir.path()).unwrap();
    let now = OffsetDateTime::now_utc();
    let put = |rows: &[Row]| logs.append("t1", "dev", rows, now).unwrap();
    assert_eq!(put(&[row("a", 1), row("a", 2), row("b", 1)]), 3);
    assert_eq!(put(&[row("a", 2), row("a", 3)]), 1);
    let (all, more) = logs.since("t1", &BTreeMap::new(), 10).unwrap();
    assert_eq!(all.len(), 4);
    assert!(!more);
    let seen = BTreeMap::from([("a".to_owned(), 2), ("b".to_owned(), 1)]);
    let (news, _) = logs.since("t1", &seen, 10).unwrap();
    let by_dev = Row {
        origin: Some("dev".into()),
        ..row("a", 3)
    };
    assert_eq!(news, [by_dev], "the pushing device is named");
    let (one, more) = logs.since("t1", &BTreeMap::new(), 1).unwrap();
    assert_eq!((one.len(), more), (1, true));
    assert!(
        logs.since("t2", &BTreeMap::new(), 10).unwrap().0.is_empty(),
        "tenants apart"
    );
    assert_eq!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "db")
            })
            .count(),
        2
    );
}

#[test]
fn enrolling_spends_the_code_and_joins_the_users_tenants() {
    let dir = tempfile::tempdir().unwrap();
    let d = Directory::open(&dir.path().join("s.db")).unwrap();
    let now = OffsetDateTime::now_utc();
    d.create_team("team:acme", "Acme", "alice/work").unwrap();
    assert!(matches!(
        d.invite(
            "c0",
            "bob/work",
            Some("team:none"),
            now + Duration::hours(1)
        ),
        Err(StoreError::Refused("no such tenant"))
    ));
    d.invite(
        "c1",
        "bob/work",
        Some("team:acme"),
        now + Duration::hours(1),
    )
    .unwrap();
    let dev = d.enroll("c1", ("actor-b", "work"), now).unwrap();
    assert_eq!(
        (dev.user.as_str(), dev.actor.as_str()),
        ("bob/work", "actor-b")
    );
    assert_eq!(
        d.tenants_of("bob/work").unwrap(),
        [personal("bob/work"), "team:acme".to_owned()]
    );
    assert!(d.member("team:acme", "alice/work").unwrap());
    assert!(!d.member(&personal("alice/work"), "bob/work").unwrap());
    assert!(matches!(
        d.enroll("c1", ("x", "work"), now),
        Err(StoreError::Refused(_))
    ));
    assert!(d.revoke(&dev.id, now).unwrap());
    assert!(!d.revoke(&dev.id, now).unwrap(), "once");
    assert!(d.device(&dev.id).unwrap().unwrap().revoked);
    assert_eq!(d.devices().unwrap().len(), 1);
    let stored: String = d
        .conn()
        .query_row("SELECT code_hash FROM invite", [], |r| r.get(0))
        .unwrap();
    assert_ne!(stored, "c1", "codes are kept hashed");
}

#[test]
fn a_code_for_one_profile_is_refused_by_another_and_stays_unspent() {
    let dir = tempfile::tempdir().unwrap();
    let d = Directory::open(&dir.path().join("s.db")).unwrap();
    let now = OffsetDateTime::now_utc();
    let later = now + Duration::hours(1);
    assert!(matches!(
        d.invite("c0", "dana", None, later),
        Err(StoreError::Refused(NO_PROFILE))
    ));
    d.invite("c1", "dana/work", None, later).unwrap();
    assert!(matches!(
        d.enroll("c1", ("actor-d", "personal"), now),
        Err(StoreError::Declined(Reason::OtherProfile))
    ));
    let dev = d.enroll("c1", ("actor-d", "work"), now).unwrap();
    assert_eq!(dev.user, "dana/work");
}

#[test]
fn an_expired_lease_nobody_took_is_renewed_by_its_holder_and_a_taken_one_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let d = Directory::open(&dir.path().join("s.db")).unwrap();
    let now = OffsetDateTime::now_utc();
    let key = ("personal:alice/work", "s-1");
    let ttl = Duration::seconds(1);
    let first = d.acquire(key, "dev-a", now, ttl).unwrap().unwrap();
    let later = now + Duration::seconds(30);
    let renewed = d.renew(key, "dev-a", first.fencing, (later, ttl)).unwrap();
    assert_eq!(
        renewed.map(|l| (l.fencing, l.expires_at)),
        Ok((first.fencing, later + ttl)),
        "asleep past the ttl, nobody took it"
    );
    assert_eq!(
        d.renew(key, "dev-b", first.fencing, (later, ttl)).unwrap(),
        Err(LeaseError::Stale),
        "another device's renew is no renew"
    );
    let taken = d
        .acquire(key, "dev-b", later + Duration::seconds(5), ttl)
        .unwrap()
        .unwrap();
    assert_eq!(taken.fencing, first.fencing + 1);
    let much_later = later + Duration::seconds(60);
    assert_eq!(
        d.renew(key, "dev-a", first.fencing, (much_later, ttl))
            .unwrap(),
        Err(LeaseError::Stale),
        "taken in the meantime"
    );
    d.release(key, "dev-b", taken.fencing, later + Duration::seconds(5))
        .unwrap()
        .unwrap();
    assert_eq!(
        d.renew(key, "dev-b", taken.fencing, (much_later, ttl))
            .unwrap(),
        Err(LeaseError::Stale),
        "a released lease stays released"
    );
}

#[test]
fn an_actor_stays_with_the_person_who_enrolled_it_first() {
    let dir = tempfile::tempdir().unwrap();
    let d = Directory::open(&dir.path().join("s.db")).unwrap();
    let now = OffsetDateTime::now_utc();
    let later = now + Duration::hours(1);
    d.create_team("team:acme", "Acme", "bob/work").unwrap();
    d.invite("a1", "alice/work", None, later).unwrap();
    d.enroll("a1", ("actor-a", "work"), now).unwrap();
    d.invite("a2", "alice/work", None, later).unwrap();
    d.enroll("a2", ("actor-a", "work"), now).unwrap();
    d.invite("a3", "alice/home", None, later).unwrap();
    let home = d.enroll("a3", ("actor-a", "home"), now).unwrap();
    assert_eq!(home.actor, "actor-a", "one store, another profile");
    d.invite("b1", "bob/work", None, later).unwrap();
    assert!(matches!(
        d.enroll("b1", ("actor-a", "work"), now),
        Err(StoreError::Declined(Reason::OtherActor))
    ));
    d.invite_by(
        "m1",
        ("alice/team", Some("team:acme")),
        Some("bob/work"),
        later,
    )
    .unwrap();
    assert!(
        matches!(
            d.enroll("m1", ("actor-a", "team"), now),
            Err(StoreError::Declined(Reason::OtherActor))
        ),
        "a team admin's code cannot take over a person's actor"
    );
    for bad in ["", "a:1", "a/b", "a b"] {
        assert!(matches!(
            d.enroll("b1", (bad, "work"), now),
            Err(StoreError::Declined(Reason::BadActor))
        ));
    }
    let bob = d.enroll("b1", ("actor-b", "work"), now).unwrap();
    assert_eq!(bob.actor, "actor-b", "the refusals spent nothing");
}

const OLD_DIRECTORY: &str = "
CREATE TABLE IF NOT EXISTS device (
  id TEXT PRIMARY KEY,
  user TEXT NOT NULL,
  actor TEXT NOT NULL,
  enrolled_at TEXT NOT NULL,
  revoked_at TEXT
);
CREATE TABLE IF NOT EXISTS tenant (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('personal', 'team')),
  name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS member (
  tenant TEXT NOT NULL REFERENCES tenant(id),
  user TEXT NOT NULL,
  admin INTEGER NOT NULL DEFAULT 0 CHECK (admin IN (0, 1)),
  PRIMARY KEY (tenant, user)
);
CREATE TABLE IF NOT EXISTS lease (
  tenant TEXT NOT NULL,
  session TEXT NOT NULL,
  device TEXT NOT NULL,
  fencing INTEGER NOT NULL CHECK (fencing > 0),
  expires_at TEXT NOT NULL,
  released INTEGER NOT NULL DEFAULT 0 CHECK (released IN (0, 1)),
  PRIMARY KEY (tenant, session)
);
CREATE TABLE IF NOT EXISTS invite (
  code_hash TEXT PRIMARY KEY,
  user TEXT NOT NULL,
  tenant TEXT REFERENCES tenant(id),
  expires_at TEXT NOT NULL,
  used_at TEXT
);
CREATE TABLE IF NOT EXISTS allow (
  net TEXT PRIMARY KEY,
  at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tenant_ban (
  tenant TEXT NOT NULL REFERENCES tenant(id),
  device TEXT NOT NULL REFERENCES device(id),
  at TEXT NOT NULL,
  PRIMARY KEY (tenant, device)
);
";

const OLD_LOG: &str = "
CREATE TABLE IF NOT EXISTS row (
  seq INTEGER PRIMARY KEY,
  actor TEXT NOT NULL,
  clock INTEGER NOT NULL CHECK (clock >= 0),
  kind TEXT NOT NULL,
  body TEXT NOT NULL,
  by_device TEXT NOT NULL,
  at TEXT NOT NULL,
  UNIQUE (actor, clock)
);
";

const OLD_UPGRADE: &str = "ALTER TABLE invite ADD COLUMN by_user TEXT;";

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
fn a_server_database_built_the_old_way_opens_as_a_fresh_one() {
    let dir = tempfile::tempdir().unwrap();
    let fresh = dir.path().join("fresh.db");
    drop(Directory::open(&fresh).unwrap());
    assert_eq!(version(&fresh), 1);
    for upgraded in [true, false] {
        let old = dir.path().join(format!("old-{upgraded}.db"));
        {
            let conn = Connection::open(&old).unwrap();
            conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
                .unwrap();
            conn.execute_batch(OLD_DIRECTORY).unwrap();
            if upgraded {
                conn.execute_batch(OLD_UPGRADE).unwrap();
            }
            conn.execute(
                "INSERT INTO tenant (id, kind, name) VALUES ('team:acme', 'team', 'Acme')",
                [],
            )
            .unwrap();
        }
        let d = Directory::open(&old).unwrap();
        d.invite_by(
            "c1",
            ("alice/home", Some("team:acme")),
            Some("bob/work"),
            OffsetDateTime::now_utc() + Duration::hours(1),
        )
        .unwrap();
        drop(d);
        assert_eq!(version(&old), 1, "upgraded {upgraded}");
        assert_eq!(layout(&old), layout(&fresh), "upgraded {upgraded}");
        drop(Directory::open(&old).unwrap());
        assert_eq!(layout(&old), layout(&fresh), "a second open is a no-op");
    }
}

#[test]
fn a_tenant_log_built_the_old_way_opens_as_a_fresh_one() {
    let dir = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    let fresh = tempfile::tempdir().unwrap();
    SqliteLogs::new(fresh.path())
        .unwrap()
        .append("t1", "dev", &[row("a", 1)], now)
        .unwrap();
    let file = format!("{}.db", hash("t1"));
    let old = dir.path().join(&file);
    {
        let conn = Connection::open(&old).unwrap();
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
            .unwrap();
        conn.execute_batch(OLD_LOG).unwrap();
        conn.execute(
            "INSERT INTO row (actor, clock, kind, body, by_device, at) \
             VALUES ('a', 1, 'event', '{}', 'dev', 'then')",
            [],
        )
        .unwrap();
    }
    let logs = SqliteLogs::new(dir.path()).unwrap();
    assert_eq!(
        logs.append("t1", "dev", &[row("a", 1), row("a", 2)], now)
            .unwrap(),
        1
    );
    drop(logs);
    assert_eq!(version(&old), 1);
    assert_eq!(layout(&old), layout(&fresh.path().join(&file)));
}

#[test]
fn a_server_database_from_a_newer_build_is_refused_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.db");
    drop(Directory::open(&path).unwrap());
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 2)
        .unwrap();
    let said = Directory::open(&path).unwrap_err().to_string();
    assert_eq!(
        said,
        "the sync server database is at schema 2, newer than this build understands (1); \
         update Monochrome before opening it"
    );
    assert_eq!(version(&path), 2);
}
