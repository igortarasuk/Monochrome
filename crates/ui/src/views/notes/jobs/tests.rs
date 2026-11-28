use mono_core::domain::{Repo, RepoMeta, Session};

use super::*;

struct Fx {
    _dir: tempfile::TempDir,
    db: std::path::PathBuf,
    repo: RepoId,
}

fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mono.db");
    let repo = Repo {
        id: RepoId::new(),
        path: dir.path().join("acme"),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    let store = Store::open(&db).unwrap();
    repos::insert(store.conn(), &repo).unwrap();
    Fx {
        _dir: dir,
        db,
        repo: repo.id,
    }
}

fn session_in(f: &Fx) -> SessionId {
    let store = Store::open(&f.db).unwrap();
    let s = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: OffsetDateTime::now_utc(),
        ended_at: None,
        transcript_path: "/tmp/acme.jsonl".into(),
    };
    sessions::insert(store.conn(), &s).unwrap();
    let origin = sessions::Origin {
        repo: f.repo,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(store.conn(), s.id, &origin).unwrap();
    s.id
}

#[test]
fn save_adds_then_edits_and_load_reads_with_kinds() {
    let f = fx();
    let db = Some(f.db.as_path());
    assert_eq!(
        save(db, f.repo, None, ("", "## Proxies\nall up", "audit")).unwrap(),
        "added"
    );
    let doc = load(
        db,
        (f.repo, &mono_core::store::profiles::Profiled::Any),
        &Query::default(),
        &LocalZone::utc(),
    )
    .unwrap();
    assert_eq!(doc.rows.len(), 1);
    let r = &doc.rows[0];
    assert_eq!((r.title.as_str(), r.kind.as_str()), ("Proxies", "audit"));
    assert_eq!(r.source, notes::Source::Engineer);
    assert_eq!(
        &doc.kinds[..notes::KINDS.len()],
        &notes::KINDS.map(str::to_owned)
    );
    assert_eq!(
        save(db, f.repo, Some(r.id), ("T", "new body", "done")).unwrap(),
        "saved"
    );
    let q = Query {
        text: "new body".into(),
        kind: Some("done".into()),
    };
    let doc = load(
        db,
        (f.repo, &mono_core::store::profiles::Profiled::Any),
        &q,
        &LocalZone::utc(),
    )
    .unwrap();
    assert_eq!(doc.rows[0].title, "T");
    assert_eq!(doc.query, q);
    let gone = save(db, f.repo, Some(r.id + 9), ("T", "b", "done")).unwrap_err();
    assert_eq!(gone, "the note is gone");
    let gone = load(
        db,
        (RepoId::new(), &mono_core::store::profiles::Profiled::Any),
        &Query::default(),
        &LocalZone::utc(),
    )
    .unwrap_err();
    assert_eq!(gone, "the project is gone");
}

#[test]
fn pin_unpin_and_delete_run_and_say_so() {
    let f = fx();
    let db = Some(f.db.as_path());
    save(db, f.repo, None, ("t", "b", "todo")).unwrap();
    let id = load(
        db,
        (f.repo, &mono_core::store::profiles::Profiled::Any),
        &Query::default(),
        &LocalZone::utc(),
    )
    .unwrap()
    .rows[0]
        .id;
    assert_eq!(
        run(
            db,
            (f.repo, &Profiled::Any),
            id,
            Op::Pin,
            &crate::testing::trust()
        )
        .unwrap(),
        "pinned"
    );
    let doc = load(
        db,
        (f.repo, &mono_core::store::profiles::Profiled::Any),
        &Query::default(),
        &LocalZone::utc(),
    )
    .unwrap();
    assert!(doc.rows[0].pinned);
    assert_eq!(
        run(
            db,
            (f.repo, &Profiled::Any),
            id,
            Op::Unpin,
            &crate::testing::trust()
        )
        .unwrap(),
        "unpinned"
    );
    assert_eq!(
        run(
            db,
            (f.repo, &Profiled::Any),
            id,
            Op::Delete,
            &crate::testing::trust()
        )
        .unwrap(),
        "deleted"
    );
    assert_eq!(
        run(
            db,
            (f.repo, &Profiled::Any),
            id,
            Op::Delete,
            &crate::testing::trust()
        )
        .unwrap_err(),
        "the note is gone"
    );
    assert!(
        run(
            db,
            (f.repo, &Profiled::Any),
            id,
            Op::Copy,
            &crate::testing::trust()
        )
        .is_err()
    );
}

