use crate::wiring::Trust;
use std::sync::Arc;

use mono_core::domain::{RepoId, SessionId};
use mono_core::store::notes::Source;

use super::model::{Effect, Msg as M, NoteRow, NotesDoc, Op, Query, STALE, preview};
use super::view::{ALL, kind_choices, kind_tone, op_label, stacked};
use super::*;
use crate::testing::drain;
use crate::testing::geometry::disjoint;
use crate::theme;

fn pool() -> (Pool, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (Pool::new(rt.handle().clone()), rt)
}

fn row(id: i64, title: &str, body: &str) -> NoteRow {
    NoteRow {
        id,
        title: title.into(),
        body: body.into(),
        kind: "done".into(),
        source: Source::Session,
        session: None,
        pinned: false,
        updated: "11-02 10:00".into(),
        mark: crate::views::share::Mark::default(),
    }
}

fn doc(repo: RepoId, rows: Vec<NoteRow>) -> Arc<NotesDoc> {
    Arc::new(NotesDoc {
        repo,
        query: Query::default(),
        rows,
        kinds: vec!["done".into(), "zabbix".into()],
    })
}

fn shown(rows: Vec<NoteRow>) -> (NotesView, tokio::runtime::Runtime, RepoId) {
    let (pool, rt) = pool();
    let mut v = NotesView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let fx = v.model.update(M::Opened);
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 1,
            repo,
            query: Query::default()
        }]
    );
    let _ = v.model.update(M::Loaded {
        generation: 1,
        repo,
        result: Ok(doc(repo, rows)),
    });
    (v, rt, repo)
}

fn sees(v: &NotesView, text: &str) -> bool {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.find(text).is_ok()
}

fn messages(v: &NotesView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    act(&mut ui);
    ui.into_messages().collect()
}

fn select(v: &mut NotesView, id: i64) {
    let fx = v.model.update(M::Select(id));
    for e in fx {
        if let Effect::Render {
            id,
            generation,
            body,
            cols,
        } = e
        {
            let r = jobs::render(id, generation, &body, cols);
            let _ = v.model.update(M::Rendered(r));
        }
    }
}

#[test]
fn a_row_says_where_it_came_from_and_what_it_offers() {
    let mut r = row(1, "t", "first   words\nof the body");
    assert_eq!(
        r.meta(),
        ["session", "11-02 10:00", "first words of the body"]
    );
    assert_eq!(
        r.ops(),
        [Op::Edit, Op::Pin, Op::Copy, Op::Share, Op::Delete]
    );
    r.pinned = true;
    r.session = Some(SessionId::new());
    assert_eq!(r.meta()[1], "pinned");
    assert_eq!(
        r.ops(),
        [
            Op::Edit,
            Op::Unpin,
            Op::Copy,
            Op::OpenSession,
            Op::Share,
            Op::Delete
        ]
    );
    assert_eq!(preview(&"w ".repeat(40)).split(' ').count(), 24);
    assert_eq!(
        [
            Op::Edit,
            Op::Pin,
            Op::Unpin,
            Op::Copy,
            Op::OpenSession,
            Op::Delete
        ]
        .map(Op::label),
        [
            "Edit",
            "Pin",
            "Unpin",
            "Copy",
            "Open source session",
            "Delete"
        ]
    );
    assert_eq!(op_label(Op::Delete, true), "Delete? Press again");
    assert_eq!(op_label(Op::Pin, true), "Pin");
    assert_eq!(kind_tone(Look::DEFAULT, "done"), theme::ADDED);
    assert_eq!(kind_tone(Look::DEFAULT, "todo"), theme::MODIFIED);
    assert_eq!(kind_tone(Look::DEFAULT, "zabbix"), theme::TEXT_MUTED);
}

