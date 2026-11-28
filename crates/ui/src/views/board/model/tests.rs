use std::collections::HashSet;

use mono_core::domain::{MergeRequest, MergeRequestState, Repo, Task, Workstream};

use super::doc::tests::{repo, task, ws};
use super::*;

fn kinds(fx: &[Effect]) -> Vec<&'static str> {
    fx.iter()
        .map(|e| match e {
            Effect::Load { .. } => "load",
            Effect::Fold { .. } => "fold",
            Effect::SavePurpose { .. } => "save",
            Effect::WriteStage { .. } => "stage",
            Effect::PushStage { .. } => "push",
            Effect::CreateTask { .. } => "task",
            Effect::CreateWorkstream { .. } => "workstream",
            Effect::Pull => "pull",
            Effect::Jump { .. } => "jump",
            Effect::MakeSkill(_) => "make skill",
            Effect::ShowSkill { .. } => "show skill",
            Effect::Focus(_) => "focus",
        })
        .collect()
}

fn started() -> BoardModel {
    let mut m = BoardModel::default();
    assert_eq!(kinds(&m.start()), ["load"]);
    m
}

fn feed(m: &mut BoardModel, doc: BoardDoc) -> Vec<Effect> {
    let (generation, seq) = (m.latest(), m.seq);
    let laid = layout(&doc, &m.expanded);
    m.update(Msg::Loaded {
        generation,
        seq,
        result: Ok((Arc::new(doc), Arc::new(laid))),
    })
}

fn board(tasks: &[&Task], wss: Vec<Workstream>, repos: &[&Repo]) -> BoardDoc {
    build(
        tasks.iter().map(|t| (*t).clone()).collect(),
        wss,
        repos.iter().map(|r| (*r).clone()).collect(),
    )
}

fn showing(t: &Task) -> BoardModel {
    let mut m = started();
    feed(&mut m, board(&[t], vec![], &[]));
    m.update(Msg::Select(t.id));
    m
}

