use std::sync::Arc;

use iced::keyboard::{self, key::Code, key::Physical};
use mono_agents::linear::connect::NO_KEY;
use mono_core::domain::{MergeRequest, MergeRequestState, Repo, Stage, Task, TaskId, Workstream};

use super::model::{BoardDoc, build, layout, stage_word};
use super::widgets::{
    Parts, STAGES, Trail, chip_label, fit, lead_width, mr_look, source_label, stage_tag_width,
    stage_tone,
};
use super::*;
use crate::testing::{drain, ph};
use crate::views::board::model::Msg as M;

fn pool() -> (Pool, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (Pool::new(rt.handle().clone()), rt)
}

fn task(title: &str, parent: Option<TaskId>) -> Task {
    Task {
        id: TaskId::new(),
        parent,
        source: TaskSource::Local,
        title: title.into(),
        purpose: String::new(),
        stage: Stage::Todo,
        tags: vec![],
        blocked_by: vec![],
    }
}

fn repo() -> Repo {
    Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    }
}

struct Seeded {
    p: Task,
    kid: Task,
    late: Task,
    repo: Repo,
}

fn seeded() -> (Seeded, BoardDoc) {
    seeded_titled("Edges")
}

fn seeded_titled(kid_title: &str) -> (Seeded, BoardDoc) {
    let r = repo();
    let mut p = task("Board view", None);
    p.source = TaskSource::Linear {
        identifier: "ENG-1".into(),
        url: "https://example.com/ENG-1".into(),
    };
    p.purpose = "The tree".into();
    p.tags = vec!["ui".into()];
    let kid = task(kid_title, Some(p.id));
    let mut late = task("Calendar", None);
    late.blocked_by = vec![p.id];
    let w = Workstream {
        id: mono_core::domain::WorkstreamId::new(),
        task: kid.id,
        repo: r.id,
        branch: "ENG-1-edges".into(),
        merge_request: Some(MergeRequest {
            url: "https://example.com/mr/1".into(),
            number: 1,
            state: MergeRequestState::Open,
        }),
        stage: Stage::Review,
    };
    let doc = build(
        vec![p.clone(), kid.clone(), late.clone()],
        vec![w],
        vec![r.clone()],
    );
    (
        Seeded {
            p,
            kid,
            late,
            repo: r,
        },
        doc,
    )
}

fn shown(doc: BoardDoc) -> (BoardView, tokio::runtime::Runtime) {
    let (pool, rt) = pool();
    let mut v = BoardView::new(pool, None);
    let _ = v.open();
    let laid = layout(&doc, &v.model.expanded);
    let _ = v.apply(M::Loaded {
        generation: 1,
        seq: 0,
        result: Ok((Arc::new(doc), Arc::new(laid))),
    });
    (v, rt)
}

fn messages(v: &BoardView, act: impl FnOnce(&mut iced_test::Simulator<'_, Msg>)) -> Vec<Msg> {
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    act(&mut ui);
    ui.into_messages().collect()
}

fn press(v: &mut BoardView, msgs: Vec<Msg>) -> Vec<Msg> {
    let mut out = Vec::new();
    for m in msgs {
        out.extend(drain(v.update(m)));
    }
    out
}

#[test]
fn the_page_says_what_it_is_waiting_for() {
    let (pool, _rt) = pool();
    let v = BoardView::new(pool, None);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("reading tasks…").is_ok());
    assert!(ui.find("Select a task to see its detail.").is_ok());
    let (v, _rt) = shown(BoardDoc::default());
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(
        ui.find("No tasks yet. Pull from Linear, or add one: palette, New local task.")
            .is_ok()
    );
    assert!(ui.find("0 tasks").is_ok());
}