#[test]
fn capture_files_into_the_sessions_project_with_its_link() {
    let f = fx();
    let db = Some(f.db.as_path());
    let s = session_in(&f);
    let said = capture(db, None, Some(s), "# Done\n- a").unwrap();
    assert_eq!(said, "Saved to notes: Done");
    let doc = load(
        db,
        (f.repo, &mono_core::store::profiles::Profiled::Any),
        &Query::default(),
        &LocalZone::utc(),
    )
    .unwrap();
    let r = &doc.rows[0];
    assert_eq!((r.session, r.source), (Some(s), notes::Source::Session));
    let store = Store::open(&f.db).unwrap();
    let n = notes::get(store.conn(), r.id).unwrap().unwrap();
    assert_eq!(n.event, None, "no stable message id");
    assert_eq!(
        capture(db, None, Some(s), "  ").unwrap_err(),
        "nothing to save"
    );
    let none = capture(db, None, Some(SessionId::new()), "x").unwrap_err();
    assert_eq!(none, "the session has no project");
    assert!(
        capture(db, Some(f.repo), None, "x").is_ok(),
        "the tab's project"
    );
}

#[test]
fn render_lays_out_markdown_at_the_columns() {
    let r = render(3, 7, "# Title\n\n- one\n- two", 40);
    assert_eq!((r.id, r.generation, r.cols), (3, 7, 40));
    let text: Vec<String> = (0..r.laid.rows.len())
        .map(|ix| transcript::row_text(&r.laid, ix))
        .collect();
    assert!(text.iter().any(|t| t.contains("Title")), "{text:?}");
    assert!(text.iter().any(|t| t.contains("one")), "{text:?}");
}

#[test]
fn the_last_answer_is_the_text_since_the_engineer_wrote() {
    let e = |x: Entry| Arc::new(x);
    let entries = vec![
        e(Entry::Text("old".into())),
        e(Entry::User("go".into())),
        e(Entry::Text("first".into())),
        e(Entry::Thinking("hm".into())),
        e(Entry::Text("second".into())),
        e(Entry::Error("x".into())),
    ];
    assert_eq!(last_answer(&entries), Some("first\n\nsecond".into()));
    assert_eq!(last_answer(&entries[..2]), None);
    assert_eq!(last_answer(&entries[..1]), Some("old".into()));
}

#[test]
fn a_shared_note_wears_its_badge_and_delete_retracts_it_from_the_tenant() {
    let f = fx();
    let db = Some(f.db.as_path());
    save(db, f.repo, None, ("t", "b", "todo")).unwrap();
    let any = Profiled::Any;
    let id = load(db, (f.repo, &any), &Query::default(), &LocalZone::utc())
        .unwrap()
        .rows[0]
        .id;
    let store = Store::open(&f.db).unwrap();
    let out = shares::Out {
        tenant: "personal:dev".into(),
        item_kind: "note".into(),
        item_key: id.to_string(),
        body: "x".into(),
    };
    shares::record_out(store.conn(), &out, OffsetDateTime::now_utc()).unwrap();
    let row = load(db, (f.repo, &any), &Query::default(), &LocalZone::utc())
        .unwrap()
        .rows[0]
        .clone();
    assert_eq!(row.mark.badge, Some(share::Badge::MyDevices));
    assert!(!row.mark.foreign() && row.ops().contains(&Op::Share));
    assert_eq!(
        run(db, (f.repo, &any), id, Op::Delete, &crate::testing::trust()).unwrap(),
        "deleted here and in the tenant",
        "AE1: one Delete"
    );
    assert!(
        shares::live_out(store.conn(), "note", &id.to_string())
            .unwrap()
            .is_empty()
    );
    let shared = shares::shared(store.conn()).unwrap();
    assert!(
        shared
            .iter()
            .any(|s| s.item_kind == mono_sync::share::RETRACT),
        "the tombstone goes out"
    );
}