fn notice(m: &BoardModel) -> String {
    m.notice
        .as_ref()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

#[test]
fn the_first_read_is_asked_once_and_a_reload_is_newer() {
    let mut m = started();
    assert!(m.started());
    assert!(m.start().is_empty());
    let fx = m.update(Msg::Reload);
    assert!(matches!(fx[..], [Effect::Load { generation: 2, .. }]));
    assert_eq!(m.latest(), 2);
}

#[test]
fn an_older_read_is_drawn_until_a_newer_one_but_never_acted_on() {
    let t = task("t", None);
    let mut m = started();
    m.update(Msg::Reload);
    let laid = Arc::new(Layout::default());
    let doc = Arc::new(board(&[&t], vec![], &[]));
    m.update(Msg::Loaded {
        generation: 1,
        seq: 0,
        result: Ok((doc.clone(), laid.clone())),
    });
    assert!(m.doc.get().is_some(), "drawn");
    assert!(m.live().is_none(), "not the latest");
    m.update(Msg::Select(t.id));
    assert!(!m.available(BoardAction::NewSubtask));
    feed(&mut m, board(&[], vec![], &[]));
    m.update(Msg::Loaded {
        generation: 1,
        seq: 0,
        result: Ok((doc, laid)),
    });
    assert!(m.doc.get().unwrap().tasks.is_empty(), "the newer stays");
    assert!(m.selected.is_none(), "gone from the latest");
}

#[test]
fn a_failed_read_says_so() {
    let mut m = started();
    assert!(
        m.update(Msg::Loaded {
            generation: 1,
            seq: 0,
            result: Err("locked".into()),
        })
        .is_empty()
    );
    assert_eq!(notice(&m), "board not read: locked");
    assert!(m.notice.as_ref().unwrap().error);
}

#[test]
fn a_read_laid_out_under_an_old_fold_is_laid_out_again() {
    let p = task("p", None);
    let k = task("k", Some(p.id));
    let mut m = started();
    m.update(Msg::Toggle(p.id));
    let doc = board(&[&p, &k], vec![], &[]);
    let fx = m.update(Msg::Loaded {
        generation: 1,
        seq: 0,
        result: Ok((Arc::new(doc), Arc::new(Layout::default()))),
    });
    assert!(matches!(
        fx[..],
        [Effect::Fold {
            generation: 1,
            seq: 1,
            ..
        }]
    ));
    assert!(m.layout.get().is_none());
}

#[test]
fn a_fold_applies_only_to_its_doc_and_its_toggle() {
    let p = task("p", None);
    let k = task("k", Some(p.id));
    let mut m = started();
    feed(&mut m, board(&[&p, &k], vec![], &[]));
    let fx = m.update(Msg::Toggle(p.id));
    let Effect::Fold {
        generation,
        seq,
        doc,
        expanded,
    } = &fx[0]
    else {
        panic!("{:?}", kinds(&fx));
    };
    assert_eq!((*generation, *seq), (1, 1));
    let laid = Arc::new(layout(doc, expanded));
    m.update(Msg::Folded {
        generation: 1,
        seq: 0,
        layout: laid.clone(),
    });
    assert_eq!(m.layout.get().unwrap().rows.len(), 1, "old toggle dropped");
    m.update(Msg::Folded {
        generation: 0,
        seq: 1,
        layout: laid.clone(),
    });
    assert_eq!(m.layout.get().unwrap().rows.len(), 1, "old doc dropped");
    m.update(Msg::Folded {
        generation: 1,
        seq: 1,
        layout: laid,
    });
    assert_eq!(m.layout.get().unwrap().rows.len(), 2);
}

#[test]
fn a_toggle_before_any_read_only_changes_the_fold() {
    let mut m = started();
    let id = TaskId::new();
    assert!(m.update(Msg::Toggle(id)).is_empty());
    assert!(m.expanded.contains(&id));
}

#[test]
fn selecting_shows_the_purpose_and_another_press_saves_the_edit() {
    let mut a = task("a", None);
    a.purpose = "why a".into();
    let b = task("b", None);
    let mut m = started();
    feed(&mut m, board(&[&a, &b], vec![], &[]));
    let before = m.draft_epoch();
    assert!(m.update(Msg::Select(a.id)).is_empty());
    assert_eq!(m.draft.as_ref().unwrap().text, "why a");
    assert!(m.draft_epoch() > before);
    m.update(Msg::PurposeEdited("why not".into()));
    assert!(m.draft.as_ref().unwrap().dirty());
    let fx = m.update(Msg::Select(b.id));
    assert!(
        matches!(&fx[..], [Effect::SavePurpose { task, text }] if *task == a.id && text == "why not")
    );
    assert_eq!(m.draft.as_ref().unwrap().task, b.id);
    assert_eq!(m.selected_doc().unwrap().task.id, b.id);
}

#[test]
fn one_purpose_write_is_in_flight_and_the_newest_text_follows() {
    let t = task("t", None);
    let mut m = showing(&t);
    assert!(m.update(Msg::SavePurpose).is_empty(), "clean");
    m.update(Msg::PurposeEdited("one".into()));
    assert_eq!(kinds(&m.update(Msg::SavePurpose)), ["save"]);
    assert!(m.update(Msg::Blur).is_empty(), "same text in flight");
    m.update(Msg::PurposeEdited("two".into()));
    assert!(m.update(Msg::Blur).is_empty(), "queued behind the write");
    let fx = m.update(Msg::PurposeSaved {
        task: t.id,
        text: "one".into(),
        result: Ok(()),
    });
    assert!(matches!(&fx[0], Effect::SavePurpose { text, .. } if text == "two"));
    assert_eq!(kinds(&fx), ["save", "load"]);
    assert!(m.draft.as_ref().unwrap().dirty(), "two is not stored yet");
    let fx = m.update(Msg::PurposeSaved {
        task: t.id,
        text: "two".into(),
        result: Ok(()),
    });
    assert_eq!(kinds(&fx), ["load"]);
    assert!(!m.draft.as_ref().unwrap().dirty());
}

#[test]
fn a_failed_purpose_write_says_so_and_keeps_the_text() {
    let t = task("t", None);
    let mut m = showing(&t);
    m.update(Msg::PurposeEdited("text".into()));
    m.update(Msg::SavePurpose);
    let fx = m.update(Msg::PurposeSaved {
        task: t.id,
        text: "text".into(),
        result: Err("the task is gone".into()),
    });
    assert!(fx.is_empty());
    assert_eq!(notice(&m), "purpose not saved: the task is gone");
    assert!(m.draft.as_ref().unwrap().dirty());
    assert_eq!(kinds(&m.update(Msg::SavePurpose)), ["save"], "can retry");
}

#[test]
fn a_clean_draft_follows_the_store_and_a_dirty_one_does_not() {
    let mut t = task("t", None);
    let mut m = showing(&t);
    t.purpose = "from Linear".into();
    m.update(Msg::Reload);
    let epoch = m.draft_epoch();
    feed(&mut m, board(&[&t], vec![], &[]));
    assert_eq!(m.draft.as_ref().unwrap().text, "from Linear");
    assert!(m.draft_epoch() > epoch);
    m.update(Msg::PurposeEdited("mine".into()));
    t.purpose = "theirs".into();
    m.update(Msg::Reload);
    feed(&mut m, board(&[&t], vec![], &[]));
    assert_eq!(m.draft.as_ref().unwrap().text, "mine");
}

#[test]
fn a_selected_task_that_left_the_store_is_dropped_after_its_draft_is_saved() {
    let t = task("t", None);
    let mut m = showing(&t);
    m.update(Msg::PurposeEdited("late".into()));
    m.update(Msg::Reload);
    let fx = feed(&mut m, board(&[], vec![], &[]));
    assert_eq!(kinds(&fx), ["save"]);
    assert!(m.selected.is_none() && m.draft.is_none());
}

#[test]
fn a_stage_move_follows_the_ladder_rules() {
    let t = task("t", None);
    let mut m = showing(&t);
    let g = m.doc.generation();
    let fx = m.update(Msg::SetStage {
        generation: g,
        to: Stage::Doing,
    });
    assert!(matches!(&fx[..], [Effect::WriteStage { task, stage: Stage::Doing }] if *task == t.id));
    assert!(m.refusal.is_none());
    assert!(
        m.update(Msg::SetStage {
            generation: g,
            to: Stage::Review,
        })
        .is_empty(),
        "one write per task"
    );
    let fx = m.update(Msg::SetStage {
        generation: g,
        to: Stage::Merged,
    });
    assert!(fx.is_empty());
    assert!(
        m.update(Msg::SetStage {
            generation: g,
            to: Stage::Todo,
        })
        .is_empty(),
        "already there"
    );
}

#[test]
fn a_refused_stage_move_says_why() {
    let mut t = task("t", None);
    t.stage = Stage::Review;
    let mut m = showing(&t);
    let g = m.doc.generation();
    m.update(Msg::SetStage {
        generation: g,
        to: Stage::Todo,
    });
    assert_eq!(
        m.refusal.as_deref(),
        Some("cannot move back from Review to Todo")
    );
    m.update(Msg::SetStage {
        generation: g,
        to: Stage::Merged,
    });
    assert_eq!(
        m.refusal.as_deref(),
        Some("merged needs a merge request in the merged state")
    );
    m.update(Msg::SetStage {
        generation: g + 1,
        to: Stage::Doing,
    });
    assert_eq!(m.refusal.as_deref(), Some(STALE));
    m.update(Msg::Reload);
    m.update(Msg::SetStage {
        generation: g,
        to: Stage::Doing,
    });
    assert_eq!(m.refusal.as_deref(), Some(STALE), "a read is in flight");
}

#[test]
fn a_rolled_up_stage_is_not_moved_by_hand() {
    let r = repo("acme");
    let t = task("t", None);
    let mut m = started();
    feed(
        &mut m,
        board(&[&t], vec![ws(t.id, r.id, "b", Stage::Doing)], &[&r]),
    );
    m.update(Msg::Select(t.id));
    let fx = m.update(Msg::SetStage {
        generation: 1,
        to: Stage::Review,
    });
    assert!(fx.is_empty());
    assert_eq!(
        m.refusal.as_deref(),
        Some("the stage rolls up from 1 open workstreams and subtasks")
    );
    assert!(
        BoardModel::default()
            .update(Msg::SetStage {
                generation: 0,
                to: Stage::Doing,
            })
            .is_empty(),
        "nothing selected"
    );
}

#[test]
fn only_a_closed_request_leaves_the_stage_to_the_hand() {
    let r = repo("acme");
    let mut t = task("t", None);
    t.stage = Stage::Review;
    let request = |state| {
        Some(MergeRequest {
            url: "https://example.com/mr/2".into(),
            number: 2,
            state,
        })
    };
    let mut w = ws(t.id, r.id, "b", Stage::Merged);
    w.merge_request = request(MergeRequestState::Merged);
    let mut m = started();
    feed(&mut m, board(&[&t], vec![w.clone()], &[&r]));
    m.update(Msg::Select(t.id));
    assert_eq!(m.selected_doc().unwrap().stage, Stage::Merged, "rolled up");
    w.merge_request = request(MergeRequestState::Closed);
    m.update(Msg::Reload);
    feed(&mut m, board(&[&t], vec![w], &[&r]));
    let fx = m.update(Msg::SetStage {
        generation: 2,
        to: Stage::Merged,
    });
    assert!(fx.is_empty());
    assert_eq!(
        m.refusal.as_deref(),
        Some("merged needs a merge request in the merged state")
    );
}

#[test]
fn a_written_stage_reloads_and_a_linear_task_is_pushed() {
    let mut t = task("t", None);
    let mut m = showing(&t);
    m.staging.push(t.id);
    let fx = m.update(Msg::StageWritten {
        task: t.id,
        stage: Stage::Doing,
        result: Ok(Box::new(t.clone())),
    });
    assert_eq!(kinds(&fx), ["load"]);
    assert!(m.staging.is_empty());
    t.source = TaskSource::Linear {
        identifier: "ENG-1".into(),
        url: "https://example.com/ENG-1".into(),
    };
    let fx = m.update(Msg::StageWritten {
        task: t.id,
        stage: Stage::Doing,
        result: Ok(Box::new(t.clone())),
    });
    assert_eq!(kinds(&fx), ["load", "push"]);
    let fx = m.update(Msg::StageWritten {
        task: t.id,
        stage: Stage::Doing,
        result: Err("locked".into()),
    });
    assert_eq!(kinds(&fx), ["load"]);
    assert_eq!(notice(&m), "stage not saved: locked");
}

#[test]
fn a_failed_push_is_a_notice_and_the_local_stage_stays() {
    let mut m = started();
    m.update(Msg::StagePushed {
        identifier: "ENG-1".into(),
        stage: Stage::Review,
        result: Err("linear rejected the api key".into()),
    });
    let n = m.notice.clone().unwrap();
    assert!(n.error);
    assert!(n.text.contains("ENG-1") && n.text.contains("the local stage stays"));
    m.update(Msg::StagePushed {
        identifier: "ENG-1".into(),
        stage: Stage::Review,
        result: Ok(()),
    });
    assert_eq!(notice(&m), "ENG-1 is review in Linear");
}

#[test]
fn the_repo_menu_needs_a_live_selection_and_lists_the_repositories() {
    let r = repo("acme");
    let t = task("t", None);
    let mut m = started();
    m.update(Msg::OpenRepoMenu { at: (1.0, 2.0) });
    assert!(m.menu.is_none());
    assert_eq!(notice(&m), STALE);
    feed(&mut m, board(&[&t], vec![], &[&r]));
    m.update(Msg::Select(t.id));
    m.update(Msg::OpenRepoMenu { at: (1.0, 2.0) });
    assert_eq!(m.menu.as_ref().unwrap().at, (1.0, 2.0));
    assert_eq!(m.menu_items(), vec![Item::act("acme", r.id)]);
    let none = BoardModel::default().menu_items();
    assert!(matches!(&none[..], [Item::Act { enabled: false, .. }]));
}

#[test]
fn picking_a_repository_proposes_the_branch_name() {
    let r = repo("acme");
    let t = task("Board view", None);
    let mut m = started();
    feed(&mut m, board(&[&t], vec![], &[&r]));
    m.update(Msg::Select(t.id));
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Menu(menu::Msg::Hover(vec![0])));
    assert_eq!(m.menu.as_ref().unwrap().nav.path(), [0]);
    m.update(Msg::Menu(menu::Msg::Open(vec![0])));
    let fx = m.update(Msg::Menu(menu::Msg::Act(r.id)));
    assert!(matches!(fx[..], [Effect::Focus(BRANCH_ID)]));
    assert!(m.menu.is_none());
    let f = m.branch.clone().unwrap();
    assert_eq!((f.task, f.repo), (t.id, r.id));
    assert_eq!(f.name, "local/board-view");
    assert_eq!(f.repo_name, "acme");
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Menu(menu::Msg::Dismiss));
    assert!(m.menu.is_none());
    assert!(m.update(Msg::Menu(menu::Msg::Dismiss)).is_empty());
}