#[test]
fn a_row_expands_and_collapses() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Board view").is_ok());
        assert!(ui.find("Edges").is_err(), "folded");
    }
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::CaretRight).as_str()).unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Toggle(id))] if *id == s.p.id));
    let folded = press(&mut v, msgs);
    assert!(matches!(
        &folded[..],
        [Msg::Model(M::Folded { seq: 1, .. })]
    ));
    press(&mut v, folded);
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find("Edges").is_ok());
        assert!(ui.find("acme · ENG-1-edges · open").is_ok());
    }
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::CaretDown).as_str()).unwrap();
    });
    let folded = press(&mut v, msgs);
    press(&mut v, folded);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Edges").is_err());
    assert!(!v.model.expanded.contains(&s.kid.id));
}

#[test]
fn a_chip_press_asks_the_app_to_jump() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Toggle(s.p.id));
    let laid = layout(v.model.doc.get().unwrap(), &v.model.expanded);
    let _ = v.apply(M::Folded {
        generation: 1,
        seq: 1,
        layout: Arc::new(laid),
    });
    let msgs = messages(&v, |ui| {
        ui.click("acme · ENG-1-edges · open").unwrap();
    });
    assert!(
        matches!(&msgs[..], [Msg::Model(M::Chip { repo, branch })] if *repo == s.repo.id && branch == "ENG-1-edges")
    );
    let out = press(&mut v, msgs);
    assert!(
        matches!(&out[..], [Msg::Jump { repo, branch }] if *repo == s.repo.id && branch == "ENG-1-edges")
    );
    assert!(drain(v.update(out[0].clone())).is_empty(), "the app's");
}

#[test]
fn the_detail_pane_shows_the_task_and_presses_go_to_the_model() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let msgs = messages(&v, |ui| {
        ui.click("Calendar").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Select(id))] if *id == s.late.id));
    press(&mut v, msgs);
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        for text in [
            "Stage",
            "Purpose",
            "Tags",
            "Notes",
            "no notes yet",
            "Blocked by",
            "Workstreams",
            "New workstream in repo…",
        ] {
            assert!(ui.find(text).is_ok(), "{text} is not on screen");
        }
    }
    let msgs = messages(&v, |ui| {
        ui.click("doing").unwrap();
    });
    assert!(matches!(
        &msgs[..],
        [Msg::Model(M::SetStage {
            generation: 1,
            to: Stage::Doing
        })]
    ));
    let msgs = messages(&v, |ui| {
        ui.click("Board view").unwrap();
    });
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Model(M::Select(id)) if *id == s.p.id)),
        "a blocker is a link"
    );
    let _ = v.apply(M::Select(s.p.id));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("ENG-1").is_ok());
    assert!(ui.find("https://example.com/ENG-1").is_ok());
    assert!(ui.find("ui").is_ok());
    assert!(
        ui.find("rolls up from 1 open workstreams and subtasks")
            .is_ok()
    );
}

#[test]
fn typing_the_purpose_marks_it_unsaved_and_ctrl_s_saves() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Select(s.p.id));
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find(iced::widget::Id::new(model::PURPOSE_ID)).is_ok());
        assert!(
            ui.find("The tree").is_err(),
            "the purpose is drawn by the box only, never as a stray text"
        );
    }
    let msgs = messages(&v, |ui| {
        ui.click(iced::widget::Id::new(model::PURPOSE_ID)).unwrap();
        ui.typewrite("!");
    });
    assert!(msgs.iter().any(|m| matches!(m, Msg::Purpose(_))));
    let _ = press(&mut v, msgs);
    assert!(v.model.draft.as_ref().unwrap().dirty());
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find(crate::keymap::keys("unsaved · Ctrl+S")).is_ok());
    let ctrl_s = KeyPress {
        key: keyboard::Key::Character("s".into()),
        modified_key: keyboard::Key::Character("s".into()),
        physical_key: Physical::Code(Code::KeyS),
        modifiers: keyboard::Modifiers::COMMAND,
        text: None,
        status: text_editor::Status::Focused { is_hovered: false },
    };
    assert!(matches!(
        purpose_keys(ctrl_s.clone()),
        Some(Binding::Custom(Msg::Model(M::SavePurpose)))
    ));
    let plain = KeyPress {
        modifiers: keyboard::Modifiers::empty(),
        text: Some("s".into()),
        ..ctrl_s
    };
    assert!(matches!(purpose_keys(plain), Some(Binding::Insert('s'))));
    let count = format!("{} tasks", v.model.doc.get().unwrap().tasks.len());
    let msgs = messages(&v, |ui| {
        ui.click(count.as_str()).unwrap();
    });
    assert!(
        msgs.iter().any(|m| matches!(m, Msg::Model(M::Blur))),
        "a press elsewhere"
    );
}

