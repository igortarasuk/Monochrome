use std::sync::Arc;

use mono_git::ops::OpRequest;
use mono_git::state::{HeadState, Snapshot};

use super::super::branches::{Binding, card};
use super::super::changes_menu::{Act, Target};
use super::super::fixtures::{at, branch, branch_doc, ctx, kinds, linear, on_feature, open_mr};
use super::super::mr::{MrEnd, MrLink};
use super::super::panels::{OpEnd, STALE};
use super::super::{ErrorCard, Msg};
use super::*;
use crate::widgets::menu::Item;

fn snap(g: u64, head: &str, ahead: u32, behind: u32) -> Arc<Snapshot> {
    Arc::new(Snapshot {
        generation: g,
        head: HeadState::OnBranch { name: head.into() },
        ahead,
        behind,
        ..(*at(g)).clone()
    })
}

fn model(binding: Binding, head: &str, direct: bool) -> RepoModel {
    let mut m = on_feature(binding.clone());
    m.update(Msg::Changed(snap(2, head, 1, 0)));
    let mut doc = (*branch_doc(true)).clone();
    doc.policy.direct_commits_allowed = direct;
    doc.cards
        .push(card(&branch(head, true), ctx(Some(false), binding)));
    m.update(Msg::PolicyRead(doc.policy.clone()));
    m.update(Msg::Branches(2, Ok(Arc::new(doc))));
    assert_eq!(m.policy().direct_commits_allowed, direct);
    m.update(Msg::MessageEdited("Fix it".into()));
    m
}

fn open(m: &mut RepoModel) {
    m.update(Msg::ChangesMenu {
        target: Target::Commit,
        at: (0.0, 0.0),
    });
}

fn rows(m: &mut RepoModel) -> Vec<Option<(String, bool, Option<String>)>> {
    open(m);
    let items = m.changes_menu_items().unwrap();
    m.update(Msg::Escape);
    items
        .into_iter()
        .map(|i| match i {
            Item::Act {
                label,
                enabled,
                hint,
                ..
            } => Some((label, enabled, hint)),
            _ => None,
        })
        .collect()
}

fn names(m: &mut RepoModel) -> Vec<String> {
    rows(m)
        .into_iter()
        .map(|r| r.map_or_else(|| "-".to_owned(), |r| r.0))
        .collect()
}

fn pick(m: &mut RepoModel, act: Act) -> Vec<Effect> {
    open(m);
    m.update(Msg::ChangesPick(act))
}

fn commit_done(m: &mut RepoModel, g: u64, head: &str) -> Vec<Effect> {
    m.update(Msg::PanelEnd(OpEnd::Done));
    m.update(Msg::Changed(snap(g, head, 1, 0)))
}

#[test]
fn the_mr_mode_menu_is_commit_push_and_mr_then_amend_apart() {
    let mut m = model(Binding::Orphan, "feat/x", false);
    assert_eq!(
        names(&mut m),
        [
            "Commit",
            "Commit & Push",
            "Commit, Push & Create MR",
            "-",
            "Amend"
        ]
    );
    assert!(rows(&mut m).iter().flatten().all(|r| r.1), "all offered");
}

#[test]
fn the_direct_mode_menu_has_no_merge_request() {
    let mut m = model(Binding::Orphan, "main", true);
    assert_eq!(names(&mut m), ["Commit", "Commit & Push", "-", "Amend"]);
    let fx = pick(&mut m, Act::CommitPushMr);
    assert!(fx.is_empty(), "{:?}", kinds(&fx));
    assert!(m.notice().unwrap().contains("pushes to main directly"));
}

#[test]
fn the_direct_mode_menu_offers_a_merge_request_off_the_default_branch() {
    let mut m = model(Binding::Orphan, "feat/x", true);
    assert_eq!(
        names(&mut m),
        [
            "Commit",
            "Commit & Push",
            "Commit, Push & Create MR",
            "-",
            "Amend"
        ]
    );
    assert!(rows(&mut m).iter().flatten().all(|r| r.1), "all offered");
    let fx = pick(&mut m, Act::CommitPushMr);
    assert_eq!(kinds(&fx), ["panel-op"]);
    let fx = commit_done(&mut m, 3, "feat/x");
    assert!(
        fx.iter().any(|e| matches!(e, Effect::PushMr(_))),
        "{:?}",
        kinds(&fx)
    );
}

