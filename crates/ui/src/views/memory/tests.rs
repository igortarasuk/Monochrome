use crate::wiring::Trust;
use std::sync::Arc;

use mono_core::domain::RepoId;
use mono_core::memory::{Kind, RecordId, Source};

use super::model::{Effect, MemoryDoc, MemoryRow, Msg as M, Op, STALE, source_word};
use super::view::{kind_tone, op_label, stacked};
use super::*;
use crate::testing::drain;
use crate::testing::geometry::{disjoint, inside};
use crate::theme;

fn pool() -> (Pool, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (Pool::new(rt.handle().clone()), rt)
}

fn id(clock: u64) -> RecordId {
    RecordId {
        actor: "0a1b".into(),
        clock,
    }
}

fn row(clock: u64, kind: Kind, text: &str) -> MemoryRow {
    MemoryRow {
        audience: None,
        id: id(clock),
        kind,
        text: text.into(),
        paths: vec!["src/gen.rs".into()],
        stale: false,
        pinned: false,
        source: Source::Agent,
        created: "11-01 10:00".into(),
        mark: crate::views::share::Mark::default(),
    }
}

fn doc(repo: RepoId, rows: Vec<MemoryRow>) -> Arc<MemoryDoc> {
    Arc::new(MemoryDoc {
        repo,
        query: String::new(),
        rows,
        passes: Vec::new(),
    })
}

fn shown(rows: Vec<MemoryRow>) -> (MemoryView, tokio::runtime::Runtime, RepoId) {
    let (pool, rt) = pool();
    let mut v = MemoryView::new(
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
            query: String::new()
        }]
    );
    let _ = v.apply(M::Loaded {
        generation: 1,
        repo,
        result: Ok(doc(repo, rows)),
    });
    (v, rt, repo)
}

fn pass_head(head: &str) -> String {
    head.rsplit_once(" · +").map_or(head, |(a, _)| a).to_owned()
}

fn sees(v: &MemoryView, text: &str) -> bool {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.find(text).is_ok()
}

fn menu_messages(v: &MemoryView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.menu_view(Look::DEFAULT).unwrap());
    act(&mut ui);
    ui.into_messages().collect()
}

fn messages(v: &MemoryView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    act(&mut ui);
    ui.into_messages().collect()
}

#[test]
fn a_row_says_who_wrote_it_and_what_it_offers() {
    let mut r = row(1, Kind::Gotcha, "t");
    assert_eq!(r.meta(), ["agent", "11-01 10:00", "src/gen.rs"]);
    assert_eq!(r.ops(), [Op::ShareTo, Op::Pin, Op::Delete]);
    r.stale = true;
    r.pinned = true;
    r.paths.clear();
    r.source = Source::Reducer;
    assert_eq!(
        r.meta(),
        ["observed", "stale", "pinned", "11-01 10:00", "no files"]
    );
    assert_eq!(r.ops(), [Op::ShareTo, Op::Unpin, Op::Delete]);
    assert_eq!(source_word(Source::Engineer), "engineer");
    assert_eq!(
        [Op::Pin, Op::Unpin, Op::ShareTo, Op::Delete].map(Op::label),
        ["Pin", "Unpin", "Share to…", "Delete"]
    );
    assert_eq!(op_label(Op::Delete, true), "Delete? Press again");
    assert_eq!(op_label(Op::Pin, true), "Pin");
    assert_eq!(kind_tone(Look::DEFAULT, Kind::Gotcha), theme::MODIFIED);
    assert_eq!(kind_tone(Look::DEFAULT, Kind::Decision), theme::ADDED);
    assert_eq!(kind_tone(Look::DEFAULT, Kind::Note), theme::TEXT_MUTED);
}

#[test]
fn the_page_says_what_it_waits_for() {
    let (pool, _rt) = pool();
    let mut v = MemoryView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    assert!(sees(&v, "No projects yet."));
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    assert!(sees(&v, "reading memory…"));
    let _ = v.model.update(M::Opened);
    let _ = v.apply(M::Loaded {
        generation: 1,
        repo,
        result: Ok(doc(repo, vec![])),
    });
    assert!(sees(
        &v,
        "No memory yet. Ended sessions teach it; agents write notes."
    ));
    assert!(sees(&v, "0 records"));
    let _ = v.model.update(M::Query("zzz".into()));
    let mut searched = (*doc(repo, vec![])).clone();
    searched.query = "zzz".into();
    let _ = v.apply(M::Loaded {
        generation: 2,
        repo,
        result: Ok(Arc::new(searched)),
    });
    assert!(sees(&v, "Nothing recalled for this search."));
}