#[test]
fn the_page_says_what_it_waits_for() {
    let (pool, _rt) = pool();
    let mut v = NotesView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    assert!(sees(&v, "No projects yet."));
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    assert!(sees(&v, "reading notes…"));
    let _ = v.model.update(M::Opened);
    let _ = v.model.update(M::Loaded {
        generation: 1,
        repo,
        result: Ok(doc(repo, vec![])),
    });
    assert!(sees(&v, "No notes yet. Save from a session, or write one."));
    assert!(sees(&v, "0 notes"));
    let _ = v.model.update(M::Kind(Some("done".into())));
    let mut filtered = (*doc(repo, vec![])).clone();
    filtered.query.kind = Some("done".into());
    let _ = v.model.update(M::Loaded {
        generation: 2,
        repo,
        result: Ok(Arc::new(filtered)),
    });
    assert!(sees(&v, "No note matches."));
}

#[test]
fn the_kind_list_and_the_search_read_again_with_the_query() {
    let (mut v, _rt, repo) = shown(vec![]);
    let kinds = v.model.doc.get().unwrap().kinds.clone();
    let words: Vec<String> = kind_choices(&kinds)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(words, [ALL, "done", "zabbix"]);
    let fx = v.model.update(M::Kind(Some("zabbix".into())));
    assert!(
        matches!(&fx[..], [Effect::Load { generation: 2, query, .. }]
        if query.kind.as_deref() == Some("zabbix"))
    );
    assert!(v.model.update(M::Kind(Some("zabbix".into()))).is_empty());
    let msgs = messages(&v, |ui| {
        ui.click("Search notes, Enter").unwrap();
        ui.typewrite("pro");
    });
    assert!(matches!(msgs.last(), Some(Msg::Model(M::Search(q))) if q == "pro"));
    assert!(
        v.model.update(M::Search("pr".into())).is_empty(),
        "typing reads nothing"
    );
    assert!(sees(&v, super::model::SHORT));
    assert!(
        v.model.update(M::Submit).is_empty(),
        "too short for the index"
    );
    assert!(v.model.update(M::Search("proxy".into())).is_empty());
    let fx = v.model.update(M::Submit);
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 3,
            repo,
            query: Query {
                text: "proxy".into(),
                kind: Some("zabbix".into())
            }
        }]
    );
    let mut searched = (*doc(repo, vec![])).clone();
    searched.query.text = "proxy".into();
    let _ = v.model.update(M::Loaded {
        generation: 3,
        repo,
        result: Ok(Arc::new(searched)),
    });
    let fx = v.model.update(M::Search(String::new()));
    assert!(matches!(&fx[..], [Effect::Load { query, .. }] if query.text.is_empty()));
}

#[test]
fn a_failed_read_says_why_only_for_the_newest_read() {
    let (mut v, _rt, repo) = shown(vec![]);
    let _ = v.model.update(M::Reload);
    let _ = v.model.update(M::Loaded {
        generation: 1,
        repo,
        result: Err("old".into()),
    });
    assert_eq!(v.model.notice, None);
    let _ = v.model.update(M::Loaded {
        generation: 2,
        repo,
        result: Err("the project is gone".into()),
    });
    assert!(sees(&v, "the project is gone"));
    let _ = v.model.update(M::Dismiss);
    assert_eq!(v.model.notice, None);
}

#[test]
fn a_row_press_selects_and_the_detail_renders_the_markdown_body() {
    let (mut v, _rt, _) = shown(vec![row(1, "Proxy audit", "## Result\n- **all** up")]);
    assert!(sees(&v, "Select a note to read it."));
    let msgs = messages(&v, |ui| {
        ui.click("Proxy audit").unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::Select(1))]));
    let fx = v.model.update(M::Select(1));
    assert!(matches!(&fx[..], [Effect::Render { id: 1, .. }]));
    assert!(sees(&v, "laying out…"));
    select(&mut v, 1);
    assert!(v.model.update(M::Select(1)).is_empty(), "laid already");
    for text in ["Result", "all", "Edit", "Copy", "Delete"] {
        assert!(sees(&v, text), "{text}");
    }
}