#[test]
fn the_header_prompt_and_notice_answer_presses() {
    let (_s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::Plus).as_str()).unwrap();
    });
    assert!(matches!(
        &msgs[..],
        [Msg::Model(M::Action(BoardAction::NewTask))]
    ));
    press(&mut v, msgs);
    let msgs = messages(&v, |ui| {
        ui.click("Title of the new task").unwrap();
        ui.typewrite("x");
    });
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Model(M::PromptEdited(t)) if t == "x"))
    );
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::DownloadSimple).as_str()).unwrap();
    });
    assert!(matches!(
        &msgs[..],
        [Msg::Model(M::Action(BoardAction::Pull))]
    ));
    let _ = v.apply(M::Action(BoardAction::StartSession));
    {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        assert!(ui.find(ph(Ui::Info).as_str()).is_ok(), "not an error");
        assert!(ui.find(ph(Ui::Warning).as_str()).is_err());
    }
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::X).as_str()).unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Dismiss)]));
}

#[test]
fn the_repo_menu_and_branch_form_are_drawn_and_pressed() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Select(s.late.id));
    assert!(v.menu_view(Look::DEFAULT).is_none());
    assert!(!v.takes_keys());
    let msgs = messages(&v, |ui| {
        ui.click("New workstream in repo…").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::OpenRepoMenu { .. })]));
    press(&mut v, msgs);
    assert!(v.takes_keys());
    let menu = v.menu_view(Look::DEFAULT).unwrap();
    let mut ui = crate::testing::simulator(menu);
    ui.click("acme").unwrap();
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Model(M::Menu(menu::Msg::Act(r))) if *r == s.repo.id))
    );
    press(&mut v, msgs);
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("branch in acme, from its default branch").is_ok());
    assert!(ui.find("local/calendar").is_ok());
    let msgs = messages(&v, |ui| {
        ui.click("Create").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::CreateBranch)]));
    let msgs = messages(&v, |ui| {
        ui.click("Cancel").unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::CancelBranch)]));
}

