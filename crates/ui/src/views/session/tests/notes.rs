use mono_core::domain::{Repo, RepoMeta, Session, SessionId};
use mono_core::store::{Store, notes, repos, sessions};

use super::*;
use crate::views::session::transcript::Entry;

fn store_with_session() -> (tempfile::TempDir, PathBuf, SessionId) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    let store = Store::open(&db).unwrap();
    let repo = Repo {
        id: mono_core::domain::RepoId::new(),
        path: dir.path().join("acme"),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let s = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: time::OffsetDateTime::now_utc(),
        ended_at: None,
        transcript_path: "/tmp/acme.jsonl".into(),
    };
    sessions::insert(store.conn(), &s).unwrap();
    let origin = sessions::Origin {
        repo: repo.id,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(store.conn(), s.id, &origin).unwrap();
    (dir, db, s.id)
}

fn filed(db: &Path) -> Vec<notes::Note> {
    let store = Store::open(db).unwrap();
    let repo = repos::list(store.conn()).unwrap()[0].id;
    notes::list(store.conn(), repo, &notes::Filter::default()).unwrap()
}

fn said(v: &SessionView, id: model::TabId) -> Vec<String> {
    let (entries, _) = v.model.agent(id).unwrap().transcript.input();
    entries
        .iter()
        .filter_map(|e| match &**e {
            Entry::Note(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn save_files_the_last_answer_with_its_session_and_says_so() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (_dir, db, session) = store_with_session();
    let root = PathBuf::from("/");
    let mut c = ctx(&pool, &root);
    c.db = Some(db.clone());
    let text = SessionEvent::Text {
        text: "## Proxies\nall up".into(),
    };
    let (mut v, id) = seated(vec![text]);
    agent_tab(&mut v, id).session = Some(session);
    settle(&mut v, &c, vec![Msg::SaveNote(id)]);
    let notes = filed(&db);
    assert_eq!(notes.len(), 1);
    let n = &notes[0];
    assert_eq!(
        (n.title.as_str(), n.body.as_str()),
        ("Proxies", "## Proxies\nall up")
    );
    assert_eq!(
        (n.session, n.source),
        (Some(session), notes::Source::Session)
    );
    assert_eq!(n.event, None);
    assert_eq!(said(&v, id), ["Saved to notes: Proxies"]);
}

#[test]
fn a_copied_selection_is_saved_instead_once() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (_dir, db, session) = store_with_session();
    let root = PathBuf::from("/");
    let mut c = ctx(&pool, &root);
    c.db = Some(db.clone());
    let text = SessionEvent::Text {
        text: "answer".into(),
    };
    let (mut v, id) = seated(vec![text]);
    agent_tab(&mut v, id).session = Some(session);
    let _ = drain(v.update(Msg::Copy("picked line".into()), &c));
    settle(&mut v, &c, vec![Msg::SaveNote(id)]);
    settle(&mut v, &c, vec![Msg::SaveNote(id)]);
    let bodies: Vec<String> = filed(&db).into_iter().map(|n| n.body).collect();
    assert_eq!(bodies.len(), 2);
    assert!(bodies.contains(&"picked line".to_owned()), "{bodies:?}");
    assert!(bodies.contains(&"answer".to_owned()), "then the answer");
}

#[test]
fn a_save_without_a_store_or_text_says_why_in_the_transcript() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let root = PathBuf::from("/");
    let c = ctx(&pool, &root);
    let (mut v, id) = seated(vec![]);
    settle(&mut v, &c, vec![Msg::SaveNote(id)]);
    assert_eq!(said(&v, id), ["Not saved to notes: nothing to save"]);
    assert!(
        drain(v.update(Msg::SaveNote(id + 100), &c)).is_empty(),
        "no tab"
    );
}

#[test]
fn a_copy_made_before_newer_output_is_stale_and_the_answer_goes() {
    let rt = runtime();
    let pool = Pool::new(rt.handle().clone());
    let (_dir, db, session) = store_with_session();
    let root = PathBuf::from("/");
    let mut c = ctx(&pool, &root);
    c.db = Some(db.clone());
    let text = |t: &str| SessionEvent::Text { text: t.into() };
    let (mut v, id) = seated(vec![text("first")]);
    agent_tab(&mut v, id).session = Some(session);
    let _ = drain(v.update(Msg::Copy("old line".into()), &c));
    agent_tab(&mut v, id)
        .transcript
        .push(text("the new answer"));
    settle(&mut v, &c, vec![Msg::SaveNote(id)]);
    let bodies: Vec<String> = filed(&db).into_iter().map(|n| n.body).collect();
    assert_eq!(bodies, ["first\n\nthe new answer"]);
}
