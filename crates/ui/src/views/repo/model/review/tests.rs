use mono_git::state::{Conflict, ConflictKind, SequenceKind};
use std::path::PathBuf;

use super::super::fixtures::{WORKTREE, kinds, loaded, snap};
use super::super::{Msg, Tab};
use super::*;
use crate::views::repo::diff as d;

const TIP: &str = "26069c9b7d2bff600cc33810c9129bcb97f37acc";
const ONE: &str = "55e32b25dd029c853dd9669fe7aeb3082a1da95e";

fn row(id: &str, applied: bool) -> RangeRow {
    RangeRow {
        id: id.into(),
        merge: false,
        author: "Ada Lovelace".into(),
        age: "1 h ago".into(),
        subject: "work".into(),
        applied,
        empty: false,
    }
}

fn review_doc(session: SessionId, pair: (u64, u64), commits: Vec<RangeRow>) -> ReviewDoc {
    let files = mono_git::parse::diff::parse_diff(WORKTREE).unwrap();
    let files: Vec<_> = files.into_iter().map(|f| (f, HunkOp::Stage)).collect();
    let n = files.len();
    let diff = d::build_review(DiffKey::Session(session), files, d::LONG_LINE);
    ReviewDoc {
        parts: vec![mono_core::domain::CommentPart::Unstaged; n],
        line_rows: Arc::new(super::super::line_rows(&diff)),
        comments: Vec::new(),
        draft: None,
        main_gen: pair.0,
        wt_gen: pair.1,
        wt_head: TIP.into(),
        ancestor: false,
        commits,
        uncommitted: 0,
        diff: Arc::new(diff),
    }
}

fn main_on(head: HeadState, g: u64) -> Snapshot {
    let mut s = snap();
    s.generation = g;
    s.head = head;
    s.staged.clear();
    s.unstaged.clear();
    s.conflicted.clear();
    s
}

fn on(name: &str) -> HeadState {
    HeadState::OnBranch { name: name.into() }
}

fn policy(direct: bool) -> Policy {
    Policy {
        default_branch: "main".into(),
        direct_commits_allowed: direct,
        remote: None,
    }
}

type Case<'a> = (
    &'a str,
    Snapshot,
    Policy,
    &'a ReviewDoc,
    Result<SyncPlan, Refusal>,
);