#[test]
fn the_repo_menu_answers_the_keyboard() {
    let r = repo("acme");
    let t = task("t", None);
    let mut m = started();
    feed(&mut m, board(&[&t], vec![], &[&r]));
    m.update(Msg::Select(t.id));
    assert!(m.update(Msg::MenuKey(MenuKey::Down)).is_empty(), "closed");
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::MenuKey(MenuKey::Down));
    let fx = m.update(Msg::MenuKey(MenuKey::Enter));
    assert_eq!(kinds(&fx), ["focus"]);
    assert!(m.branch.is_some());
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::MenuKey(MenuKey::Esc));
    assert!(m.menu.is_none());
}

#[test]
fn a_pick_on_a_changed_board_is_refused() {
    let r = repo("acme");
    let t = task("t", None);
    let mut m = started();
    feed(&mut m, board(&[&t], vec![], &[&r]));
    m.update(Msg::Select(t.id));
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Reload);
    m.update(Msg::Menu(menu::Msg::Act(r.id)));
    assert!(m.branch.is_none());
    assert_eq!(notice(&m), STALE);
    feed(&mut m, board(&[&t], vec![], &[&r]));
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Menu(menu::Msg::Act(RepoId::new())));
    assert!(m.branch.is_none(), "not a registered repository");
}