#[test]
fn typing_in_the_search_reads_again_with_the_query() {
    let (mut v, _rt, repo) = shown(vec![]);
    let msgs = messages(&v, |ui| {
        ui.click("Search memory").unwrap();
        ui.typewrite("gen");
    });
    let last = msgs.last().cloned().unwrap();
    assert!(
        matches!(&last, Msg::Model(M::Query(q)) if q == "gen"),
        "{last:?}"
    );
    let fx = v.model.update(M::Query("gen".into()));
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 2,
            repo,
            query: "gen".into()
        }]
    );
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
fn a_row_press_selects_and_the_detail_shows_text_files_and_actions() {
    let mut r = row(1, Kind::Gotcha, "run gen before the tests");
    r.stale = true;
    let (mut v, _rt, _) = shown(vec![r]);
    assert!(sees(&v, "Select a record to see it in full."));
    let msgs = messages(&v, |ui| {
        ui.click("run gen before the tests").unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::Select(s))] if *s == id(1)));
    for m in msgs {
        let _ = v.update(m);
    }
    for text in [
        "Pin",
        "Share to…",
        "Delete",
        "Stale: a linked file changed since this was written.",
    ] {
        assert!(sees(&v, text), "{text}");
    }
}

#[test]
fn pin_runs_once_and_its_end_reads_again() {
    let (mut v, _rt, repo) = shown(vec![row(1, Kind::Note, "n")]);
    let _ = v.apply(M::Select(id(1)));
    let msgs = messages(&v, |ui| {
        ui.click("Pin").unwrap();
    });
    assert!(matches!(
        msgs.as_slice(),
        [Msg::Model(M::Act {
            generation: 1,
            op: Op::Pin,
            ..
        })]
    ));
    let act = |op| M::Act {
        generation: 1,
        id: id(1),
        op,
    };
    assert_eq!(
        v.model.update(act(Op::Pin)),
        vec![Effect::Run {
            repo,
            id: id(1),
            op: Op::Pin
        }]
    );
    assert!(v.model.busy);
    assert!(
        v.model.update(act(Op::Delete)).is_empty(),
        "one job at a time"
    );
    assert!(v.model.update(M::Restructure).is_empty());
    let fx = v.model.update(M::Done(Ok("pinned".into())));
    assert!(!v.model.busy);
    assert_eq!(v.model.notice.as_ref().unwrap().text, "pinned");
    assert!(matches!(
        fx.as_slice(),
        [Effect::Load { generation: 2, .. }]
    ));
    let _ = v.model.update(M::Done(Err("the record is gone".into())));
    assert!(v.model.notice.as_ref().unwrap().error);
}

#[test]
fn delete_asks_twice_and_an_unoffered_op_is_dropped() {
    let mut r = row(1, Kind::Note, "n");
    r.pinned = true;
    let (mut v, _rt, repo) = shown(vec![r]);
    let act = |op| M::Act {
        generation: 1,
        id: id(1),
        op,
    };
    assert!(v.model.update(act(Op::Pin)).is_empty(), "already pinned");
    assert!(v.model.update(act(Op::Delete)).is_empty());
    let _ = v.apply(M::Select(id(1)));
    assert!(sees(&v, "Delete? Press again"));
    assert_eq!(
        v.model.update(act(Op::Delete)),
        vec![Effect::Run {
            repo,
            id: id(1),
            op: Op::Delete
        }]
    );
    let _ = v.model.update(M::Select(id(2)));
    assert_eq!(v.model.confirm, None);
}

#[test]
fn a_press_on_an_older_read_is_refused_and_reads_again() {
    let (mut v, _rt, repo) = shown(vec![row(1, Kind::Note, "n")]);
    let _ = v.model.update(M::Reload);
    let fx = v.model.update(M::Act {
        generation: 1,
        id: id(1),
        op: Op::Pin,
    });
    assert_eq!(v.model.notice.as_ref().unwrap().text, STALE);
    assert_eq!(
        fx,
        vec![Effect::Load {
            generation: 3,
            repo,
            query: String::new()
        }]
    );
}