#[test]
fn a_narrower_body_lays_out_again_and_an_old_layout_is_dropped() {
    let (mut v, _rt, _) = shown(vec![row(1, "t", "body")]);
    select(&mut v, 1);
    let fx = v.model.update(M::Cols(30));
    assert!(matches!(&fx[..], [Effect::Render { cols: 30, .. }]));
    assert!(v.model.update(M::Cols(30)).is_empty());
    assert!(v.model.update(M::Cols(0)).is_empty());
    let laid_cols = |v: &NotesView| v.model.rendered.as_ref().map(|r| r.cols);
    let _ = v.model.update(M::Rendered(jobs::render(1, 1, "body", 99)));
    assert_eq!(laid_cols(&v), Some(100), "laid for other columns");
    let _ = v.model.update(M::Rendered(jobs::render(1, 1, "body", 30)));
    assert_eq!(laid_cols(&v), Some(30));
    let _ = v.model.update(M::Select(2));
    assert!(v.model.body().is_none(), "another note's body");
}

#[test]
fn pin_runs_once_and_its_end_reads_again() {
    let (mut v, _rt, repo) = shown(vec![row(1, "t", "b")]);
    select(&mut v, 1);
    let msgs = messages(&v, |ui| {
        ui.click("Pin").unwrap();
    });
    assert!(matches!(
        msgs.as_slice(),
        [Msg::Model(M::Act {
            generation: 1,
            op: Op::Pin,
            id: 1
        })]
    ));
    let act = |op| M::Act {
        generation: 1,
        id: 1,
        op,
    };
    assert_eq!(
        v.model.update(act(Op::Pin)),
        vec![Effect::Run {
            repo,
            id: 1,
            op: Op::Pin
        }]
    );
    assert!(
        v.model.update(act(Op::Delete)).is_empty(),
        "one job at a time"
    );
    let fx = v.model.update(M::Done(Ok("pinned".into())));
    assert!(!v.model.busy);
    assert_eq!(v.model.notice.as_ref().unwrap().text, "pinned");
    assert!(matches!(
        fx.as_slice(),
        [Effect::Load { generation: 2, .. }]
    ));
    let _ = v.model.update(M::Done(Err("the note is gone".into())));
    assert!(v.model.notice.as_ref().unwrap().error);
}

#[test]
fn delete_asks_twice_copy_and_open_session_go_out() {
    let mut r = row(1, "t", "the body");
    let s = SessionId::new();
    r.session = Some(s);
    let (mut v, _rt, repo) = shown(vec![r]);
    select(&mut v, 1);
    let act = |op| M::Act {
        generation: 1,
        id: 1,
        op,
    };
    assert!(v.model.update(act(Op::Unpin)).is_empty(), "not pinned");
    assert!(v.model.update(act(Op::Delete)).is_empty());
    assert!(sees(&v, "Delete? Press again"));
    assert_eq!(
        v.model.update(act(Op::Delete)),
        vec![Effect::Run {
            repo,
            id: 1,
            op: Op::Delete
        }]
    );
    let _ = v.model.update(M::Done(Ok("deleted".into())));
    let _ = v.model.update(M::Loaded {
        generation: 2,
        repo,
        result: Ok(doc(
            repo,
            vec![{
                let mut r = row(1, "t", "the body");
                r.session = Some(s);
                r
            }],
        )),
    });
    let again = |op| M::Act {
        generation: 2,
        id: 1,
        op,
    };
    assert_eq!(
        v.model.update(again(Op::Copy)),
        vec![Effect::Copy("the body".into())]
    );
    let (_, acts) = v.apply(again(Op::OpenSession));
    assert_eq!(acts, vec![Act::Session { repo, id: s }]);
    let _ = v.model.update(M::Select(2));
    assert_eq!(v.model.confirm, None);
}

#[test]
fn a_press_on_an_older_read_is_refused_and_reads_again() {
    let (mut v, _rt, repo) = shown(vec![row(1, "t", "b")]);
    let _ = v.model.update(M::Reload);
    let fx = v.model.update(M::Act {
        generation: 1,
        id: 1,
        op: Op::Pin,
    });
    assert_eq!(v.model.notice.as_ref().unwrap().text, STALE);
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 3,
            repo,
            query: Query::default()
        }]
    );
}

