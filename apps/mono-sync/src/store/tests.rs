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
        Err(StoreError::Refused(OTHER_ACTOR))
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
            Err(StoreError::Refused(OTHER_ACTOR))
        ),
        "a team admin's code cannot take over a person's actor"
    );
    for bad in ["", "a:1", "a/b", "a b"] {
        assert!(matches!(
            d.enroll("b1", (bad, "work"), now),
            Err(StoreError::Refused(BAD_ACTOR))
        ));
    }
    let bob = d.enroll("b1", ("actor-b", "work"), now).unwrap();
    assert_eq!(bob.actor, "actor-b", "the refusals spent nothing");
}
