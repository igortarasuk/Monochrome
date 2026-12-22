use std::fmt::Write as _;

use super::*;
use crate::views::repo::diff::DiffKey;
use crate::views::repo::model::Effect;
use crate::views::repo::model::fixtures::loaded;
use crate::views::repo::model::{Section, TreeId};
use crate::views::repo::tests::{pump, real_view, view_with_model as view_with};
use crate::views::repo::*;

#[test]
fn effects_that_need_a_session_do_nothing_without_one() {
    let (mut v, _rt) = view_with(loaded());
    assert!(v.session.is_none());
    for e in [
        Effect::Copy(String::new()),
        Effect::Copy("src/a.rs".into()),
        Effect::Why("src/a.rs".into()),
        Effect::OpenPath("src/a.rs".into()),
    ] {
        let name = format!("{e:?}");
        assert_eq!(v.effect(e).units(), 0, "{name} queued work");
    }
}

#[test]
fn copying_text_and_focusing_the_diff_find_field_queue_a_widget_action() {
    let (mut v, _rt) = view_with(loaded());
    let copy = v.effect(Effect::CopyText("acme-oid".into()));
    assert!(copy.units() > 0, "a clipboard write was queued");
    let focus = v.effect(Effect::Focus(model::Focus::DiffFind));
    assert!(focus.units() > 0, "the find field is focused");
}

#[test]
fn a_diff_search_and_an_explorer_layout_lost_with_the_pool_end_in_the_died_card() {
    let (mut v, rt) = view_with(loaded());
    let mut m = loaded();
    m.workspace = model::WorkspaceTab::Explorer;
    let listed = m.update(model::Msg::Listed(
        1,
        0,
        String::new(),
        Ok(Some(Arc::new(Vec::new()))),
    ));
    let layout = listed
        .into_iter()
        .find(|e| matches!(e, Effect::LayoutExplorer(_)))
        .expect("a listing asks for its layout");
    let doc = Arc::new(diff::build(
        DiffKey::Commit("0123456789abcdef".into()),
        None,
        Vec::new(),
        diff::HunkOp::None,
        diff::LONG_LINE,
    ));
    let search = Effect::DiffFind {
        doc,
        query: "x".into(),
        seq: 1,
    };
    rt.shutdown_background();
    for e in [layout, search] {
        let name = format!("{e:?}");
        let seen = super::tests::pump(&mut v, |v| v.effect(e));
        let died = |m: &Msg| matches!(m, Msg::Model(model::Msg::OpDone(Err(c))) if *c == ErrorCard::died());
        assert!(seen.iter().any(died), "{name}: {seen:?}");
    }
}

#[test]
fn the_pool_runs_file_detail_filter_message_and_diff_effects_to_their_messages() {
    let dir = crate::testing::temp_repo();
    let pdf = include_bytes!("../../../../../../tests/fixtures/pdf/shapes.pdf");
    crate::testing::put(dir.path().join("repo/report.pdf"), pdf);
    let (v, _rt) = real_view(dir.path());
    let mut v = v.with_search_path("/nonexistent-mono-path".into());
    let log = v.model.log.get().unwrap().clone();
    let head = log.commits[0].id.clone();
    let doc = Arc::new(diff::build(
        DiffKey::Commit(head.clone()),
        None,
        Vec::new(),
        diff::HunkOp::None,
        diff::LONG_LINE,
    ));
    let effects = vec![
        Effect::Fs(model::explorer_ops::FsOp::NewFile {
            dir: String::new(),
            name: "made.txt".into(),
        }),
        Effect::OpenPath(String::new()),
        Effect::LoadDetail(head.clone()),
        Effect::FilterLog(Box::new(model::FilterJob {
            log,
            generation: 1,
            query: "x".into(),
            case: false,
            seq: 1,
        })),
        Effect::CommitMessage(head),
        Effect::Expand {
            doc: doc.clone(),
            file: 0,
            hunk: 0,
            side: diff::Side::Top,
        },
        Effect::DiffFind {
            doc,
            query: "x".into(),
            seq: 1,
        },
        Effect::OpenPdf("report.pdf".into()),
        Effect::DrawPdf {
            rel: "report.pdf".into(),
            page: 0,
            scale: 0.2,
        },
        Effect::KeepPdfs(std::collections::HashSet::new()),
    ];
    for e in effects {
        let name = format!("{e:?}");
        let seen = pump(&mut v, |v| v.effect(e));
        assert!(!seen.is_empty(), "{name} answered nothing");
    }
    assert!(dir.path().join("repo/made.txt").is_file());
}