#[test]
fn the_branch_form_creates_once_with_the_edited_name() {
    let r = repo("acme");
    let t = task("t", None);
    let mut m = started();
    feed(&mut m, board(&[&t], vec![], &[&r]));
    m.update(Msg::Select(t.id));
    assert!(m.update(Msg::CreateBranch).is_empty(), "no form");
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Menu(menu::Msg::Act(r.id)));
    m.update(Msg::BranchEdited("  ".into()));
    assert!(m.update(Msg::CreateBranch).is_empty());
    assert_eq!(notice(&m), "the branch needs a name");
    m.update(Msg::BranchEdited(" feat/x ".into()));
    let fx = m.update(Msg::CreateBranch);
    assert!(
        matches!(&fx[..], [Effect::CreateWorkstream { task, repo, name }] if *task == t.id && *repo == r.id && name == "feat/x")
    );
    assert!(m.update(Msg::CreateBranch).is_empty(), "one at a time");
    let fx = m.update(Msg::WorkstreamCreated {
        task: t.id,
        result: Err("branch \"feat/x\" already exists".into()),
    });
    assert!(fx.is_empty());
    assert!(m.branch.is_some(), "kept for another try");
    assert!(notice(&m).starts_with("no workstream: "));
    m.update(Msg::CreateBranch);
    let fx = m.update(Msg::WorkstreamCreated {
        task: t.id,
        result: Ok("feat/x".into()),
    });
    assert_eq!(kinds(&fx), ["load"]);
    assert!(m.branch.is_none());
    assert_eq!(notice(&m), "branch feat/x created");
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Menu(menu::Msg::Act(r.id)));
    m.update(Msg::CancelBranch);
    assert!(m.branch.is_none());
    m.update(Msg::BranchEdited("ignored".into()));
    assert!(m.branch.is_none());
}