#[test]
fn the_planner_answers_each_case_and_refusal_in_words() {
    let id = SessionId::new();
    let two = || vec![row(ONE, false), row(TIP, false)];
    let mut ff = review_doc(id, (1, 1), two());
    ff.ancestor = true;
    let picked = review_doc(id, (1, 1), vec![row(ONE, true), row(TIP, false)]);
    let mut merge = review_doc(id, (1, 1), two());
    merge.commits[1].merge = true;
    let none = review_doc(id, (1, 1), vec![]);
    let mut checkpoint = review_doc(id, (1, 1), two());
    checkpoint.commits[0].empty = true;
    let mut only_empty = review_doc(id, (1, 1), vec![row(ONE, false)]);
    only_empty.commits[0].empty = true;
    let all = review_doc(id, (1, 1), vec![row(ONE, true)]);
    let mut left = review_doc(id, (1, 1), two());
    left.uncommitted = 3;
    let clean = main_on(on("feat"), 1);
    let staged = snap();
    let mut unstaged = main_on(on("feat"), 1);
    unstaged.unstaged = snap().unstaged;
    let mut conflicted = main_on(on("feat"), 1);
    conflicted.conflicted = vec![Conflict {
        path: "c".into(),
        kind: ConflictKind::BothModified,
    }];
    let mut untracked = main_on(on("feat"), 1);
    untracked.untracked = vec!["n.txt".into()];
    let busy = |h: HeadState| main_on(h, 1);
    let fast = Ok(SyncPlan::FastForward { to: TIP.into() });
    let pick_two = Ok(SyncPlan::Pick {
        oids: vec![ONE.into(), TIP.into()],
        empty: vec![],
    });
    let table: Vec<Case<'_>> = vec![
        (
            "fast-forward",
            clean.clone(),
            policy(false),
            &ff,
            fast.clone(),
        ),
        ("pick", clean.clone(), policy(false), &left, pick_two),
        (
            "applied skipped",
            clean.clone(),
            policy(false),
            &picked,
            Ok(SyncPlan::Pick {
                oids: vec![TIP.into()],
                empty: vec![],
            }),
        ),
        (
            "untracked allowed",
            untracked,
            policy(false),
            &ff,
            fast.clone(),
        ),
        (
            "detached",
            busy(HeadState::Detached { commit: "c".into() }),
            policy(false),
            &ff,
            Err(Refusal::Detached),
        ),
        (
            "mid-rebase",
            busy(HeadState::Rebasing {
                onto: "c".into(),
                head_name: None,
                step: None,
                total: None,
            }),
            policy(false),
            &ff,
            Err(Refusal::Busy("mid-rebase")),
        ),
        (
            "mid-merge",
            busy(HeadState::Merging {
                into: "feat".into(),
            }),
            policy(false),
            &ff,
            Err(Refusal::Busy("mid-merge")),
        ),
        (
            "mid-pick",
            busy(HeadState::CherryPicking),
            policy(false),
            &ff,
            Err(Refusal::Busy("mid-cherry-pick")),
        ),
        (
            "between picks",
            busy(HeadState::Sequencing {
                kind: SequenceKind::CherryPick,
                resumable: true,
            }),
            policy(false),
            &ff,
            Err(Refusal::Busy("stopped between picks")),
        ),
        (
            "no repository",
            Snapshot::no_repo(1),
            policy(false),
            &ff,
            Err(Refusal::Busy("without a repository")),
        ),
        ("staged", staged, policy(false), &ff, Err(Refusal::Dirty)),
        (
            "unstaged",
            unstaged,
            policy(false),
            &ff,
            Err(Refusal::Dirty),
        ),
        (
            "conflicted",
            conflicted,
            policy(false),
            &ff,
            Err(Refusal::Dirty),
        ),
        (
            "empty range",
            clean.clone(),
            policy(false),
            &none,
            Err(Refusal::Nothing),
        ),
        (
            "empty commit left out",
            clean.clone(),
            policy(false),
            &checkpoint,
            Ok(SyncPlan::Pick {
                oids: vec![TIP.into()],
                empty: vec![ONE.into()],
            }),
        ),
        (
            "only empty commits",
            clean.clone(),
            policy(false),
            &only_empty,
            Err(Refusal::Nothing),
        ),
        (
            "all applied",
            clean.clone(),
            policy(false),
            &all,
            Err(Refusal::Nothing),
        ),
        (
            "merge commit",
            clean,
            policy(false),
            &merge,
            Err(Refusal::Merge(TIP.into())),
        ),
        (
            "default branch",
            main_on(on("main"), 1),
            policy(false),
            &ff,
            Err(Refusal::DefaultBranch("main".into())),
        ),
        (
            "default allowed",
            main_on(on("main"), 1),
            policy(true),
            &ff,
            fast,
        ),
    ];
    for (name, main, p, doc, want) in table {
        assert_eq!(plan(&main, &p, doc), want, "{name}");
    }
    let words = [
        (Refusal::Detached, "detached"),
        (Refusal::Busy("mid-rebase"), "mid-rebase"),
        (
            Refusal::DefaultBranch("main".into()),
            "direct commits are off",
        ),
        (Refusal::Dirty, "uncommitted changes"),
        (Refusal::Nothing, "nothing to sync"),
        (Refusal::Merge(TIP.into()), "26069c9 is a merge commit"),
    ];
    for (r, has) in words {
        assert!(r.to_string().contains(has), "{r}");
    }
}

#[test]
fn a_plan_names_its_request_and_its_argv() {
    let ff = SyncPlan::FastForward { to: TIP.into() };
    assert_eq!(ff.request(), OpRequest::FastForward { to: TIP.into() });
    assert_eq!(ff.argv(), ["merge", "--ff-only", "--no-edit", TIP]);
    let pick = SyncPlan::Pick {
        oids: vec![ONE.into()],
        empty: vec![],
    };
    assert_eq!(
        pick.request(),
        OpRequest::CherryPick {
            oids: vec![ONE.into()]
        }
    );
    let want = ["-c", "core.editor=true", "cherry-pick", "--empty=drop", ONE];
    assert_eq!(pick.argv(), want);
}