#[test]
fn opening_a_path_inside_the_project_reports_the_opener_that_was_not_found() {
    let dir = crate::testing::temp_repo();
    let (v, _rt) = real_view(dir.path());
    let mut v = v.with_search_path("/nonexistent-mono-path".into());
    let seen = pump(&mut v, |v| v.effect(Effect::OpenPath("src/lib.rs".into())));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::UrlOpened(Err(_))))),
        "{seen:?}"
    );
}

#[test]
fn a_pool_that_is_gone_ends_every_job_with_its_own_words() {
    let dir = crate::testing::temp_repo();
    let (mut v, rt) = real_view(dir.path());
    rt.shutdown_background();
    let blame = model::BlameJob {
        rel: "a.txt".into(),
        seq: 1,
        known: None,
    };
    let search = model::SearchJob {
        seq: 1,
        generation: 1,
        files: Arc::new(Vec::new()),
        fields: model::Fields::default(),
        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let effects = vec![
        Effect::ListFiles(1),
        Effect::Search(Box::new(search)),
        Effect::Blame(blame),
        Effect::OpenPdf("report.pdf".into()),
        Effect::DrawPdf {
            rel: "report.pdf".into(),
            page: 0,
            scale: 0.2,
        },
    ];
    let mut said = String::new();
    for e in effects {
        let seen = pump(&mut v, |v| v.effect(e));
        let _ = write!(said, "{seen:?}");
    }
    for words in [
        "the file list job stopped",
        "the search job stopped",
        "lost",
        "the job was lost",
    ] {
        assert!(said.contains(words), "{words} in {said}");
    }
    let gone = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dead = gone.handle().clone();
    drop(gone);
    let mut fresh = RepoView::new(
        RepoId::new(),
        "r".into(),
        dir.path().join("repo"),
        None,
        Pool::new(dead),
        Bus::new(),
        crate::testing::wiring(),
    );
    let seen = pump(&mut fresh, |v| v.boot());
    assert!(
        seen.iter().any(|m| matches!(m, Msg::Started(Err(_)))),
        "{seen:?}"
    );
}

#[test]
fn a_real_repository_runs_every_effect() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = real_view(dir.path());
    let m = &v.model;
    assert!(m.latest() >= 1 && !m.start_failed, "{:?}", m.errors);
    assert!(
        m.tree.get().is_some() && m.log.get().is_some() && m.branch_state.branches.get().is_some()
    );
    assert!(m.dirty_lines().is_some(), "numstat ran");
    assert!(m.explorer.doc.get().is_some(), "root listed and laid out");
    let g = m.latest();
    let seen = pump(&mut v, |v| {
        v.effect(Effect::IgnoreRules(
            g,
            String::new(),
            vec![("new.txt".into(), false)],
        ))
    });
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::IgnoreRules(..))))
    );
    let m = &v.model;
    let log = m.log.get().unwrap().clone();
    let tag = log::ChipKind::Tag;
    assert!(log.refs.iter().flatten().any(|c| c.kind == tag));
    let key = DiffKey::Path {
        section: Section::Unstaged,
        path: "a.txt".into(),
    };
    let seen = pump(&mut v, |v| v.apply(model::Msg::Select(key.clone())));
    let _ = seen;
    assert!(v.model.diff_shown() && v.model.diff_state.diff.get().is_some());
    let toggle = model::Msg::Toggle(TreeId::Section(model::Group::Changes));
    pump(&mut v, |v| v.apply(toggle));
    let seen = pump(&mut v, |v| v.apply(model::Msg::PolicyChanged));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::PolicyRead(_))))
    );
    pump(&mut v, |v| v.apply(model::Msg::ExpandDir("src".into())));
    assert!(v.model.explorer.listings.contains_key("src"));
    pump(&mut v, |v| {
        v.apply(model::Msg::OpenFile("README.md".into()))
    });
    assert!(
        v.model.editors.model("README.md").is_some(),
        "opened in the editor"
    );
    pump(&mut v, |v| v.perform(RepoAction::CopyPath));
    pump(&mut v, |v| {
        v.apply(model::Msg::FocusTab(Tab::Diff(key.clone())))
    });
    pump(&mut v, |v| v.perform(RepoAction::ToggleDiffMode));
    let seen = pump(&mut v, |v| v.apply(model::Msg::Hunk(0, 0, 0)));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::OpDone(Ok(()))))),
        "{seen:?}"
    );
    let seen = pump(&mut v, |v| v.perform(RepoAction::Stage));
    assert!(
        seen.iter()
            .all(|m| !matches!(m, Msg::Model(model::Msg::OpDone(Err(_))))),
        "{seen:?}"
    );
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::PanelEnd(_)))),
        "{seen:?}"
    );
    let (repo, generation) = {
        let s = v.session.as_ref().unwrap();
        (s.handle.id(), s.handle.latest().generation)
    };
    pump(&mut v, |v| {
        v.on_bus(&Event::RepoChanged { repo, generation })
    });
    let latest = v.model.latest();
    let seen = pump(&mut v, |v| v.primary(model::Primary::Fetch));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::PanelEnd(_))))
    );
    assert!(v.model.latest() >= latest);
    assert!(v.model.errors.is_empty(), "{:?}", v.model.errors);
}