#[test]
fn restructure_runs_for_the_shown_project() {
    let (mut v, _rt, repo) = shown(vec![]);
    let msgs = messages(&v, |ui| {
        ui.click(crate::testing::ph(crate::icons::ui::Ui::DotsThree).as_str())
            .unwrap();
    });
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::OpenMenu { .. })]));
    let _ = v.model.update(M::OpenMenu { at: (0.0, 0.0) });
    let msgs = menu_messages(&v, |ui| {
        ui.click(super::model::RESTRUCTURE).unwrap();
    });
    assert!(matches!(
        msgs.as_slice(),
        [Msg::Model(M::Menu(crate::widgets::menu::Msg::Act(
            super::model::MenuAct::Restructure
        )))]
    ));
    let act = crate::widgets::menu::Msg::Act(super::model::MenuAct::Restructure);
    assert_eq!(
        v.model.update(M::Menu(act)),
        vec![Effect::Restructure { repo }]
    );
    assert!(v.model.menu.is_none(), "the menu closes on its act");
    let (pool, _rt) = pool();
    let mut none = MemoryView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    assert!(none.model.update(M::Restructure).is_empty(), "no project");
}

#[test]
fn picking_a_project_resets_and_reads_it() {
    let (pool, _rt) = pool();
    let mut v = MemoryView::new(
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
    assert!(v.model.update(M::Opened).is_empty(), "opened once");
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
    let (mut v, _rt, _) = shown(vec![row(1, Kind::Gotcha, "first record text")]);
    let _ = v.apply(M::Select(id(1)));
    let _ = v.model.update(M::Act {
        generation: 1,
        id: id(1),
        op: Op::ShareTo,
    });
    let l = Look::DEFAULT;
    assert!(!stacked(l, 1600.0) && stacked(l, 500.0));
    for width in [1600.0, 500.0] {
        let size = iced::Size::new(width, 900.0);
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.view(l));
        let row_at = ui.find("first record text").unwrap().bounds();
        let card = ui.find("masking…").unwrap().bounds();
        let page = iced::Rectangle::new(iced::Point::ORIGIN, size);
        assert!(inside(card, page), "{width}: {card:?}");
        assert!(disjoint(row_at, card), "{width}");
    }
}

