use std::path::PathBuf;

use time::OffsetDateTime;
use time::macros::datetime;

use super::*;
use crate::domain::{Repo, RepoMeta, Session, Skill, SkillId};
use crate::memory::{Draft, Kind, Source};
use crate::redact::Redacted;
use crate::store::events::{self, NewEvent};
use crate::store::{Store, memory, notes, repos, sessions, skills};

const T0: OffsetDateTime = datetime!(2026-11-14 09:00:00 UTC);
const WORK: &str = "/home/acme/.claude-work";
const HOME: &str = "/home/acme/.claude";

struct Fx {
    store: Store,
    repo: RepoId,
}

fn fx() -> Fx {
    let store = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: "/srv/acme/widget".into(),
        name: "widget".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    Fx {
        store,
        repo: repo.id,
    }
}

fn session(f: &Fx, name: Option<&str>) -> SessionId {
    let s = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: T0,
        ended_at: None,
        transcript_path: PathBuf::new(),
    };
    sessions::insert(f.store.conn(), &s).unwrap();
    let origin = sessions::Origin {
        repo: f.repo,
        branch: None,
        title: "t".into(),
        profile: name.map(str::to_owned),
    };
    sessions::set_origin(f.store.conn(), s.id, &origin).unwrap();
    s.id
}

fn record(f: &Fx, session: Option<SessionId>, text: &str) -> crate::memory::RecordId {
    let d = Draft {
        id: memory::clock(f.store.conn()).unwrap().tick(),
        parent: None,
        session,
        kind: Kind::Convention,
        source: Source::Agent,
        text: text.into(),
        links: vec![],
        evidence: vec![],
    };
    memory::insert(f.store.conn(), f.repo, T0, &[d]).unwrap()[0].clone()
}

fn note(f: &Fx, session: Option<SessionId>, body: &str) {
    let n = notes::NewNote {
        title: Redacted::default(),
        body: Redacted::archive(body),
        kind: Redacted::archive("note"),
        source: notes::Source::Agent,
        session,
        event: None,
    };
    notes::insert(f.store.conn(), f.repo, T0, &n).unwrap();
}

fn texts(f: &Fx, who: &Profiled) -> Vec<String> {
    let mut out: Vec<String> = memory::list_as(f.store.conn(), f.repo, who)
        .unwrap()
        .into_iter()
        .map(|r| r.text)
        .collect();
    out.sort();
    out
}

fn only(dir: &str) -> Profiled {
    Profiled::Only(Some(dir.into()))
}

#[test]
fn rows_of_two_profiles_on_one_project_never_cross() {
    let f = fx();
    let conn = f.store.conn();
    let (work, home) = (session(&f, Some("work")), session(&f, None));
    set_session(conn, work, Some(WORK)).unwrap();
    set_session(conn, home, Some(HOME)).unwrap();
    record(&f, Some(work), "work uses glab");
    record(&f, Some(home), "home uses gh");
    note(&f, Some(work), "work note");
    note(&f, Some(home), "home note");
    assert_eq!(texts(&f, &only(WORK)), ["work uses glab"]);
    assert_eq!(texts(&f, &only(HOME)), ["home uses gh"]);
    assert_eq!(texts(&f, &Profiled::Any).len(), 2);
    let q = memory::Query {
        text: "uses".into(),
        limit: 10,
        ..memory::Query::default()
    };
    let found = memory::recall_as(conn, f.repo, &only(WORK), &q).unwrap();
    assert_eq!(
        found.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        ["work uses glab"]
    );
    let filter = notes::Filter::default();
    let listed = notes::list_as(conn, f.repo, &only(HOME), &filter).unwrap();
    assert_eq!(
        listed.iter().map(|n| n.body.as_str()).collect::<Vec<_>>(),
        ["home note"]
    );
    let found = notes::list_as(
        conn,
        f.repo,
        &only(HOME),
        &notes::Filter {
            text: "note".into(),
            kind: None,
        },
    )
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(Profiled::of_session(conn, work).unwrap(), only(WORK));
    assert_eq!(of_repo(conn, f.repo).unwrap(), [HOME, WORK]);
}