#[test]
fn edit_fills_the_form_and_save_sends_the_editor_text() {
    let (mut v, _rt, repo) = shown(vec![row(1, "Old", "old body")]);
    select(&mut v, 1);
    let _ = v.apply(M::Act {
        generation: 1,
        id: 1,
        op: Op::Edit,
    });
    assert_eq!(v.editor.text().trim_end(), "old body");
    assert!(sees(&v, "Save") && sees(&v, "Cancel"));
    let _ = v.model.update(M::Title("New".into()));
    let _ = v.model.update(M::DraftKind("todo".into()));
    let msgs = messages(&v, |ui| {
        ui.click("Save").unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Save]));
    let fx = v.model.update(M::Save("new body".into()));
    assert_eq!(
        fx,
        vec![Effect::Save {
            repo,
            id: Some(1),
            title: "New".into(),
            body: "new body".into(),
            kind: "todo".into()
        }]
    );
    assert!(v.model.update(M::Save("x".into())).is_empty(), "busy");
    let _ = v.model.update(M::Done(Err("the note is gone".into())));
    assert!(v.model.draft.is_some(), "a failed save keeps the form");
    let _ = v.model.update(M::Done(Ok("saved".into())));
    assert!(v.model.draft.is_none());
}

#[test]
fn a_new_note_needs_a_body_and_cancel_closes_the_form() {
    let (mut v, _rt, repo) = shown(vec![]);
    let msgs = messages(&v, |ui| {
        ui.click("New note").unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::New)]));
    let _ = v.apply(M::New);
    assert!(sees(&v, "Add note"));
    assert!(v.model.update(M::Save("  ".into())).is_empty());
    assert_eq!(v.model.notice.as_ref().unwrap().text, "a note needs a body");
    let fx = v.model.update(M::Save("text".into()));
    assert!(matches!(&fx[..], [Effect::Save { id: None, repo: r, .. }] if *r == repo));
    let _ = v.model.update(M::Done(Ok("added".into())));
    let _ = v.apply(M::New);
    let _ = v.model.update(M::CancelEdit);
    assert!(v.model.draft.is_none());
    let (pool, _rt) = pool();
    let mut none = NotesView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    assert!(none.model.update(M::New).is_empty(), "no project");
    assert!(drain(none.open()).is_empty());
    let _ = none.model.update(M::Title("t".into()));
    let _ = none.model.update(M::DraftKind("k".into()));
    assert!(none.model.update(M::Save("b".into())).is_empty());
}

#[test]
fn picking_a_project_resets_and_reads_it() {
    let (pool, _rt) = pool();
    let mut v = NotesView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let (a, b) = (RepoId::new(), RepoId::new());
    v.set_projects(vec![(b, "beta".into()), (a, "acme".into())], Some(b));
    assert_eq!(v.model.repo(), Some(b));
    assert_eq!(v.model.projects()[0].name, "acme");
    assert_eq!(v.model.update(M::Opened).len(), 1);
    assert_eq!(v.model.update(M::Opened).len(), 1, "each open reads");
    assert!(v.model.update(M::Pick(b)).is_empty());
    let fx = v.model.update(M::Pick(a));
    assert!(matches!(fx.as_slice(), [Effect::Load { repo, .. }] if *repo == a));
    let _ = v.model.update(M::Loaded {
        generation: 1,
        repo: b,
        result: Ok(doc(b, vec![])),
    });
    assert!(
        v.model.doc.get().is_none(),
        "another project's read is dropped"
    );
}

#[test]
fn list_and_detail_never_overlap_wide_or_stacked() {
    let (mut v, _rt, _) = shown(vec![row(1, "first note title", "the body")]);
    select(&mut v, 1);
    let l = Look::DEFAULT;
    assert!(!stacked(l, 1600.0) && stacked(l, 500.0));
    for width in [1600.0, 500.0] {
        let size = iced::Size::new(width, 900.0);
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(l));
        let row_at = ui.find("first note title").unwrap().bounds();
        let edit = ui.find("Edit").unwrap().bounds();
        assert!(disjoint(row_at, edit), "{width}");
    }
}