#[test]
fn the_page_runs_its_jobs_in_the_pool_and_reports_back() {
    let (pool, _rt) = pool();
    let mut v = MemoryView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let read = drain(v.open());
    let refusal = |m: &Msg| match m {
        Msg::Model(
            M::Loaded { result: Err(e), .. } | M::Done(Err(e)) | M::SyncPreviewed(_, Err(e)),
        ) => e.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(read.len(), 1);
    assert!(
        refusal(&read[0]).starts_with("no data directory"),
        "no store"
    );
    for e in [
        Effect::Run {
            repo,
            id: id(1),
            op: Op::Pin,
        },
        Effect::SyncPreview { repo, id: id(1) },
        Effect::Restructure { repo },
    ] {
        let out = drain(v.effect(e));
        assert_eq!(out.len(), 1);
        assert!(!refusal(&out[0]).is_empty());
    }
    let port = crate::widgets::virtual_list::Port {
        offset: 0.0,
        height: 100.0,
        width: 100.0,
        content: 0.0,
    };
    let scrolled = v.update(Msg::Scrolled(port));
    assert!(drain(scrolled).is_empty());
    v.follow(Look::DEFAULT);
}

#[test]
fn with_no_record_picked_the_detail_shows_the_passes_and_undo_runs_once() {
    use super::model::PassRow;
    use super::pass::{UNDO, Word, lines, summary};
    use super::view::PASSES_TITLE;
    let (pool, _rt) = pool();
    let mut v = MemoryView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let _ = v.model.update(M::Opened);
    let pass = PassRow {
        share: Vec::new(),
        id: 7,
        when: "11-05 10:00".into(),
        added: vec![(Kind::Convention, "tabs, not\nspaces".into())],
        replaced: vec![],
        removed: vec![(Kind::Decision, "ship on fridays".into())],
    };
    let mut d = (*doc(repo, vec![row(1, Kind::Note, "n")])).clone();
    d.passes = vec![pass.clone()];
    let _ = v.apply(M::Loaded {
        generation: 1,
        repo,
        result: Ok(Arc::new(d)),
    });
    let head = summary(&pass);
    assert_eq!(head, "◇ memory pass 11-05 10:00 · +1 ~0 −1");
    let l = lines(&pass);
    assert_eq!(
        (l[0].sign, l[0].kind, l[0].words.len()),
        ('+', Kind::Convention, 3),
        "tabs, not spaces: the newline is a space"
    );
    assert_eq!(
        (l[1].sign, &l[1].words[0]),
        ('−', &Word::Del("ship".into()))
    );
    assert!(!sees(&v, PASSES_TITLE), "passes live on their own tab");
    let tab = messages(&v, |ui| {
        ui.click("Passes").unwrap();
    });
    assert!(matches!(
        tab.as_slice(),
        [Msg::Model(M::Tab(super::model::Tab::Passes))]
    ));
    let _ = v.apply(M::Tab(super::model::Tab::Passes));
    assert!(sees(&v, PASSES_TITLE) && sees(&v, &pass_head(&head)));
    assert!(
        sees(&v, "Added") && sees(&v, "Removed") && !sees(&v, "Replaced"),
        "the card shows the groups that have lines"
    );
    let msgs = messages(&v, |ui| {
        ui.click(UNDO).unwrap();
    });
    assert!(matches!(
        msgs.as_slice(),
        [Msg::Model(M::Undo {
            generation: 1,
            pass: 7
        })]
    ));
    let undo = |pass| M::Undo {
        generation: 1,
        pass,
    };
    assert_eq!(
        v.model.update(undo(7)),
        vec![Effect::Undo { repo, pass: 7 }]
    );
    assert!(v.model.update(undo(7)).is_empty(), "one job at a time");
    let _ = v.model.update(M::Done(Ok("pass undone".into())));
    let fx = v.model.update(undo(8));
    assert_eq!(v.model.notice.as_ref().unwrap().text, STALE);
    assert!(matches!(fx.as_slice(), [Effect::Load { .. }]));
    let _ = v.apply(M::Tab(super::model::Tab::Records));
    let _ = v.apply(M::Select(id(1)));
    assert!(!sees(&v, PASSES_TITLE), "the records tab shows no passes");
}

#[test]
fn a_pass_pairs_an_addition_with_the_record_it_replaced() {
    use super::model::PassRow;
    let old = |id: &str, t: &str| (id.to_owned(), Kind::Decision, t.to_owned());
    let p = PassRow::of(
        1,
        "now".into(),
        vec![
            (Kind::Decision, "ship on mondays".into(), Some("a".into())),
            (Kind::Decision, "and tuesdays".into(), Some("a".into())),
            (Kind::Note, "fresh".into(), Some("gone-elsewhere".into())),
            (Kind::Note, "plain".into(), None),
        ],
        vec![
            old("a", "ship on fridays"),
            old("", "no id kept"),
            old("b", "dropped"),
        ],
    );
    assert_eq!(
        p.replaced,
        [(
            Kind::Decision,
            "ship on fridays".to_owned(),
            "ship on mondays".to_owned()
        )],
        "one removal pairs once"
    );
    let added: Vec<&str> = p.added.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(added, ["and tuesdays", "fresh", "plain"]);
    let removed: Vec<&str> = p.removed.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(
        removed,
        ["no id kept", "dropped"],
        "an empty id never pairs"
    );
}

#[test]
fn the_journal_shows_a_replacement_old_then_new_under_its_head() {
    use super::model::PassRow;
    use super::pass::{Word, lines, summary};
    let (pool, _rt) = pool();
    let mut v = MemoryView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let _ = v.model.update(M::Opened);
    let pass = PassRow {
        share: Vec::new(),
        id: 3,
        when: "11-08 14:02".into(),
        added: vec![],
        replaced: vec![(Kind::Decision, "takes resetsAt".into(), "takes both".into())],
        removed: vec![],
    };
    let l = lines(&pass);
    assert_eq!(l.len(), 1);
    assert_eq!(
        (l[0].sign, l[0].kind),
        ('~', Kind::Decision),
        "one line for the pair"
    );
    assert_eq!(
        l[0].words,
        [
            Word::Same("takes".into()),
            Word::Del("resetsAt".into()),
            Word::Ins("both".into()),
        ]
    );
    let head = summary(&pass);
    let mut d = (*doc(repo, vec![row(1, Kind::Note, "n")])).clone();
    d.passes = vec![pass];
    let _ = v.apply(M::Loaded {
        generation: 1,
        repo,
        result: Ok(Arc::new(d)),
    });
    let _ = v.apply(M::Tab(super::model::Tab::Passes));
    assert!(sees(&v, &pass_head(&head)) && head.ends_with("+0 ~1 −0"));
    assert!(
        sees(&v, "~1 "),
        "the counts are drawn apart, in their colours"
    );
    assert!(sees(&v, "Replaced") && !sees(&v, "Added"));
}

#[test]
fn each_added_or_replacing_line_of_a_pass_shares_its_record_and_removals_do_not() {
    use super::model::{PassRow, PassShare};
    use crate::views::share::{self, Badge, CardMsg};
    let mine = |c: u64, badge: Option<Badge>| Some(PassShare { id: id(c), badge });
    let p = PassRow::with_ids(
        7,
        "11-14 14:02".into(),
        vec![
            (
                mine(1, Some(Badge::Team)),
                (Kind::Convention, "run tests".into(), None),
            ),
            (
                mine(2, None),
                (Kind::Decision, "accepts both".into(), Some("old".into())),
            ),
        ],
        vec![
            ("old".into(), Kind::Decision, "takes resetsAt".into()),
            ("gone".into(), Kind::Gotcha, "thinking empty".into()),
        ],
    );
    assert_eq!(p.line_share(0).map(|s| s.badge), Some(Some(Badge::Team)));
    assert_eq!(p.line_share(1).map(|s| s.id.clone()), Some(id(2)), "~ line");
    assert!(p.line_share(2).is_none(), "AL1: − is not shared");
    let (pool, _rt) = pool();
    let mut v = MemoryView::new(
        pool,
        None,
        mono_core::zone::LocalZone::utc(),
        Trust::default(),
    );
    let repo = RepoId::new();
    v.set_projects(vec![(repo, "acme".into())], None);
    let _ = v.model.update(M::Opened);
    let d = MemoryDoc {
        passes: vec![p],
        ..(*doc(repo, Vec::new())).clone()
    };
    let _ = v.model.update(M::Loaded {
        generation: 1,
        repo,
        result: Ok(Arc::new(d)),
    });
    let _ = v.model.update(M::Tab(super::model::Tab::Passes));
    assert!(sees(&v, share::TEAM), "a shared line wears its badge");
    let fx = v.model.update(M::SharePass {
        generation: v.model.doc.generation(),
        id: id(2),
    });
    assert_eq!(fx, [Effect::SyncPreview { repo, id: id(2) }]);
    assert_eq!(v.model.sync_of(), Some(&id(2)));
    assert!(sees(&v, share::TITLE));
    let stale = v.model.update(M::SharePass {
        generation: v.model.doc.generation(),
        id: id(9),
    });
    assert!(
        matches!(stale.as_slice(), [Effect::Load { .. }]),
        "not in a pass"
    );
    let _ = v.model.update(M::Card(CardMsg::Cancel));
    assert!(v.model.sync.is_none());
}

#[test]
fn a_record_from_another_device_names_its_author_and_cannot_be_reshared() {
    use crate::views::share::{Badge, Mark};
    let mut r = row(1, Kind::Gotcha, "t");
    r.mark = Mark {
        badge: Some(Badge::Team),
        origin: Some("alex · desktop-19c2".into()),
        shares: Vec::new(),
    };
    assert_eq!(r.meta()[0], "alex · desktop-19c2", "AF1");
    assert!(!r.ops().contains(&Op::ShareTo));
    let (mut v, _rt, _repo) = shown(vec![r.clone()]);
    let _ = v.apply(M::Select(r.id));
    assert!(sees(&v, "Team"));
}
