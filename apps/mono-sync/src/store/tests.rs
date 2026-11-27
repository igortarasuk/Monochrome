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
        Err(StoreError::Refused(OTHER_PROFILE))
    ));
    let dev = d.enroll("c1", ("actor-d", "work"), now).unwrap();
    assert_eq!(dev.user, "dana/work");
}