#[test]
fn jobs_run_in_the_pool_and_come_back_as_messages() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("m.db");
    let (pool, _rt) = pool();
    let mut v = BoardView::new(pool, Some(db));
    assert!(drain(v.on_bus(&Event::TaskChanged(TaskId::new()))).is_empty());
    let loaded = drain(v.open());
    assert!(matches!(
        &loaded[..],
        [Msg::Model(M::Loaded { generation: 1, .. })]
    ));
    press(&mut v, loaded);
    assert!(v.model.doc.get().unwrap().tasks.is_empty());
    let out = drain(v.perform(BoardAction::NewTask));
    assert!(out.is_empty(), "the focus is an operation");
    let _ = v.apply(M::PromptEdited("First".into()));
    let created = drain(v.apply(M::PromptSubmit));
    assert!(matches!(
        &created[..],
        [Msg::Model(M::TaskCreated { result: Ok(_), .. })]
    ));
    let reload = press(&mut v, created);
    press(&mut v, reload);
    let id = v.model.selected.unwrap();
    assert_eq!(v.model.selected_doc().unwrap().task.title, "First");
    let _ = v.apply(M::PurposeEdited("why".into()));
    let saved = drain(v.apply(M::SavePurpose));
    assert!(matches!(
        &saved[..],
        [Msg::Model(M::PurposeSaved { result: Ok(()), .. })]
    ));
    let reread = press(&mut v, saved);
    press(&mut v, reread);
    let staged = drain(v.apply(M::SetStage {
        generation: 1,
        to: Stage::Doing,
    }));
    assert!(staged.is_empty(), "drawn from an old read");
    let g = v.model.doc.generation();
    let staged = drain(v.apply(M::SetStage {
        generation: g,
        to: Stage::Doing,
    }));
    assert!(matches!(
        &staged[..],
        [Msg::Model(M::StageWritten { result: Ok(_), .. })]
    ));
    let reread = press(&mut v, staged);
    assert!(matches!(&reread[..], [Msg::Model(M::Loaded { .. })]));
    let bus = drain(v.on_bus(&Event::TaskChanged(id)));
    assert!(matches!(&bus[..], [Msg::Model(M::Loaded { .. })]));
    press(&mut v, bus);
    let t = v.model.selected_doc().unwrap().task.clone();
    assert_eq!((t.purpose.as_str(), t.stage), ("why", Stage::Doing));
    let pulled = drain(v.apply(M::Action(BoardAction::Pull)));
    assert!(matches!(&pulled[..], [Msg::Model(M::Pulled(Err(e)))] if e == NO_KEY));
    let mut linear = t;
    linear.source = TaskSource::Linear {
        identifier: "ENG-9".into(),
        url: "https://example.com/ENG-9".into(),
    };
    let pushed = drain(v.apply(M::StageWritten {
        task: id,
        stage: Stage::Doing,
        result: Ok(Box::new(linear)),
    }));
    assert!(pushed.iter().any(|m| matches!(
        m,
        Msg::Model(M::StagePushed { identifier, result: Err(e), .. }) if identifier == "ENG-9" && e == NO_KEY
    )));
    let ws = drain(v.apply(M::Toggle(id)));
    assert!(matches!(&ws[..], [Msg::Model(M::Folded { .. })]));
}

#[test]
fn a_workstream_without_git_settings_reports_the_failure() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("m.db");
    let (pool, _rt) = pool();
    let mut v = BoardView::new(pool, Some(db)).with_git_path(crate::testing::git_search());
    let opened = drain(v.open());
    press(&mut v, opened);
    let created = drain(v.effect(Effect::CreateWorkstream {
        task: TaskId::new(),
        repo: RepoId::new(),
        name: "x".into(),
    }));
    assert!(matches!(
        &created[..],
        [Msg::Model(M::WorkstreamCreated { result: Err(e), .. })] if e == "the task is gone"
    ));
}

#[test]
fn tones_and_words_cover_the_ladder_and_requests() {
    let words: Vec<&str> = STAGES.iter().map(|s| stage_word(*s)).collect();
    assert_eq!(
        words,
        ["todo", "doing", "review", "merged", "deployed", "verified"]
    );
    assert_eq!(stage_tone(Look::DEFAULT, Stage::Review), theme::MODIFIED);
    assert_eq!(stage_tone(Look::DEFAULT, Stage::Merged), theme::ADDED);
    assert_eq!(stage_tone(Look::DEFAULT, Stage::Deployed), theme::ACCENT);
    assert_eq!(
        mr_look(MergeRequestState::Closed),
        ("closed", theme::REMOVED)
    );
    assert_eq!(mr_look(MergeRequestState::Merged), ("merged", theme::TAG));
    assert_eq!(mr_look(MergeRequestState::Approved).0, "approved");
    assert_eq!(died::<()>().unwrap_err(), "the job died");
}

#[test]
fn rows_follow_the_look() {
    let (pool, _rt) = pool();
    let mut v = BoardView::new(pool, None);
    let big = Look {
        ui: 20.0,
        ..Look::DEFAULT
    };
    v.follow(big);
    assert!((v.list.row_height() - big.row_h()).abs() < f32::EPSILON);
    let _ = v.update(Msg::Scrolled(iced_test_viewport()));
}

fn iced_test_viewport() -> Port {
    let list = VirtualList::rows("t");
    let el = list.view(100, |ix| Look::DEFAULT.text(ix.to_string()).into(), Some);
    crate::testing::scroll(el, iced::Size::new(200.0, 100.0), Point::new(50.0, 50.0))
        .into_iter()
        .flatten()
        .next()
        .unwrap()
}