#[test]
fn the_page_runs_its_jobs_in_the_pool_and_reports_back() {
    let (pool, _rt) = pool();
    let mut v = NotesView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let read = drain(v.open());
    let refusal = |m: &Msg| match m {
        Msg::Model(M::Loaded { result: Err(e), .. } | M::Done(Err(e))) => e.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(read.len(), 1);
    assert!(refusal(&read[0]).starts_with("no data directory"));
    for e in [
        Effect::Run {
            repo,
            id: 1,
            op: Op::Pin,
        },
        Effect::Save {
            repo,
            id: None,
            title: String::new(),
            body: "b".into(),
            kind: "done".into(),
        },
    ] {
        let out = drain(v.effect(e));
        assert_eq!(out.len(), 1);
        assert!(!refusal(&out[0]).is_empty());
    }
    let laid = drain(v.effect(Effect::Render {
        id: 1,
        generation: 1,
        body: "x".into(),
        cols: 20,
    }));
    assert!(matches!(laid.as_slice(), [Msg::Model(M::Rendered(r))] if r.cols == 20));
    for none in [
        Effect::Fill(String::new()),
        Effect::OpenSession {
            repo,
            session: SessionId::new(),
        },
    ] {
        assert!(drain(v.effect(none)).is_empty());
    }
    let port = crate::widgets::virtual_list::Port {
        offset: 0.0,
        height: 100.0,
        width: 400.0,
        content: 0.0,
    };
    assert!(drain(v.update(Msg::Scrolled(port)).0).is_empty());
    let (_, acts) = v.update(Msg::BodyScrolled(port));
    assert!(acts.is_empty());
    assert_ne!(
        v.model.cols,
        crate::views::session::transcript::DEFAULT_COLS
    );
    let _ = v.update(Msg::Editor(text_editor::Action::Edit(
        text_editor::Edit::Insert('x'),
    )));
    assert_eq!(v.editor.text().trim_end(), "x");
    v.follow(Look::DEFAULT);
}

#[test]
fn a_late_layout_of_the_old_body_is_dropped_after_an_edit() {
    let (mut v, _rt, repo) = shown(vec![row(1, "t", "old body")]);
    let first = v.model.update(M::Select(1));
    assert!(matches!(&first[..], [Effect::Render { generation: 1, .. }]));
    let _ = v.model.update(M::Reload);
    let fx = v.model.update(M::Loaded {
        generation: 2,
        repo,
        result: Ok(doc(repo, vec![row(1, "t", "new body")])),
    });
    assert!(matches!(&fx[..], [Effect::Render { generation: 2, body, .. }] if body == "new body"));
    let cols = v.model.cols;
    let _ = v
        .model
        .update(M::Rendered(jobs::render(1, 2, "new body", cols)));
    let _ = v
        .model
        .update(M::Rendered(jobs::render(1, 1, "old body", cols)));
    let shown = v.model.rendered.as_ref().unwrap();
    assert_eq!(shown.generation, 2, "the late old layout is dropped");
}

#[test]
fn share_opens_the_card_under_the_note_and_a_foreign_note_cannot_be_reshared() {
    use crate::views::share::{Badge, CardMsg, Mark};
    let mut m = model::NotesModel::default();
    let repo = RepoId::new();
    m.set_projects(
        vec![model::Project {
            id: repo,
            name: "acme".into(),
        }],
        Some(repo),
    );
    let _ = m.update(M::Opened);
    let mut foreign = row(2, "theirs", "b");
    foreign.mark = Mark {
        badge: Some(Badge::Team),
        origin: Some("alex · desktop-19c2".into()),
        shares: Vec::new(),
    };
    assert_eq!(foreign.meta()[0], "alex · desktop-19c2", "AF1");
    assert!(!foreign.ops().contains(&Op::Share));
    let _ = m.update(M::Loaded {
        generation: 1,
        repo,
        result: Ok(doc(repo, vec![row(1, "mine", "b"), foreign])),
    });
    let fx = m.update(M::Act {
        generation: m.doc.generation(),
        id: 1,
        op: Op::Share,
    });
    assert_eq!(fx, [Effect::Preview { repo, id: 1 }]);
    assert!(m.share.is_some());
    assert!(
        m.update(M::Card(CardMsg::Confirm)).is_empty(),
        "not read yet"
    );
    let _ = m.update(M::Card(CardMsg::Cancel));
    assert!(m.share.is_none());
}