#[test]
fn creating_a_branch_on_a_changed_board_is_refused() {
    let r = repo("acme");
    let t = task("t", None);
    let mut m = started();
    feed(&mut m, board(&[&t], vec![], &[&r]));
    m.update(Msg::Select(t.id));
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Menu(menu::Msg::Act(r.id)));
    m.update(Msg::Reload);
    assert!(m.update(Msg::CreateBranch).is_empty());
    assert_eq!(notice(&m), STALE);
}

#[test]
fn a_chip_saves_the_draft_and_jumps() {
    let t = task("t", None);
    let mut m = showing(&t);
    m.update(Msg::PurposeEdited("x".into()));
    let repo = RepoId::new();
    let fx = m.update(Msg::Chip {
        repo,
        branch: "ENG-1-x".into(),
    });
    assert_eq!(kinds(&fx), ["save", "jump"]);
    assert!(
        matches!(&fx[1], Effect::Jump { repo: r, branch } if *r == repo && branch == "ENG-1-x")
    );
}

#[test]
fn palette_actions_prompt_pull_and_stub_sessions() {
    let t = task("t", None);
    let mut m = started();
    assert!(m.available(BoardAction::NewTask));
    assert!(!m.available(BoardAction::NewSubtask));
    m.update(Msg::Action(BoardAction::NewSubtask));
    assert_eq!(notice(&m), "select a task first");
    assert!(m.prompt.is_none());
    let fx = m.update(Msg::Action(BoardAction::NewTask));
    assert!(matches!(fx[..], [Effect::Focus(PROMPT_ID)]));
    assert_eq!(m.prompt.as_ref().unwrap().parent, None);
    feed(&mut m, board(&[&t], vec![], &[]));
    m.update(Msg::Select(t.id));
    assert!(m.available(BoardAction::NewSubtask));
    m.update(Msg::Action(BoardAction::NewSubtask));
    assert_eq!(m.prompt.as_ref().unwrap().parent, Some(t.id));
    m.update(Msg::Reload);
    m.update(Msg::Action(BoardAction::NewSubtask));
    assert_eq!(notice(&m), STALE);
    assert_eq!(kinds(&m.update(Msg::Action(BoardAction::Pull))), ["pull"]);
    assert!(m.pulling);
    assert!(m.update(Msg::Action(BoardAction::Pull)).is_empty());
    m.update(Msg::Action(BoardAction::StartSession));
    assert_eq!(notice(&m), SESSIONS_LATER);
}