#[test]
fn the_drawn_board_runs_its_styles_and_edge_cells() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Toggle(s.p.id));
    let laid = layout(v.model.doc.get().unwrap(), &v.model.expanded);
    assert!(!laid.edges.is_empty());
    let _ = v.apply(M::Folded {
        generation: 1,
        seq: 1,
        layout: Arc::new(laid),
    });
    let _ = v.apply(M::Select(s.p.id));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
}

#[test]
fn a_subtask_prompt_names_its_parent_and_a_gone_blocker_says_so() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Select(s.p.id));
    let _ = v.apply(M::Action(BoardAction::NewSubtask));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Title of the subtask of Board view").is_ok());
    drop(ui);
    let mut lonely = task("Lonely", None);
    lonely.blocked_by = vec![TaskId::new()];
    let (mut v, _rt) = shown(build(vec![lonely.clone()], vec![], vec![]));
    let _ = v.apply(M::Select(lonely.id));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(ui.find("a task that is gone").is_ok());
}

#[test]
fn typing_a_branch_name_edits_the_form() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Select(s.late.id));
    let _ = v.apply(M::OpenRepoMenu { at: (0.0, 0.0) });
    let _ = v.apply(M::Menu(menu::Msg::Act(s.repo.id)));
    let msgs = messages(&v, |ui| {
        ui.click("local/calendar").unwrap();
        ui.typewrite("x");
    });
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Model(M::BranchEdited(t)) if t.ends_with('x')))
    );
    let m: Msg = M::Reload.into();
    assert!(matches!(m, Msg::Model(M::Reload)));
}

#[test]
fn the_toolbar_holds_the_count_and_four_tools_in_order_a_control_high() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let l = Look::DEFAULT;
    let tools = [
        Ui::Plus,
        Ui::TreeStructure,
        Ui::DownloadSimple,
        Ui::ArrowsClockwise,
    ];
    {
        let mut ui = crate::testing::simulator(v.view(l));
        let count = ui.find("3 tasks").unwrap().bounds();
        let inset = crate::kit::block::inset(l);
        assert!((count.x - inset - PAD).abs() < 0.5, "8 px in: {count:?}");
        assert!(count.height < l.ui * 1.4, "meta size: {count:?}");
        let mut last = count.x + count.width;
        for t in tools {
            let g = ui.find(ph(t).as_str()).unwrap().bounds();
            assert!(g.x >= last, "{t:?} after the one before it");
            assert!(g.y + g.height <= inset + l.ctrl(), "{t:?} inside the bar");
            assert!((g.height - l.icon()).abs() < 0.5, "{t:?} 16 px");
            last = g.x + g.width;
        }
        for word in ["New task", "Pull from Linear", "Refresh"] {
            assert!(ui.find(word).is_err(), "{word} is a tooltip, not drawn");
        }
    }
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::TreeStructure).as_str()).unwrap();
    });
    assert!(
        !msgs.iter().any(|m| matches!(m, Msg::Model(M::Action(_)))),
        "no subtask without a selection: {msgs:?}"
    );
    let _ = v.apply(M::Select(s.p.id));
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::TreeStructure).as_str()).unwrap();
    });
    assert!(matches!(
        &msgs[..],
        [Msg::Model(M::Action(BoardAction::NewSubtask))]
    ));
    let msgs = messages(&v, |ui| {
        ui.click(ph(Ui::ArrowsClockwise).as_str()).unwrap();
    });
    assert!(matches!(&msgs[..], [Msg::Model(M::Reload)]));
}