#[test]
fn the_more_menu_push_asks_the_question_of_the_commit_menu() {
    let mut m = model(Binding::Orphan, "main", true);
    pick(&mut m, Act::CommitPush);
    let (_, menu) = m.commit_question().unwrap();
    m.update(Msg::ConfirmCommit {
        generation: 2,
        yes: false,
    });
    m.update(Msg::ChangesMenu {
        target: Target::More,
        at: (0.0, 0.0),
    });
    assert!(
        m.update(Msg::ChangesPick(Act::Primary(Primary::Push)))
            .is_empty()
    );
    assert_eq!(m.push_question(), Some(menu));
}

#[test]
fn create_mr_with_nothing_committed_ahead_is_off_with_its_reason() {
    let mut m = on_feature(Binding::Orphan);
    m.update(Msg::Changed(snap(2, "feat/x", 0, 0)));
    let mut doc = (*branch_doc(true)).clone();
    doc.cards.push(card(
        &branch("feat/x", true),
        ctx(Some(true), Binding::Orphan),
    ));
    m.update(Msg::Branches(2, Ok(Arc::new(doc))));
    m.update(Msg::ChangesMenu {
        target: Target::More,
        at: (0.0, 0.0),
    });
    let items = m.changes_menu_items().unwrap();
    let mr = items
        .iter()
        .find_map(|i| match i {
            Item::Act {
                label,
                enabled,
                hint,
                ..
            } if label == "Create MR" => Some((*enabled, hint.clone())),
            _ => None,
        })
        .unwrap();
    let why = "Create MR: nothing is committed ahead of main";
    assert_eq!(mr, (false, Some(why.to_owned())));
    m.update(Msg::Escape);
    let fx = m.update(Msg::Primary {
        generation: 2,
        act: Primary::CreateMr,
    });
    assert!(fx.is_empty());
    assert_eq!(m.notice(), Some(why));
    assert!(m.mr_ask().is_none());
    let bar = m.primary_refusals().unwrap();
    assert!(bar.contains(&(Primary::CreateMr, Some(why.to_owned()))));
}

#[test]
fn the_worktree_more_menu_has_no_history() {
    let mut m = RepoModel::for_worktree();
    m.update(Msg::Changed(snap(1, "feat/x", 0, 0)));
    m.update(Msg::ChangesMenu {
        target: Target::More,
        at: (0.0, 0.0),
    });
    let labels: Vec<String> = m
        .changes_menu_items()
        .unwrap()
        .into_iter()
        .filter_map(|i| match i {
            Item::Act { label, .. } => Some(label),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["Fetch", "Pull", "Push", "Create MR"]);
}

#[test]
fn a_diverged_branch_offers_commit_but_neither_push() {
    let mut m = model(Binding::Orphan, "feat/x", false);
    m.update(Msg::Changed(snap(3, "feat/x", 1, 2)));
    let rows = rows(&mut m);
    let row = |i: usize| rows[i].clone().unwrap();
    assert!(row(0).1, "Commit");
    for i in [1, 2] {
        let (label, on, hint) = row(i);
        assert!(!on, "{label}");
        assert!(hint.unwrap().contains("diverged"), "{label}");
    }
}

#[test]
fn an_open_merge_request_turns_off_only_the_mr_row() {
    let mut m = model(linear(Some(open_mr())), "feat/x", false);
    let rows = rows(&mut m);
    assert!(rows[1].as_ref().unwrap().1, "Commit & Push");
    let (_, on, hint) = rows[2].clone().unwrap();
    assert!(!on);
    assert_eq!(hint.as_deref(), Some("Create MR: !12 is already open"));
}

#[test]
fn commit_push_and_mr_commits_then_pushes_and_opens_without_a_second_commit() {
    let mut m = model(linear(None), "feat/x", false);
    m.update(Msg::MessageEdited("Fix it\n\nWhy.".into()));
    let fx = pick(&mut m, Act::CommitPushMr);
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Commit { message })] if message == "Fix it\n\nWhy."),
        "{:?}",
        kinds(&fx)
    );
    let fx = commit_done(&mut m, 3, "feat/x");
    let job = fx
        .iter()
        .find_map(|e| match e {
            Effect::PushMr(j) => Some(j),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a push-mr job: {:?}", kinds(&fx)));
    assert_eq!(job.generation, 3);
    assert_eq!(job.branch, "feat/x");
    assert_eq!(job.base, "main");
    assert_eq!(job.title, "fix the thing");
    assert_eq!(job.linear_ids, ["ENG-1"]);
    assert_eq!(job.body, "Fix it\n\nWhy.");
    assert!(m.mr_running());
}

#[test]
fn a_failed_commit_never_opens_a_merge_request() {
    let mut m = model(Binding::Orphan, "feat/x", false);
    pick(&mut m, Act::CommitPushMr);
    let card = ErrorCard::plain("Commit failed", "hook");
    m.update(Msg::PanelEnd(OpEnd::Failed(card)));
    let fx = m.update(Msg::Changed(snap(3, "feat/x", 1, 0)));
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::PushMr(_))),
        "{:?}",
        kinds(&fx)
    );
}