#[test]
fn the_prompt_creates_a_task_with_its_title() {
    let mut m = started();
    m.update(Msg::PromptEdited("lost".into()));
    assert!(m.prompt.is_none());
    assert!(m.update(Msg::PromptSubmit).is_empty(), "no prompt");
    m.update(Msg::Action(BoardAction::NewTask));
    m.update(Msg::PromptEdited("   ".into()));
    assert!(m.update(Msg::PromptSubmit).is_empty());
    assert_eq!(notice(&m), "the task needs a title");
    m.update(Msg::PromptEdited(" Ship it ".into()));
    let fx = m.update(Msg::PromptSubmit);
    assert!(matches!(&fx[..], [Effect::CreateTask { parent: None, title }] if title == "Ship it"));
    assert!(m.prompt.is_none());
}

#[test]
fn a_created_task_is_selected_under_its_open_parent() {
    let p = task("p", None);
    let mut m = started();
    feed(&mut m, board(&[&p], vec![], &[]));
    let id = TaskId::new();
    let seq = m.seq;
    let fx = m.update(Msg::TaskCreated {
        parent: Some(p.id),
        result: Ok(id),
    });
    assert_eq!(kinds(&fx), ["load"]);
    assert!(matches!(fx[0], Effect::Load { seq: s, .. } if s == seq + 1));
    assert!(m.expanded.contains(&p.id));
    assert_eq!(m.selected, Some(id));
    m.update(Msg::TaskCreated {
        parent: Some(p.id),
        result: Ok(TaskId::new()),
    });
    assert!(m.expanded.contains(&p.id), "an open parent stays open");
    m.update(Msg::TaskCreated {
        parent: None,
        result: Err("locked".into()),
    });
    assert_eq!(notice(&m), "task not created: locked");
}

#[test]
fn a_pull_reports_and_reloads_or_says_why_not() {
    let mut m = started();
    m.update(Msg::Action(BoardAction::Pull));
    let fx = m.update(Msg::Pulled(Ok("Linear: 1 new".into())));
    assert_eq!(kinds(&fx), ["load"]);
    assert!(!m.pulling);
    assert_eq!(notice(&m), "Linear: 1 new");
    m.update(Msg::Action(BoardAction::Pull));
    assert!(
        m.update(Msg::Pulled(
            Err(mono_agents::linear::connect::NO_KEY.into())
        ))
        .is_empty()
    );
    assert_eq!(notice(&m), "set the Linear API token in Settings");
    assert!(m.notice.as_ref().unwrap().error);
}