#[test]
fn the_prompt_is_a_kit_input_a_control_high_with_its_hint_beside_it() {
    let (_s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Action(BoardAction::NewTask));
    let l = Look::DEFAULT;
    let el: Element<'_, Msg> = v.view(l);
    let mut ui = crate::testing::simulator(el);
    let field = ui
        .find(iced::widget::Id::new(model::PROMPT_ID))
        .unwrap()
        .bounds();
    assert!((field.height - l.ctrl()).abs() < 0.5, "{field:?}");
    let hint = ui.find("Enter creates · Esc cancels").unwrap().bounds();
    assert!(hint.x >= field.x + field.width, "beside: {hint:?}");
    assert!(hint.height < l.ui * 1.4, "meta size: {hint:?}");
    let narrow = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(300.0, 400.0),
        v.view(l),
    );
    let mut narrow = narrow;
    assert!(
        narrow.find("Enter creates · Esc cancels").is_err(),
        "the hint goes first when narrow"
    );
}

#[test]
fn a_refused_stage_is_drawn_but_sends_nothing_and_says_why() {
    let (s, doc) = seeded();
    let root = doc.task(&s.p.id).unwrap().clone();
    let late = doc.task(&s.late.id).unwrap().clone();
    assert_eq!(model::refusal(&late, Stage::Todo), None, "its own stage");
    assert_eq!(model::refusal(&late, Stage::Doing), None);
    assert!(model::refusal(&late, Stage::Merged).is_some(), "not merged");
    assert_eq!(
        model::refusal(&root, Stage::Todo).as_deref(),
        Some("the stage rolls up from 1 open workstreams and subtasks")
    );
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Select(s.late.id));
    let msgs = messages(&v, |ui| {
        ui.click("merged").unwrap();
    });
    assert!(
        msgs.iter()
            .all(|m| !matches!(m, Msg::Model(M::SetStage { .. })))
    );
    let _ = v.apply(M::Select(s.p.id));
    assert_eq!(root.stage, Stage::Review, "rolled up from the kid");
    let msgs = messages(&v, |ui| {
        ui.click("doing").unwrap();
    });
    assert!(
        msgs.iter()
            .all(|m| !matches!(m, Msg::Model(M::SetStage { .. }))),
        "a rollup refuses every move: {msgs:?}"
    );
}

#[test]
fn the_page_stacks_the_detail_under_the_tree_when_narrow() {
    for l in [
        Look::DEFAULT,
        Look {
            ui: 16.0,
            mono: 17.0,
            ..Look::DEFAULT
        },
    ] {
        let side = detail_w(l);
        assert!((side - l.row_h() * DETAIL_ROWS).abs() < f32::EPSILON);
        assert!(stacked(l, side * 2.0), "{l:?}");
        assert!(!stacked(l, l.row_h() * NARROW_ROWS), "{l:?}");
    }
    assert!(
        detail_w(Look::DEFAULT)
            < detail_w(Look {
                ui: 16.0,
                ..Look::DEFAULT
            })
    );
}

#[test]
fn a_row_shows_its_chips_while_they_fit_and_else_their_count() {
    crate::testing::load_fonts();
    let l = Look::DEFAULT;
    let chips = vec!["acme · ENG-1-edges · open".to_owned()];
    let parts = |name: &'static str, selected: bool| Parts {
        lead: lead_width(l, 1, Stage::Review),
        name,
        source: 40.0,
        chips: &chips,
        selected,
    };
    let (trail, room) = fit(l, 600.0, &parts("Edges", false));
    assert_eq!(trail, Trail::Chips);
    assert!(room >= ui_width("Edges", l.ui), "{room}");
    let long = "A task whose title runs well past what a narrow tree shows";
    let (trail, room) = fit(l, 400.0, &parts(long, false));
    assert_eq!(trail, Trail::Count, "the name would be cut");
    assert!(room < ui_width(long, l.ui));
    let (trail, _) = fit(l, 600.0, &parts(long, true));
    assert_eq!(trail, Trail::Chips, "selected, the name keeps four rows");
    let (trail, _) = fit(l, 250.0, &parts(long, true));
    assert_eq!(trail, Trail::Count, "too narrow even when selected");
    let none = Parts {
        chips: &[],
        ..parts(long, false)
    };
    let (trail, room) = fit(l, 300.0, &none);
    assert_eq!(trail, Trail::Nothing);
    let expected = 300.0 - none.lead - widgets::GAP - none.source;
    assert!((room - expected).abs() < f32::EPSILON);
    assert!(fit(l, 0.0, &none).1.abs() < f32::EPSILON, "never negative");
    assert!(lead_width(l, 2, Stage::Todo) > lead_width(l, 1, Stage::Todo));
    assert!(content_room(10.0).abs() < f32::EPSILON);
}