#[test]
fn a_log_or_diff_read_superseded_between_its_steps_returns_nothing() {
    let dir = crate::testing::temp_repo();
    let (v, _rt) = real_view(dir.path());
    let s = v.session.clone().unwrap();
    let head = v.model.log.get().unwrap().commits[0].id.clone();
    let key = DiffKey::Commit(head);
    let scope = mono_git::read::RefScope::Standard;
    let lane = crate::pool::Lane::default();
    lane.enter(1);
    let token = lane.token(1);
    assert!(matches!(jobs::log(&s, scope, &token), Some(Ok(_))));
    assert!(matches!(jobs::diff(&s, &key, &token), Some(Ok(_))));
    lane.enter(2);
    assert!(
        jobs::log(&s, scope, &token).is_none(),
        "a newer log was asked for"
    );
    assert!(
        jobs::diff(&s, &key, &token).is_none(),
        "a newer diff was asked for"
    );
    assert!(matches!(jobs::log(&s, scope, &lane.token(2)), Some(Ok(_))));
}

#[test]
fn find_and_a_disk_check_run_in_the_pool_of_a_real_repository() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = real_view(dir.path());
    pump(&mut v, |v| v.apply(model::Msg::OpenAt("a.txt".into(), 1)));
    let bar = |act| model::Msg::Bar { group: 0, act };
    pump(&mut v, |v| {
        v.apply(bar(model::BarAct::Open(model::BarKind::Find)))
    });
    let seen = pump(&mut v, |v| v.apply(bar(model::BarAct::Query("e".into()))));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::Found { .. }))),
        "{seen:?}"
    );
    let found = v.model.editors.bars[&0].drawn("a.txt").unwrap();
    assert_eq!(found.matches.len(), 3, "one, three, the e of three");
    pump(&mut v, |v| v.apply(bar(model::BarAct::Close)));
    crate::testing::put(dir.path().join("repo/a.txt"), "changed\n");
    let snap = v.session.as_ref().unwrap().handle.latest();
    let mut next = (*snap).clone();
    next.generation = v.model.latest() + 1;
    let seen = pump(&mut v, |v| v.apply(model::Msg::Changed(Arc::new(next))));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::Checked(..)))),
        "{seen:?}"
    );
    let doc = v.model.editors.model("a.txt").unwrap();
    assert_eq!(doc.doc().text().to_string(), "changed\n");
    assert_eq!(v.file_icon("a.txt"), crate::icons::Icon::File);
    assert_eq!(v.name(), "repo");
}