fn reviewing() -> (RepoModel, SessionId) {
    let mut m = loaded();
    m.update(Msg::Changed(Arc::new(main_on(on("feat/x"), 2))));
    let id = SessionId::new();
    let path = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    let fx = m.update(Msg::Review(ReviewMsg::Open {
        session: id,
        path,
        file: None,
    }));
    assert_eq!(
        kinds(&fx),
        ["watch", "scroll"],
        "no read before the worktree"
    );
    assert_eq!(m.diff_state.selection, Some(DiffKey::Session(id)));
    assert!(m.tabs.shows(&Tab::Diff(DiffKey::Session(id))));
    let fx = m.update(Msg::Review(ReviewMsg::Watched {
        session: id,
        out: Ok(Arc::new(main_on(on("task"), 5))),
    }));
    let [Effect::Review(ReviewFx::Load { main, worktree, .. })] = &fx[..] else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!((main.generation, worktree.generation), (2, 5));
    (m, id)
}

fn load(m: &mut RepoModel, id: SessionId, pair: (u64, u64), commits: Vec<RangeRow>) {
    let out = Ok(Arc::new(review_doc(id, pair, commits)));
    m.update(Msg::Review(ReviewMsg::Loaded {
        session: id,
        pair,
        written: 0,
        out,
    }));
}

#[test]
fn a_result_older_on_either_side_is_dropped_and_a_newer_read_runs() {
    let (mut m, id) = reviewing();
    let fx = m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(main_on(on("task"), 6)),
    }));
    assert_eq!(kinds(&fx), ["review"], "the worktree moved: read again");
    load(&mut m, id, (2, 5), vec![row(TIP, false)]);
    assert!(m.review(id).unwrap().doc.is_none(), "worktree side older");
    let fx = m.update(Msg::Changed(Arc::new(main_on(on("feat/x"), 3))));
    assert!(kinds(&fx).contains(&"review"), "main moved: read again");
    assert!(!kinds(&fx).contains(&"diff"), "a review is no plain diff");
    load(&mut m, id, (2, 6), vec![row(TIP, false)]);
    assert!(m.review(id).unwrap().doc.is_none(), "main side older");
    load(&mut m, id, (3, 6), vec![row(TIP, false)]);
    assert!(m.review_live(id).is_some());
    assert!(m.diff_state.diff.get().is_some(), "the diff view draws it");
    let fx = m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(main_on(on("task"), 4)),
    }));
    assert!(fx.is_empty());
    assert!(m.review_live(id).is_some());
}

#[test]
fn sync_on_a_stale_pair_refuses_and_a_live_one_runs_once() {
    let (mut m, id) = reviewing();
    load(&mut m, id, (2, 5), vec![row(TIP, false)]);
    m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(main_on(on("task"), 6)),
    }));
    let fx = m.update(Msg::Review(ReviewMsg::Sync {
        session: id,
        pair: (2, 5),
    }));
    assert!(fx.is_empty(), "{:?}", kinds(&fx));
    let notice = m.review(id).unwrap().notice.clone().unwrap().1;
    assert_eq!(notice, MOVED);
    load(&mut m, id, (2, 6), vec![row(TIP, false)]);
    let press = Msg::Review(ReviewMsg::Sync {
        session: id,
        pair: (2, 6),
    });
    let fx = m.update(press.clone());
    let [
        Effect::Review(ReviewFx::Sync {
            plan, tip, main, ..
        }),
    ] = &fx[..]
    else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!(main.generation, 2);
    assert_eq!(tip, TIP);
    assert_eq!(
        *plan,
        SyncPlan::Pick {
            oids: vec![TIP.into()],
            empty: vec![],
        }
    );
    assert!(m.review(id).unwrap().syncing);
    assert!(m.update(press).is_empty(), "one Sync at a time");
}

#[test]
fn a_refused_sync_says_why_and_is_audited() {
    let (mut m, id) = reviewing();
    load(&mut m, id, (2, 5), vec![row(TIP, true)]);
    let fx = m.update(Msg::Review(ReviewMsg::Sync {
        session: id,
        pair: (2, 5),
    }));
    let [Effect::Review(ReviewFx::Refused { why, session, .. })] = &fx[..] else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!(*session, id);
    assert!(why.contains("nothing to sync"), "{why}");
    let r = m.review(id).unwrap();
    assert!(r.notice.as_ref().unwrap().1.contains("nothing to sync"));
    assert!(!r.syncing);
    assert_eq!(
        m.sync_offer(id),
        Some(Err(Refusal::Nothing)),
        "the button draws the same refusal"
    );
    m.update(Msg::Changed(Arc::new(main_on(on("feat/x"), 3))));
    assert!(m.review(id).unwrap().notice.is_none());
}