#[test]
fn a_narrow_tree_cuts_a_long_name_and_counts_its_workstreams() {
    crate::testing::load_fonts();
    let long = "A task whose title runs well past what a narrow tree shows";
    let (s, doc) = seeded_titled(long);
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Toggle(s.p.id));
    let laid = layout(v.model.doc.get().unwrap(), &v.model.expanded);
    let _ = v.apply(M::Folded {
        generation: 1,
        seq: 1,
        layout: Arc::new(laid),
    });
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(420.0, 600.0),
        v.view(Look::DEFAULT),
    );
    assert!(ui.find(long).is_err(), "cut");
    assert!(ui.find("acme · ENG-1-edges · open").is_err(), "no chip");
    assert!(ui.find("1").is_ok(), "the count tag");
    assert!(ui.find(ph(Ui::GitBranch).as_str()).is_ok(), "its glyph");
}

#[test]
fn source_and_chip_labels_name_what_they_show() {
    let (s, doc) = seeded();
    assert_eq!(source_label(&s.p.source), "ENG-1");
    assert_eq!(source_label(&TaskSource::Local), "local");
    let kid = doc.task(&s.kid.id).unwrap();
    assert_eq!(chip_label(&kid.chips[0]), "acme · ENG-1-edges · open");
    let mut bare = kid.chips[0].clone();
    bare.workstream.merge_request = None;
    assert_eq!(chip_label(&bare), "acme · ENG-1-edges · no MR");
    assert!(widgets::source_width(Look::DEFAULT, &s.p.source) > 0.0);
}

#[test]
fn verified_is_a_strong_tag_and_gutter_ids_name_their_row() {
    crate::testing::load_fonts();
    let l = Look::DEFAULT;
    let merged = stage_tag_width(l, Stage::Merged);
    let verified = stage_tag_width(l, Stage::Verified);
    let plain = crate::kit::chip::tag_width(l, "verified", false);
    assert!(verified > plain, "600 is wider: {verified} vs {plain}");
    assert!((merged - crate::kit::chip::tag_width(l, "merged", false)).abs() < f32::EPSILON);
    assert_ne!(gutter_id(1), gutter_id(2));
    assert_eq!(
        gutter_id(3),
        iced::widget::Id::from("board-gutter-3".to_owned())
    );
}

#[test]
fn a_selected_subtask_lists_its_workstream_and_a_press_jumps_and_the_guide_is_strong() {
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Toggle(s.p.id));
    let laid = layout(v.model.doc.get().unwrap(), &v.model.expanded);
    let _ = v.apply(M::Folded {
        generation: 1,
        seq: 1,
        layout: Arc::new(laid),
    });
    let _ = v.apply(M::Select(s.kid.id));
    let msgs = messages(&v, |ui| {
        ui.click("acme · ENG-1-edges").unwrap();
    });
    assert!(
        matches!(&msgs[..], [Msg::Model(M::Chip { repo, branch })] if *repo == s.repo.id && branch == "ENG-1-edges"),
        "{msgs:?}"
    );
}

fn merged_board() -> (
    BoardView,
    tokio::runtime::Runtime,
    RepoId,
    mono_core::domain::WorkstreamId,
) {
    let r = repo();
    let t = task("Deploy", None);
    let w = Workstream {
        id: mono_core::domain::WorkstreamId::new(),
        task: t.id,
        repo: r.id,
        branch: "ENG-1-deploy".into(),
        merge_request: Some(MergeRequest {
            url: "https://example.com/mr/1".into(),
            number: 1,
            state: MergeRequestState::Merged,
        }),
        stage: Stage::Review,
    };
    let (rid, wid, tid) = (r.id, w.id, t.id);
    let (mut v, rt) = shown(build(vec![t], vec![w], vec![r]));
    let _ = v.apply(M::Select(tid));
    (v, rt, rid, wid)
}