#[test]
fn escape_closes_the_innermost_thing_then_the_notice() {
    let r = repo("acme");
    let t = task("t", None);
    let mut m = started();
    feed(&mut m, board(&[&t], vec![], &[&r]));
    m.update(Msg::Select(t.id));
    m.update(Msg::Action(BoardAction::NewTask));
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Menu(menu::Msg::Act(r.id)));
    m.update(Msg::OpenRepoMenu { at: (0.0, 0.0) });
    m.update(Msg::Action(BoardAction::StartSession));
    m.update(Msg::Escape);
    assert!(m.menu.is_none() && m.branch.is_some());
    m.update(Msg::Escape);
    assert!(m.branch.is_none() && m.prompt.is_some());
    m.update(Msg::Escape);
    assert!(m.prompt.is_none() && m.notice.is_some());
    m.update(Msg::Escape);
    assert!(m.notice.is_none());
    m.update(Msg::Action(BoardAction::StartSession));
    m.update(Msg::Dismiss);
    assert!(m.notice.is_none());
}

#[test]
fn palette_titles_are_distinct() {
    let titles: HashSet<_> = BoardAction::ALL.iter().map(|a| a.title()).collect();
    assert_eq!(titles.len(), BoardAction::ALL.len());
}

#[test]
fn an_older_read_after_a_saved_purpose_keeps_the_new_text() {
    let mut t = task("t", None);
    t.purpose = "old".into();
    let mut m = showing(&t);
    m.update(Msg::PurposeEdited("new".into()));
    m.update(Msg::SavePurpose);
    let fx = m.update(Msg::PurposeSaved {
        task: t.id,
        text: "new".into(),
        result: Ok(()),
    });
    assert_eq!(kinds(&fx), ["load"]);
    let stale = board(&[&t], vec![], &[]);
    let laid = layout(&stale, &m.expanded);
    m.update(Msg::Loaded {
        generation: m.latest() - 1,
        seq: m.seq,
        result: Ok((Arc::new(stale), Arc::new(laid))),
    });
    let d = m.draft.as_ref().unwrap();
    assert_eq!(d.text, "new");
    assert!(!d.dirty(), "an older read does not move the stored text");
}

#[test]
fn coming_back_during_a_write_shows_the_text_in_flight() {
    let a = task("a", None);
    let b = task("b", None);
    let mut m = started();
    feed(&mut m, board(&[&a, &b], vec![], &[]));
    m.update(Msg::Select(a.id));
    m.update(Msg::PurposeEdited("one".into()));
    assert_eq!(kinds(&m.update(Msg::Select(b.id))), ["save"]);
    m.update(Msg::Select(a.id));
    let d = m.draft.clone().unwrap();
    assert_eq!(d.text, "one", "not the store's old text");
    assert!(d.dirty());
    m.update(Msg::PurposeEdited("two".into()));
    assert!(m.update(Msg::Blur).is_empty(), "queued");
    m.update(Msg::Select(b.id));
    m.update(Msg::Select(a.id));
    assert_eq!(m.draft.as_ref().unwrap().text, "two", "the queued text");
    let fx = m.update(Msg::PurposeSaved {
        task: a.id,
        text: "one".into(),
        result: Ok(()),
    });
    assert_eq!(kinds(&fx), ["save", "load"]);
    feed(&mut m, board(&[&a, &b], vec![], &[]));
    assert_eq!(m.draft.as_ref().unwrap().text, "two", "busy: kept");
}

#[test]
fn an_older_failed_read_is_dropped() {
    let mut m = started();
    m.update(Msg::Reload);
    m.update(Msg::Loaded {
        generation: 1,
        seq: 0,
        result: Err("locked".into()),
    });
    assert!(m.notice.is_none());
    m.update(Msg::Loaded {
        generation: 2,
        seq: 0,
        result: Err("locked".into()),
    });
    assert_eq!(notice(&m), "board not read: locked");
}