#[test]
fn a_real_file_is_edited_saved_marked_against_head_and_its_layout_restored() {
    let dir = crate::testing::temp_repo();
    let (mut v, _rt) = real_view(dir.path());
    let seen = pump(&mut v, |v| v.apply(model::Msg::OpenAt("a.txt".into(), 2)));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::Base(..))))
    );
    let doc = v.model.editors.model("a.txt").expect("opened");
    assert_eq!(doc.doc().line_col(doc.doc().selection().head), (1, 0));
    assert!(!doc.hunks().is_empty(), "the change bars arrived");
    let edit = |input| model::Msg::Edit {
        group: 0,
        rel: "a.txt".into(),
        input: model::EditorInput {
            input,
            rows: 20,
            cols: 80,
        },
    };
    pump(&mut v, |v| {
        v.apply(edit(model::Input::Command(
            mono_core::editor::Command::Type("Z".into()),
        )))
    });
    let seen = pump(&mut v, |v| v.apply(edit(model::Input::Save)));
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::Saved(..)))),
        "{seen:?}"
    );
    assert_eq!(
        crate::testing::read(dir.path().join("repo/a.txt")).as_deref(),
        Some("one\nZ2\nthree\nfour\n")
    );
    assert!(!v.model.editors.model("a.txt").unwrap().is_dirty());
    let seen = pump(&mut v, |v| {
        v.split(model::SplitAct::Split(mono_core::layout::splits::Axis::Row))
    });
    assert!(
        seen.iter().any(|m| matches!(m, Msg::LayoutSaved(Ok(())))),
        "{seen:?}"
    );
    let id = v.id();
    let mut again = RepoView::new(
        id,
        "repo".into(),
        dir.path().join("repo"),
        Some(dir.path().join("m.db")),
        v.pool.clone(),
        Bus::new(),
        crate::testing::wiring(),
    );
    pump(&mut again, |v| v.boot());
    assert_eq!(again.model.tabs.layout().groups().len(), 2);
    assert!(
        again.model.editors.model("a.txt").is_some(),
        "its file is opened"
    );
    let _ = v.update(Msg::LayoutSaved(Err("disk full".into())));
}

#[test]
fn jobs_that_never_report_back_become_cards() {
    let dir = crate::testing::temp_repo();
    let (mut v, rt) = real_view(dir.path());
    rt.shutdown_background();
    let key = DiffKey::Path {
        section: Section::Unstaged,
        path: "a.txt".into(),
    };
    let mut seen = Vec::new();
    for msg in [
        model::Msg::Select(key),
        model::Msg::Toggle(TreeId::Section(model::Group::Changes)),
        model::Msg::PolicyChanged,
        model::Msg::OpenFile("README.md".into()),
        model::Msg::Action {
            action: RepoAction::CopyPath,
            top: 0,
        },
    ] {
        let t = v.apply(msg);
        seen.extend(crate::testing::drain(t));
    }
    let snap = v.model.snapshot.clone().unwrap();
    for e in [
        Effect::LoadTree(
            snap.clone(),
            std::collections::HashSet::new(),
            model::Layout::Tree,
        ),
        Effect::LoadLog(1, mono_git::read::RefScope::Standard),
        Effect::LoadBranches(snap.clone(), 1),
        Effect::Op(
            snap.clone(),
            v.model.policy(),
            mono_git::ops::OpRequest::Fetch,
        ),
        Effect::PanelOp(snap, v.model.policy(), mono_git::ops::OpRequest::Fetch),
        Effect::ListDir(1, 1, String::new()),
        Effect::Numstat(1),
    ] {
        let t = v.effect(e);
        seen.extend(crate::testing::drain(t));
    }
    let mut doc = crate::testing::editor_model("a.rs", "fn a() {}\n");
    doc.command(mono_core::editor::Command::Type("x".into()));
    let parse = doc.parse_job(0..10).unwrap();
    doc.set_base(1, Some(String::new()));
    let hunks = doc.hunk_job().unwrap();
    let save = doc
        .save_job(mono_core::settings::TrailingNewline::Keep)
        .unwrap();
    for e in [
        Effect::Save("a.rs".into(), save.unwrap()),
        Effect::Parse("a.rs".into(), parse),
        Effect::Hunks("a.rs".into(), hunks),
        Effect::SaveLayout(Box::default()),
    ] {
        seen.extend(crate::testing::drain(v.effect(e)));
    }
    assert!(
        seen.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::Saved(..)))),
        "{seen:?}"
    );
    assert!(seen.len() >= 10, "{seen:?}");
    for m in seen {
        let _ = v.update(m);
    }
    assert!(!v.model.errors.is_empty());
}