#[test]
fn a_merged_workstream_offers_make_a_skill_and_the_draft_opens_the_skills_page() {
    let (mut v, _rt, repo, ws) = merged_board();
    let doc = v.model.doc.get().unwrap().clone();
    let chip = &doc.tasks.values().next().unwrap().chips[0];
    assert!(chip.merged(), "merged by its request");
    let msgs = messages(&v, |ui| {
        ui.click("Make a skill…").unwrap();
    });
    assert!(
        matches!(&msgs[..], [Msg::Model(M::MakeSkill { generation: 1, workstream })] if *workstream == ws)
    );
    let fx = v.model.update(M::MakeSkill {
        generation: 1,
        workstream: ws,
    });
    assert!(matches!(&fx[..], [model::Effect::MakeSkill(w)] if *w == ws));
    assert!(v.model.making);
    let twice = v.model.update(M::MakeSkill {
        generation: 1,
        workstream: ws,
    });
    assert!(twice.is_empty(), "one draft at a time");
    let skill = mono_core::domain::SkillId::new();
    let out = drain(v.apply(M::SkillMade(Ok((repo, skill)))));
    assert!(
        matches!(&out[..], [Msg::SkillMade { repo: r, skill: k }] if *r == repo && *k == skill)
    );
    assert!(!v.model.making);
    assert_eq!(v.model.notice.as_ref().unwrap().text, "skill draft made");
    assert!(drain(v.update(out[0].clone())).is_empty(), "the app's");
    let _ = v.apply(M::SkillMade(Err(
        "the branch is gone; nothing to read".into()
    )));
    assert_eq!(
        v.model.notice.as_ref().unwrap().text,
        "no skill: the branch is gone; nothing to read"
    );
}

#[test]
fn make_a_skill_on_an_older_tree_or_an_unmerged_workstream_reads_again() {
    let (mut v, _rt, _, ws) = merged_board();
    let _ = v.model.update(M::Reload);
    let fx = v.model.update(M::MakeSkill {
        generation: 1,
        workstream: ws,
    });
    assert!(matches!(&fx[..], [model::Effect::Load { .. }]));
    assert_eq!(v.model.notice.as_ref().unwrap().text, model::STALE);
    let (s, doc) = seeded();
    let (mut v, _rt) = shown(doc);
    let _ = v.apply(M::Select(s.kid.id));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    assert!(
        ui.find("Make a skill…").is_err(),
        "an open request offers none"
    );
    drop(ui);
    let open = v.model.doc.get().unwrap().task(&s.kid.id).unwrap().chips[0]
        .workstream
        .id;
    let fx = v.model.update(M::MakeSkill {
        generation: 1,
        workstream: open,
    });
    assert!(!v.model.making && matches!(&fx[..], [model::Effect::Load { .. }]));
}

fn key_press(
    key: iced::keyboard::Key,
    physical: iced::keyboard::key::Code,
    focused: bool,
) -> iced::widget::text_editor::KeyPress {
    use iced::keyboard::{Modifiers, key::Physical};
    use iced::widget::text_editor::{KeyPress, Status};
    KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(physical),
        modifiers: Modifiers::COMMAND,
        text: None,
        status: if focused {
            Status::Focused { is_hovered: false }
        } else {
            Status::Active
        },
    }
}

#[test]
fn the_purpose_box_saves_on_ctrl_s_only_while_focused() {
    use iced::keyboard::{Key, key::Code};
    let s = || Key::Character("s".into());
    assert!(purpose_keys(key_press(s(), Code::KeyS, false)).is_none());
    assert!(matches!(
        purpose_keys(key_press(s(), Code::KeyS, true)),
        Some(Binding::Custom(_))
    ));
}