#[test]
fn a_stopped_sync_shows_changes_once_and_clears_back_on_a_branch() {
    let (mut m, id) = reviewing();
    m.workspace = super::super::WorkspaceTab::Sessions;
    let stop = SyncEnd::Stopped {
        at: TIP.into(),
        why: Some("in the way of the pick: b.txt".into()),
        after: 4,
    };
    m.update(Msg::Review(ReviewMsg::Synced {
        session: id,
        end: stop,
    }));
    assert_eq!(m.workspace, super::super::WorkspaceTab::Changes);
    let at = m.review(id).unwrap().stopped.clone().unwrap();
    assert_eq!((at.at.as_str(), at.after), (TIP, 4));
    m.workspace = super::super::WorkspaceTab::Sessions;
    m.update(Msg::Changed(Arc::new(main_on(HeadState::CherryPicking, 3))));
    assert_eq!(m.workspace, super::super::WorkspaceTab::Sessions, "once");
    assert!(m.review(id).unwrap().stopped.is_some(), "still stopped");
    m.update(Msg::Changed(Arc::new(main_on(on("feat/x"), 4))));
    assert!(
        m.review(id).unwrap().stopped.is_some(),
        "the snapshot the stop left: a refused pick stays on a branch"
    );
    m.update(Msg::Changed(Arc::new(main_on(on("feat/x"), 5))));
    assert!(m.review(id).unwrap().stopped.is_none());
    let card = ErrorCard::plain("Sync failed", "x");
    m.update(Msg::Review(ReviewMsg::Synced {
        session: id,
        end: SyncEnd::Failed(card.clone()),
    }));
    assert!(m.errors.contains(&card));
    m.update(Msg::Review(ReviewMsg::Synced {
        session: id,
        end: SyncEnd::Stale,
    }));
    assert_eq!(m.review(id).unwrap().notice.as_ref().unwrap().1, MOVED);
}

#[test]
fn a_hunk_press_stages_in_the_worktree_only_while_both_are_live() {
    let (mut m, id) = reviewing();
    load(&mut m, id, (2, 5), vec![row(TIP, false)]);
    assert_eq!(m.hunk_label_for(HunkOp::Stage), Some("Stage hunk"));
    let rev = m.diff_state.diff.get().unwrap().revision;
    let fx = m.update(Msg::Hunk(rev, 0, 0));
    let [Effect::Review(ReviewFx::Hunk { worktree, file, .. })] = &fx[..] else {
        panic!("{:?}", kinds(&fx))
    };
    assert_eq!((worktree.generation, *file), (5, 0), "the worktree's index");
    assert!(
        m.update(Msg::Hunk(rev, 0, 0)).is_empty(),
        "one press at a time"
    );
    assert_eq!(m.hunk_label_for(HunkOp::Stage), None, "no button meanwhile");
    let card = ErrorCard::plain("Stage failed", "x");
    m.update(Msg::Review(ReviewMsg::HunkDone {
        session: id,
        out: Err(card.clone()),
    }));
    assert!(m.errors.contains(&card));
    assert_eq!(kinds(&m.update(Msg::Hunk(rev, 0, 0))), ["review-hunk"]);
    m.update(Msg::Review(ReviewMsg::HunkDone {
        session: id,
        out: Ok(()),
    }));
    assert!(!m.review(id).unwrap().hunking);
    m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(main_on(on("task"), 6)),
    }));
    assert!(m.update(Msg::Hunk(rev, 0, 0)).is_empty(), "stale pair");
    assert_eq!(m.review(id).unwrap().notice.as_ref().unwrap().1, MOVED);
    assert_eq!(m.hunk_label_for(HunkOp::Stage), None);
    let detached = main_on(HeadState::Detached { commit: "c".into() }, 7);
    m.update(Msg::Review(ReviewMsg::Changed {
        session: id,
        snapshot: Arc::new(detached),
    }));
    load(&mut m, id, (2, 7), vec![row(TIP, false)]);
    assert!(m.review_live(id).is_some());
    assert_eq!(m.hunk_label_for(HunkOp::Stage), None);
}

