use super::*;
use crate::domain::{Mono, Session};
use crate::redact::Redacted;
use crate::store::{Store, monos, sessions};
use time::macros::datetime;

fn mono(c: &Connection) -> MonoId {
    let m = Mono {
        id: MonoId::new(),
        name: "Laya".into(),
        soul: String::new(),
        profile: None,
        model: None,
        effort: None,
        projects: Vec::new(),
        memory_dir: None,
        created_at: datetime!(2026-11-01 09:00 UTC),
        archived: false,
    };
    monos::insert(c, &m).unwrap();
    m.id
}

fn ask(c: &Connection, mono: MonoId, at: OffsetDateTime) -> i64 {
    let r = Run {
        id: 0,
        mono,
        repo: None,
        prompt: "p".into(),
        parent: None,
        schedule: None,
        session: None,
        requested_at: at,
        error: None,
    };
    request(c, &r).unwrap()
}

#[test]
fn failed_and_expired_runs_close_and_leave_the_open_count() {
    let s = Store::open_in_memory().unwrap();
    let c = s.conn();
    let m = mono(c);
    let t = datetime!(2026-11-02 10:00 UTC);
    let old = ask(c, m, t - time::Duration::hours(1));
    let fresh = ask(c, m, t);
    let gone = ask(c, m, t);
    assert_eq!(open_count(c, m).unwrap(), 3);
    assert!(fail(c, gone, &Redacted::precise("the mono has no project"), t).unwrap());
    assert!(!fail(c, gone, &Redacted::precise("again"), t).unwrap());
    assert_eq!(
        expire(c, t - time::Duration::minutes(10), t).unwrap(),
        vec![old]
    );
    assert_eq!(
        run(c, old).unwrap().unwrap().error.as_deref(),
        Some("not started in time")
    );
    assert_eq!(run(c, fresh).unwrap().unwrap().error, None);
    assert_eq!(open_count(c, m).unwrap(), 1);
    let session = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "harness-a".into(),
        model: "model-a".into(),
        started_at: t,
        ended_at: Some(t),
        transcript_path: "/data/t/2.jsonl".into(),
    };
    sessions::insert(c, &session).unwrap();
    attach(c, fresh, session.id).unwrap();
    assert_eq!(open_count(c, m).unwrap(), 0, "its session ended");
}