#[test]
fn a_merge_request_opens_after_the_commit_only_if_head_stayed_off_the_default() {
    let mut m = model(Binding::Orphan, "feat/x", false);
    pick(&mut m, Act::CommitPushMr);
    let fx = commit_done(&mut m, 3, "main");
    assert!(!fx.iter().any(|e| matches!(e, Effect::PushMr(_))));
    assert!(m.notice().unwrap().starts_with("Create MR:"));
}

#[test]
fn commit_and_push_on_the_default_branch_asks_first_then_pushes_confirmed() {
    let mut m = model(Binding::Orphan, "main", true);
    let fx = pick(&mut m, Act::CommitPush);
    assert!(fx.is_empty(), "nothing runs before the yes");
    assert_eq!(
        m.commit_question(),
        Some((2, "Push to default branch \"main\"?".to_owned()))
    );
    let fx = m.update(Msg::ConfirmCommit {
        generation: 2,
        yes: true,
    });
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Commit { .. })]),
        "{:?}",
        kinds(&fx)
    );
    assert_eq!(m.commit_question(), None);
    let fx = commit_done(&mut m, 3, "main");
    assert!(
        fx.iter().any(|e| matches!(
            e,
            Effect::PanelOp(
                _,
                _,
                OpRequest::Push {
                    confirmed: true,
                    ..
                }
            )
        )),
        "{:?}",
        kinds(&fx)
    );
}

#[test]
fn a_feature_branch_commits_and_pushes_without_a_question() {
    let mut m = model(Binding::Orphan, "feat/x", true);
    let fx = pick(&mut m, Act::CommitPush);
    assert_eq!(kinds(&fx), ["panel-op"]);
    assert_eq!(m.commit_question(), None);
    let fx = commit_done(&mut m, 3, "feat/x");
    assert!(fx.iter().any(|e| matches!(
        e,
        Effect::PanelOp(
            _,
            _,
            OpRequest::Push {
                confirmed: false,
                ..
            }
        )
    )));
}

#[test]
fn a_no_or_a_newer_snapshot_drops_the_question_and_runs_nothing() {
    let mut m = model(Binding::Orphan, "main", true);
    pick(&mut m, Act::CommitPush);
    let no = m.update(Msg::ConfirmCommit {
        generation: 2,
        yes: false,
    });
    assert!(no.is_empty());
    assert_eq!(m.commit_question(), None);
    pick(&mut m, Act::CommitPush);
    m.update(Msg::Changed(snap(3, "main", 1, 0)));
    assert_eq!(m.commit_question(), None);
    let yes = m.update(Msg::ConfirmCommit {
        generation: 2,
        yes: true,
    });
    assert!(yes.is_empty());
    assert_eq!(m.notice(), Some(STALE));
}

#[test]
fn an_empty_message_asks_nothing() {
    let mut m = model(Binding::Orphan, "main", true);
    m.update(Msg::MessageEdited(String::new()));
    assert!(pick(&mut m, Act::CommitPush).is_empty());
    assert_eq!(m.commit_question(), None);
}

#[test]
fn a_created_merge_request_opens_in_the_browser() {
    let mut m = model(Binding::Orphan, "feat/x", false);
    let url = open_mr().url;
    let fx = m.update(Msg::MrEnd(Box::new(MrEnd {
        end: OpEnd::Done,
        created: Some(MrLink {
            branch: "feat/x".into(),
            number: 12,
            url: url.clone(),
        }),
    })));
    assert!(
        matches!(&fx[..], [Effect::OpenUrl(u)] if *u == url),
        "{fx:?}"
    );
    let none = m.update(Msg::MrEnd(Box::new(MrEnd {
        end: OpEnd::Done,
        created: None,
    })));
    assert!(none.is_empty());
}