#[test]
fn closing_the_review_tab_drops_its_watcher_and_its_state() {
    let (mut m, id) = reviewing();
    let tab = Tab::Diff(DiffKey::Session(id));
    let fx = m.update(Msg::CloseTab(tab.clone()));
    assert!(kinds(&fx).contains(&"unwatch"), "{:?}", kinds(&fx));
    assert!(m.review(id).is_none());
    assert!(!m.tabs.shows(&tab));
    let late = m.update(Msg::Review(ReviewMsg::Watched {
        session: id,
        out: Ok(Arc::new(main_on(on("task"), 9))),
    }));
    assert_eq!(kinds(&late), ["unwatch"], "a late handle is dropped");
    load(&mut m, id, (2, 5), vec![]);
    assert!(m.review(id).is_none(), "a late read is dropped");
}

#[test]
fn a_reopened_layout_has_no_review_tab_and_a_file_never_opens_from_one() {
    let (mut m, id) = reviewing();
    load(&mut m, id, (2, 5), vec![row(TIP, false)]);
    assert_eq!(
        m.diff_state.open_file_refusal(0),
        Some("the file lives in the session's worktree")
    );
    let layout = Box::new(m.tabs.layout().clone());
    let mut fresh = loaded();
    fresh.update(Msg::LayoutLoaded(Some(layout)));
    assert!(!fresh.tabs.shows(&Tab::Diff(DiffKey::Session(id))));
    assert!(
        fresh.update(Msg::Select(DiffKey::Session(id))).is_empty(),
        "a review opens from its header only"
    );
}

fn three_files(session: SessionId, pair: (u64, u64)) -> ReviewDoc {
    let files = mono_git::parse::diff::parse_diff(super::super::fixtures::CACHED).unwrap();
    let files: Vec<_> = files.into_iter().map(|f| (f, HunkOp::Stage)).collect();
    let n = files.len();
    let diff = d::build_review(DiffKey::Session(session), files, d::LONG_LINE);
    ReviewDoc {
        parts: vec![mono_core::domain::CommentPart::Unstaged; n],
        line_rows: Arc::new(super::super::line_rows(&diff)),
        diff: Arc::new(diff),
        ..review_doc(session, pair, Vec::new())
    }
}

fn scrolled(fx: &[Effect]) -> Option<usize> {
    fx.iter().find_map(|e| match e {
        Effect::ScrollDiff(row, _) => Some(*row),
        _ => None,
    })
}

#[test]
fn a_file_picked_in_the_worktree_opens_the_review_at_that_file() {
    let mut m = loaded();
    m.update(Msg::Changed(Arc::new(main_on(on("feat/x"), 2))));
    let id = SessionId::new();
    let path = PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    let file = Some("main.rs".to_owned());
    m.update(Msg::Review(ReviewMsg::Open {
        session: id,
        path: path.clone(),
        file,
    }));
    m.update(Msg::Review(ReviewMsg::Watched {
        session: id,
        out: Ok(Arc::new(main_on(on("task"), 5))),
    }));
    let doc = three_files(id, (2, 5));
    let want = doc
        .diff
        .files
        .iter()
        .position(|f| f.new_path.as_deref() == Some("main.rs"));
    let want = want.expect("main.rs in the fixture");
    assert!(want > 0, "not the first file, so a jump is visible");
    let fx = m.update(Msg::Review(ReviewMsg::Loaded {
        session: id,
        pair: (2, 5),
        written: 0,
        out: Ok(Arc::new(doc)),
    }));
    let shown = m.shown().unwrap();
    let doc = m.diff_state.diff.get().unwrap().clone();
    let head = doc.header_row(m.diff_state.mode(), want).unwrap();
    assert_eq!(
        scrolled(&fx),
        shown.position(head),
        "the picked file's header"
    );
    assert!(scrolled(&fx).is_some_and(|r| r > 0));
    let again = Some("renamed.txt".to_owned());
    let fx = m.update(Msg::Review(ReviewMsg::Open {
        session: id,
        path,
        file: again,
    }));
    let renamed = doc
        .files
        .iter()
        .position(|f| f.new_path.as_deref() == Some("renamed.txt"));
    let head = doc
        .header_row(m.diff_state.mode(), renamed.unwrap())
        .unwrap();
    assert_eq!(
        scrolled(&fx),
        m.shown().unwrap().position(head),
        "an open review moves at once"
    );
}