#[test]
fn the_journal_and_events_take_their_sessions_profile() {
    let f = fx();
    let conn = f.store.conn();
    let (work, home) = (session(&f, Some("work")), session(&f, None));
    set_session(conn, work, Some(WORK)).unwrap();
    set_session(conn, home, Some(HOME)).unwrap();
    for s in [work, home] {
        memory::apply_pass(conn, f.repo, s, T0, (&[], &[]), &Redacted::archive("[]")).unwrap();
    }
    let mine = memory::passes_as(conn, f.repo, &only(WORK), 10).unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].session, Some(work));
    assert_eq!(memory::passes(conn, f.repo, 10).unwrap().len(), 2);
    let e = NewEvent {
        session: home,
        line: None,
        parent: None,
        kind: "user/message".into(),
        at: T0,
        body: Redacted::archive("{}"),
        request_id: None,
    };
    events::append(conn, &e).unwrap().unwrap();
    let p: Option<String> = conn
        .query_row("SELECT profile FROM event", [], |r| r.get(0))
        .unwrap();
    assert_eq!(p.as_deref(), Some(HOME));
}

#[test]
fn a_row_without_a_session_takes_the_projects_only_profile_and_none_when_there_are_two() {
    let f = fx();
    let conn = f.store.conn();
    record(&f, None, "before any session");
    let work = session(&f, Some("work"));
    set_session(conn, work, Some(WORK)).unwrap();
    record(&f, None, "engineer while one profile");
    note(&f, None, "engineer note");
    let skill = Skill {
        id: SkillId::new(),
        repo: Some(f.repo),
        name: "deploy".into(),
        body: "b".into(),
        sources: vec![],
        stale: false,
    };
    skills::insert(conn, &skill).unwrap();
    assert_eq!(texts(&f, &only(WORK)), ["engineer while one profile"]);
    assert_eq!(texts(&f, &Profiled::Only(None)), ["before any session"]);
    let listed = notes::list_as(conn, f.repo, &only(WORK), &notes::Filter::default()).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(skills::list_as(conn, &only(WORK)).unwrap().len(), 1);
    assert!(skills::list_as(conn, &only(HOME)).unwrap().is_empty());
    let home = session(&f, None);
    set_session(conn, home, Some(HOME)).unwrap();
    record(&f, None, "engineer while two profiles");
    assert_eq!(
        texts(&f, &Profiled::Only(None)),
        ["before any session", "engineer while two profiles"]
    );
    assert!(skills::set_profile(conn, skill.id, Some(HOME)).unwrap());
    let got = skills::get_by_name_as(conn, Some(f.repo), &only(HOME), "deploy").unwrap();
    assert!(got.is_some());
    assert!(
        skills::get_by_name_as(conn, Some(f.repo), &only(WORK), "deploy")
            .unwrap()
            .is_none()
    );
}

#[test]
fn old_rows_take_their_sessions_profile_else_the_default_once() {
    let f = fx();
    let conn = f.store.conn();
    let (work, plain) = (session(&f, Some("work")), session(&f, None));
    record(&f, Some(work), "from work");
    record(&f, Some(plain), "from plain");
    record(&f, None, "from the engineer");
    note(&f, Some(work), "work note");
    memory::apply_pass(conn, f.repo, work, T0, (&[], &[]), &Redacted::archive("[]")).unwrap();
    let named = [
        ("work".to_owned(), WORK.to_owned()),
        ("own".to_owned(), HOME.to_owned()),
    ];
    let done = backfill(conn, &named, Some(HOME)).unwrap();
    assert_eq!(done.sessions, 2);
    assert_eq!(done.rows, 5);
    assert_eq!(of_session(conn, work).unwrap().as_deref(), Some(WORK));
    assert_eq!(of_session(conn, plain).unwrap().as_deref(), Some(HOME));
    assert_eq!(texts(&f, &only(WORK)), ["from work"]);
    assert_eq!(texts(&f, &only(HOME)), ["from plain", "from the engineer"]);
    assert_eq!(
        memory::passes_as(conn, f.repo, &only(WORK), 10)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(of_repo(conn, f.repo).unwrap(), [HOME, WORK]);
    assert_eq!(
        backfill(conn, &named, Some(HOME)).unwrap(),
        Backfilled::default()
    );
}
