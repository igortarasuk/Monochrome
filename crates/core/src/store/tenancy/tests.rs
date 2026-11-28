use time::macros::datetime;

use super::*;
use crate::domain::{Repo, RepoMeta, Skill};
use crate::memory::Kind;
use crate::redact::Redacted;
use crate::store::shares::{InRecord, Incoming, import_note, import_record, import_skill};
use crate::store::{Store, repos};

fn repo(store: &Store, name: &str) -> RepoId {
    let r = Repo {
        id: RepoId::new(),
        path: format!("/srv/{name}").into(),
        name: name.into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &r).unwrap();
    r.id
}

fn incoming(clock: u64, tenant: &str) -> Incoming {
    Incoming {
        share: RecordId {
            actor: "other".into(),
            clock,
        },
        tenant: tenant.into(),
        origin: Some("alex · desktop-19c2".into()),
        profile: None,
        at: datetime!(2026-11-14 09:00 UTC),
    }
}

#[test]
fn imported_rows_carry_their_tenant_and_origin_and_local_rows_none() {
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let r = repo(&store, "acme");
    let other = repo(&store, "widget");
    let rec = InRecord {
        id: RecordId {
            actor: "other".into(),
            clock: 3,
        },
        kind: Kind::Gotcha,
        text: Redacted::archive("worktrees stay inside"),
        paths: Vec::new(),
    };
    assert!(import_record(c, &incoming(1, "team:acme"), r, &rec).unwrap());
    assert!(
        import_note(
            c,
            &incoming(2, "personal:a"),
            r,
            (
                &Redacted::archive("note"),
                &Redacted::archive("t"),
                &Redacted::archive("b")
            )
        )
        .unwrap()
    );
    let k = Skill {
        id: crate::domain::SkillId::new(),
        repo: Some(r),
        name: "review-mr".into(),
        body: "b".into(),
        sources: vec![],
        stale: false,
    };
    assert!(import_skill(c, &incoming(3, "team:acme"), &k).unwrap());
    let mark = |tenant: &str| Mark {
        tenant: tenant.into(),
        origin: Some("alex · desktop-19c2".into()),
    };
    assert_eq!(records(c, r).unwrap(), [(rec.id, mark("team:acme"))]);
    assert!(records(c, other).unwrap().is_empty(), "per project");
    let n = notes(c, r).unwrap();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].1, mark("personal:a"));
    assert!(notes(c, other).unwrap().is_empty());
    assert_eq!(skills(c).unwrap(), [(k.id, mark("team:acme"))]);
}
