use time::macros::datetime;

use super::*;
use crate::memory::{Draft, Evidence, Kind, Source};
use crate::redact::Redacted;
use crate::store::Store;

const T0: OffsetDateTime = datetime!(2026-11-14 09:00:00 UTC);

fn new(session: SessionId, kind: &str, at: OffsetDateTime) -> NewEvent {
    NewEvent {
        session,
        line: None,
        parent: None,
        kind: kind.into(),
        at,
        body: Redacted::archive(&format!("{{\"type\":\"{kind}\"}}")),
        request_id: None,
    }
}

fn put(conn: &Connection, e: &NewEvent) -> RecordId {
    append(conn, e).unwrap().unwrap()
}

#[test]
fn the_clock_takes_the_wall_and_counts_within_one_millisecond() {
    let first = Hlc::tick(None, 1_000);
    assert_eq!((first.wall_ms(), first.count()), (1_000, 0));
    let same = Hlc::tick(Some(first), 1_000);
    assert_eq!((same.wall_ms(), same.count()), (1_000, 1));
    let behind = Hlc::tick(Some(same), 900);
    assert_eq!((behind.wall_ms(), behind.count()), (1_000, 2));
    let ahead = Hlc::tick(Some(behind), 1_200);
    assert_eq!((ahead.wall_ms(), ahead.count()), (1_200, 0));
    let full = Hlc::new(5, u16::MAX);
    assert_eq!(Hlc::tick(Some(full), 5), Hlc::new(6, 0));
    assert!(first < same && same < behind && behind < ahead);
    assert_eq!(Hlc::from_raw(ahead.raw()), ahead);
}

#[test]
fn events_of_one_actor_get_rising_clocks_even_when_the_wall_stands_still() {
    let store = Store::open_in_memory().unwrap();
    let conn = store.conn();
    let s = SessionId::new();
    let a = put(conn, &new(s, "system", T0));
    let b = put(conn, &new(s, "assistant", T0));
    let c = put(conn, &new(s, "result", datetime!(2026-11-14 08:00:00 UTC)));
    assert_eq!(a.actor, b.actor);
    assert!(a.clock < b.clock && b.clock < c.clock);
    let wall = u64::try_from(T0.unix_timestamp() * 1000).unwrap();
    assert_eq!(Hlc::from_raw(a.clock).wall_ms(), wall);
    assert_eq!(
        Hlc::from_raw(c.clock).wall_ms(),
        wall,
        "a clock never goes back"
    );
    let actor: String = conn
        .query_row("SELECT actor FROM memory_actor", [], |r| r.get(0))
        .unwrap();
    assert_eq!(a.actor, actor, "the device is the memory actor");
}

#[test]
fn reading_after_a_mark_returns_only_later_events_of_that_session() {
    let store = Store::open_in_memory().unwrap();
    let conn = store.conn();
    let (s, other) = (SessionId::new(), SessionId::new());
    let a = put(conn, &new(s, "user", T0));
    put(conn, &new(other, "user", T0));
    let mut answer = new(s, "assistant", T0);
    answer.parent = Some(a.clone());
    answer.request_id = Some("req_0001".into());
    let b = put(conn, &answer);
    let all = after(conn, s, None).unwrap();
    assert_eq!(
        all.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
        [a.clone(), b.clone()]
    );
    assert_eq!(all[1].parent, Some(a.clone()));
    assert_eq!(all[1].request_id.as_deref(), Some("req_0001"));
    assert_eq!(get(conn, &b).unwrap().unwrap(), all[1]);
    let later = after(conn, s, Some(&a)).unwrap();
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].id, b);
    assert!(after(conn, s, Some(&b)).unwrap().is_empty());
    assert_eq!(latest(conn, s).unwrap(), Some(b));
    assert_eq!(latest(conn, SessionId::new()).unwrap(), None);
}

#[test]
fn the_pass_mark_is_kept_per_session_and_moves_forward() {
    let store = Store::open_in_memory().unwrap();
    let conn = store.conn();
    let s = SessionId::new();
    assert_eq!(upto(conn, s).unwrap(), None);
    let a = put(conn, &new(s, "user", T0));
    set_upto(conn, s, &a).unwrap();
    assert_eq!(upto(conn, s).unwrap(), Some(a));
    let b = put(conn, &new(s, "user", T0));
    set_upto(conn, s, &b).unwrap();
    assert_eq!(upto(conn, s).unwrap(), Some(b));
    assert_eq!(upto(conn, SessionId::new()).unwrap(), None);
}

#[test]
fn a_record_names_the_events_it_was_learned_from() {
    let store = Store::open_in_memory().unwrap();
    let conn = store.conn();
    let repo = crate::domain::Repo {
        id: crate::domain::RepoId::new(),
        path: "/srv/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: crate::domain::RepoMeta::default(),
    };
    crate::store::repos::insert(conn, &repo).unwrap();
    let s = SessionId::new();
    let cause = put(conn, &new(s, "user", T0));
    let d = Draft {
        id: crate::store::memory::clock(conn).unwrap().tick(),
        parent: None,
        session: Some(s),
        kind: Kind::Convention,
        source: Source::Reducer,
        text: "use rg".into(),
        links: vec![],
        evidence: vec![
            Evidence {
                event: format!("{}#memory.gc", s.0),
                excerpt: String::new(),
            },
            Evidence {
                event: cause.to_string(),
                excerpt: String::new(),
            },
        ],
    };
    let ids = crate::store::memory::insert(conn, repo.id, T0, &[d]).unwrap();
    assert_eq!(
        crate::store::memory::evidenced_by(conn, &cause).unwrap(),
        ids
    );
    let cols: Vec<(Option<String>, Option<i64>)> = conn
        .prepare("SELECT actor, clock FROM memory_evidence ORDER BY ord")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(cols[0], (None, None), "a session mark is no event");
    assert_eq!(cols[1].0.as_deref(), Some(cause.actor.as_str()));
    let tenant: Option<String> = conn
        .query_row("SELECT tenant FROM memory", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tenant, None, "a record is local until shared");
}

#[test]
fn shareable_rows_carry_a_tenant_that_starts_local() {
    let store = Store::open_in_memory().unwrap();
    for table in ["memory", "note", "skill"] {
        let n: i64 = store
            .conn()
            .query_row(
                "SELECT count(*) FROM pragma_table_info(?1) WHERE name = 'tenant' AND dflt_value IS NULL AND \"notnull\" = 0",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "{table}");
    }
}
