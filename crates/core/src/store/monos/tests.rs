use super::*;
use crate::domain::Session;
use crate::store::{Store, repos, sessions};
use time::macros::datetime;

fn sample(name: &str) -> Mono {
    Mono {
        id: MonoId::new(),
        name: name.into(),
        soul: "Reviews every change twice.".into(),
        profile: None,
        model: None,
        effort: None,
        projects: Vec::new(),
        memory_dir: None,
        created_at: datetime!(2026-11-01 09:00:00 UTC),
        archived: false,
    }
}

fn session(c: &Connection, ended: bool) -> SessionId {
    let s = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "harness-a".into(),
        model: "model-a".into(),
        started_at: datetime!(2026-11-01 10:00:00 UTC),
        ended_at: ended.then_some(datetime!(2026-11-01 11:00:00 UTC)),
        transcript_path: "/data/t/1.jsonl".into(),
    };
    sessions::insert(c, &s).unwrap();
    s.id
}

#[test]
fn a_mono_round_trips_with_its_projects_in_order() {
    let s = Store::open_in_memory().unwrap();
    let c = s.conn();
    let (a, b) = (
        repos::tests::sample("/src/acme"),
        repos::tests::sample("/src/beta"),
    );
    repos::insert(c, &a).unwrap();
    repos::insert(c, &b).unwrap();
    let mut m = sample("Laya");
    m.projects = vec![b.id, a.id];
    m.profile = Some("work".into());
    m.model = Some("model-a".into());
    m.effort = Some("high".into());
    m.memory_dir = Some("/home/acme/.monos/laya".into());
    insert(c, &m).unwrap();
    assert_eq!(get(c, m.id).unwrap(), Some(m.clone()));
    m.name = "Laya II".into();
    m.soul = "Asks before it acts.".into();
    m.projects = vec![a.id];
    m.model = None;
    m.archived = true;
    assert!(update(c, &m).unwrap());
    assert_eq!(get(c, m.id).unwrap(), Some(m.clone()));
    assert!(delete(c, m.id).unwrap());
    assert!(!delete(c, m.id).unwrap());
    assert!(!update(c, &m).unwrap(), "gone");
    assert_eq!(get(c, m.id).unwrap(), None);
}

#[test]
fn names_are_unique_in_any_case_and_the_list_puts_archived_last() {
    let s = Store::open_in_memory().unwrap();
    let c = s.conn();
    let (mut zed, ops) = (sample("zed"), sample("Ops"));
    insert(c, &zed).unwrap();
    insert(c, &ops).unwrap();
    let err = insert(c, &sample("ZED")).unwrap_err();
    assert!(err.is_unique_violation(), "{err}");
    let names = |c| {
        list(c)
            .unwrap()
            .into_iter()
            .map(|m| m.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(c), ["Ops", "zed"]);
    zed.archived = true;
    update(c, &zed).unwrap();
    let mut alpha = sample("alpha");
    alpha.archived = true;
    insert(c, &alpha).unwrap();
    assert_eq!(names(c), ["Ops", "alpha", "zed"]);
}

#[test]
fn a_removed_repo_leaves_the_monos_projects_and_a_bad_one_is_refused() {
    let s = Store::open_in_memory().unwrap();
    let c = s.conn();
    let r = repos::tests::sample("/src/acme");
    repos::insert(c, &r).unwrap();
    let mut m = sample("Laya");
    m.projects = vec![r.id];
    insert(c, &m).unwrap();
    repos::delete(c, r.id).unwrap();
    assert_eq!(get(c, m.id).unwrap().unwrap().projects, vec![]);
    let mut bad = sample("Ops");
    bad.projects = vec![RepoId::new()];
    assert!(insert(c, &bad).unwrap_err().is_foreign_key_violation());
    assert_eq!(get(c, bad.id).unwrap(), None, "nothing half-written");
}

#[test]
fn a_session_names_its_mono_and_parent_and_the_mono_lists_it() {
    let s = Store::open_in_memory().unwrap();
    let c = s.conn();
    let m = sample("Laya");
    insert(c, &m).unwrap();
    let (parent, child, other) = (session(c, true), session(c, false), session(c, true));
    assert_eq!(lineage(c, child).unwrap(), Some((None, None)));
    assert!(set_lineage(c, parent, Some(m.id), None).unwrap());
    assert!(set_lineage(c, child, Some(m.id), Some(parent)).unwrap());
    assert!(!set_lineage(c, SessionId::new(), Some(m.id), None).unwrap());
    assert_eq!(lineage(c, child).unwrap(), Some((Some(m.id), Some(parent))));
    assert_eq!(lineage(c, SessionId::new()).unwrap(), None);
    let listed: Vec<SessionId> = sessions(c, m.id).unwrap().iter().map(|l| l.id).collect();
    assert_eq!(listed.len(), 2);
    assert!(listed.contains(&parent) && listed.contains(&child));
    assert!(!listed.contains(&other));
    assert_eq!(working(c).unwrap(), vec![m.id], "the child still runs");
    sessions::end(c, child, datetime!(2026-11-01 12:00:00 UTC)).unwrap();
    assert_eq!(working(c).unwrap(), vec![]);
    sessions::delete(c, parent).unwrap();
    assert_eq!(lineage(c, child).unwrap(), Some((Some(m.id), None)));
    delete(c, m.id).unwrap();
    assert_eq!(lineage(c, child).unwrap(), Some((None, None)), "row kept");
}

#[test]
fn a_monos_sessions_are_newest_first() {
    let s = Store::open_in_memory().unwrap();
    let c = s.conn();
    let m = sample("Laya");
    insert(c, &m).unwrap();
    let (old, new) = (session(c, true), session(c, true));
    let mut row = sessions::get(c, new).unwrap().unwrap();
    row.started_at = datetime!(2026-11-02 10:00:00 UTC);
    sessions::update(c, &row).unwrap();
    for id in [old, new] {
        set_lineage(c, id, Some(m.id), None).unwrap();
    }
    let got: Vec<SessionId> = sessions(c, m.id).unwrap().iter().map(|l| l.id).collect();
    assert_eq!(got, [new, old]);
}
