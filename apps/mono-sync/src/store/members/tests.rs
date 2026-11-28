use time::Duration;

use super::*;
use mono_sync::proto::personal;

fn enrolled(dir: &Directory, user: &str, now: OffsetDateTime) -> Device {
    let code = format!("code-{user}-{}", uuid::Uuid::new_v4());
    dir.invite(&code, user, None, now + Duration::hours(1))
        .unwrap();
    let person = user.split('/').next().unwrap_or(user);
    dir.enroll(&code, (&format!("actor-{person}"), "work"), now)
        .unwrap()
}

#[test]
fn an_old_directory_gains_the_invite_author_and_keeps_its_codes() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("server.db");
    let now = OffsetDateTime::now_utc();
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "CREATE TABLE invite (code_hash TEXT PRIMARY KEY, user TEXT NOT NULL, \
         tenant TEXT, expires_at TEXT NOT NULL, used_at TEXT);",
    )
    .unwrap();
    old.execute(
        "INSERT INTO invite (code_hash, user, tenant, expires_at) VALUES (?1, 'ann/work', NULL, ?2)",
        params![
            super::super::hash("old-code"),
            stamp(now + Duration::hours(1))
        ],
    )
    .unwrap();
    drop(old);
    let dir = Directory::open(&path).unwrap();
    let ann = dir.enroll("old-code", ("actor-ann", "work"), now).unwrap();
    assert_eq!(dir.tenants_for(&ann).unwrap(), [personal("ann/work")]);
    drop(dir);
    Directory::open(&path).unwrap();
}

#[test]
fn members_are_listed_with_devices_and_a_team_keeps_its_last_admin() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = Directory::open(&tmp.path().join("server.db")).unwrap();
    let now = OffsetDateTime::now_utc();
    dir.create_team("team:acme", "Acme", "carol/work").unwrap();
    let carol = enrolled(&dir, "carol/work", now);
    let bob = enrolled(&dir, "bob/work", now);
    assert_eq!(
        dir.tenant_kind("team:acme").unwrap().as_deref(),
        Some("team")
    );
    assert_eq!(dir.tenant_kind("team:none").unwrap(), None);
    assert!(dir.is_admin("team:acme", "carol/work").unwrap());
    assert!(!dir.is_admin("team:acme", "bob/work").unwrap());
    let ban = Target::Device(bob.id.clone());
    let no = dir.remove("team:acme", &ban, now);
    assert!(matches!(no, Err(StoreError::Refused(w)) if w.contains("not in this team")));
    let mine = dir.remove(&personal("bob/work"), &ban, now);
    assert!(matches!(mine, Err(StoreError::Refused(w)) if w.contains("personal")));
    let gone = dir.remove("team:none", &ban, now);
    assert!(matches!(gone, Err(StoreError::Refused("no such tenant"))));
    dir.invite_by(
        "join-bob",
        ("bob/work", Some("team:acme")),
        Some("carol/work"),
        now + Duration::hours(1),
    )
    .unwrap();
    assert_eq!(dir.join("join-bob", "bob/work", now).unwrap(), "team:acme");
    assert!(dir.allowed("team:acme", &bob).unwrap());
    assert!(dir.remove("team:acme", &ban, now).unwrap());
    assert!(!dir.remove("team:acme", &ban, now).unwrap(), "once");
    assert!(!dir.allowed("team:acme", &bob).unwrap());
    assert!(dir.allowed(&personal("bob/work"), &bob).unwrap());
    assert_eq!(dir.tenants_for(&bob).unwrap(), [personal("bob/work")]);
    let listed = dir.members("team:acme").unwrap();
    assert_eq!(
        listed,
        [
            Member {
                user: "bob/work".into(),
                admin: false,
                devices: vec![MemberDevice {
                    id: bob.id,
                    actor: "actor-bob".into(),
                    revoked: false,
                    banned: true,
                }],
            },
            Member {
                user: "carol/work".into(),
                admin: true,
                devices: vec![MemberDevice {
                    id: carol.id,
                    actor: "actor-carol".into(),
                    revoked: false,
                    banned: false,
                }],
            },
        ]
    );
    let last = dir.remove("team:acme", &Target::User("carol/work".into()), now);
    assert!(matches!(last, Err(StoreError::Refused(w)) if w.contains("one admin")));
    assert!(
        dir.remove("team:acme", &Target::User("bob/work".into()), now)
            .unwrap()
    );
    assert_eq!(dir.members("team:acme").unwrap().len(), 1);
    dir.invite("dev-code", "bob/work", None, now + Duration::hours(1))
        .unwrap();
    let no_team = dir.join("dev-code", "bob/work", now);
    assert!(matches!(no_team, Err(StoreError::Refused(w)) if w.contains("not a team")));
}

#[test]
fn a_removed_member_cannot_come_back_with_a_code_from_before() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = Directory::open(&tmp.path().join("server.db")).unwrap();
    let now = OffsetDateTime::now_utc();
    dir.create_team("team:acme", "Acme", "carol/work").unwrap();
    enrolled(&dir, "bob/work", now);
    dir.invite_by(
        "spare",
        ("bob/work", Some("team:acme")),
        Some("carol/work"),
        now + Duration::hours(1),
    )
    .unwrap();
    dir.invite("own", "bob/work", None, now + Duration::hours(1))
        .unwrap();
    dir.remove("team:acme", &Target::User("bob/work".into()), now)
        .unwrap();
    assert!(matches!(
        dir.join("spare", "bob/work", now),
        Err(StoreError::Refused("the join code is not known"))
    ));
    assert!(!dir.member("team:acme", "bob/work").unwrap());
    let other = dir.enroll("own", ("actor-bob", "work"), now).unwrap();
    assert_eq!(other.user, "bob/work", "codes outside the team stay");
}
