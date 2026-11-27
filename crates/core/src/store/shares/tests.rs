use time::macros::datetime;

use super::*;
use crate::domain::{Repo, RepoMeta, SessionId};
use crate::store::events::{self, NewEvent};
use crate::store::{Store, memory, repos};

const T0: OffsetDateTime = datetime!(2026-11-14 09:00:00 UTC);

fn out(tenant: &str) -> Out {
    Out {
        tenant: tenant.into(),
        item_kind: "record".into(),
        item_key: "k".into(),
        body: "b".into(),
    }
}

fn repo(store: &Store) -> RepoId {
    let r = Repo {
        id: RepoId::new(),
        path: "/srv/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &r).unwrap();
    r.id
}

#[test]
fn a_share_takes_the_next_clock_after_every_event_and_share_of_this_device() {
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let e = NewEvent {
        session: SessionId::new(),
        line: None,
        parent: None,
        kind: "user/message".into(),
        at: T0 + time::Duration::hours(1),
        body: "{}".into(),
        request_id: None,
    };
    let ev = events::append(c, &e).unwrap().unwrap();
    let first = record_out(c, &out("personal:a"), T0).unwrap();
    assert!(
        first.clock > ev.clock,
        "never below an event of the same actor"
    );
    let second = record_out(c, &out("personal:a"), T0).unwrap();
    assert!(second.clock > first.clock);
    assert_eq!(first.actor, actor(c).unwrap());
    assert_eq!(
        retract_out(c, &first, T0).unwrap().as_deref(),
        Some("personal:a")
    );
    assert_eq!(retract_out(c, &first, T0).unwrap(), None, "once");
    let all = shared(c).unwrap();
    assert_eq!(
        (all.len(), all[0].retracted, all[1].retracted),
        (2, true, false)
    );
    let live = live_out(c, "record", "k").unwrap();
    assert_eq!(live.iter().map(|s| &s.id).collect::<Vec<_>>(), [&second]);
    assert!(live_out(c, "skill", "k").unwrap().is_empty());
}

#[test]
fn an_incoming_record_lands_once_and_a_retract_removes_only_imported_rows() {
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let r = repo(&store);
    let inc = Incoming {
        share: RecordId {
            actor: "other".into(),
            clock: 7,
        },
        tenant: "personal:a".into(),
        origin: Some("a · dev-2".into()),
        profile: Some("/home/acme/.claude".into()),
        at: T0,
    };
    let rec = InRecord {
        id: RecordId {
            actor: "other".into(),
            clock: 3,
        },
        kind: Kind::Convention,
        text: "use rg".into(),
        paths: vec!["Makefile".into()],
    };
    assert!(import_record(c, &inc, r, &rec).unwrap());
    assert!(!import_record(c, &inc, r, &rec).unwrap(), "once");
    let got = memory::get(c, &rec.id).unwrap().unwrap();
    assert_eq!(got.links[0].path, "Makefile");
    assert!(retract_in(c, &inc.share, T0).unwrap());
    assert!(memory::get(c, &rec.id).unwrap().is_none());
    assert!(!retract_in(c, &inc.share, T0).unwrap());
    assert_eq!(cursor(c, "here").unwrap(), 0);
    set_cursor(c, "here", 9).unwrap();
    assert_eq!(cursor(c, "here").unwrap(), 9);
    let s = RemoteSession {
        tenant: "personal:a".into(),
        session: "s-1".into(),
        origin: None,
        state: "live".into(),
        at: "t".into(),
    };
    remote_session(c, &s).unwrap();
    remote_session(
        c,
        &RemoteSession {
            state: "ended".into(),
            ..s
        },
    )
    .unwrap();
    let all = remote_sessions(c).unwrap();
    assert_eq!((all.len(), all[0].state.as_str()), (1, "ended"));
}

#[test]
fn a_reshared_skill_updates_the_imported_copy_and_only_the_last_retract_removes_it() {
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let r = repo(&store);
    let inc = |clock: u64| Incoming {
        share: RecordId {
            actor: "other".into(),
            clock,
        },
        tenant: "team:acme".into(),
        origin: Some("bob · dev-2".into()),
        profile: Some("/home/acme/.claude".into()),
        at: T0,
    };
    let mut k = Skill {
        id: crate::domain::SkillId::new(),
        repo: Some(r),
        name: "release".into(),
        body: "v1".into(),
        sources: vec![],
        stale: false,
    };
    assert!(import_skill(c, &inc(1), &k).unwrap());
    k.body = "v2".into();
    k.name = "release-flow".into();
    assert!(import_skill(c, &inc(2), &k).unwrap(), "a newer share lands");
    assert!(!import_skill(c, &inc(2), &k).unwrap(), "once");
    let got = crate::store::skills::get(c, k.id).unwrap().unwrap();
    assert_eq!(
        (got.name.as_str(), got.body.as_str()),
        ("release-flow", "v2")
    );
    assert!(retract_in(c, &inc(1).share, T0).unwrap());
    assert!(
        crate::store::skills::get(c, k.id).unwrap().is_some(),
        "the newer share still holds it"
    );
    assert!(retract_in(c, &inc(2).share, T0).unwrap());
    assert!(crate::store::skills::get(c, k.id).unwrap().is_none());
    let mine = Skill {
        id: crate::domain::SkillId::new(),
        body: "local".into(),
        name: "mine".into(),
        ..k
    };
    crate::store::skills::insert(c, &mine).unwrap();
    let over = Skill {
        body: "theirs".into(),
        ..mine.clone()
    };
    import_skill(c, &inc(3), &over).unwrap();
    let kept = crate::store::skills::get(c, mine.id).unwrap().unwrap();
    assert_eq!(kept.body, "local", "a local skill is never overwritten");
}

#[test]
fn a_share_comes_after_every_team_link_this_device_has_seen() {
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let seen = crate::store::teams::Link {
        project: "p".into(),
        profile: None,
        tenant: Some("team:acme".into()),
        id: RecordId {
            actor: "zz-other".into(),
            clock: Hlc::tick(None, wall_ms(T0) + 60_000).raw(),
        },
    };
    crate::store::teams::set(c, &seen, T0).unwrap();
    let mine = record_out(c, &out("personal:a"), T0).unwrap();
    assert!(
        mine.clock > seen.id.clock,
        "a later local write wins the link"
    );
}
