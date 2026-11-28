use std::path::PathBuf;

use super::*;
use crate::ops::{Error, OpOutcome, OpRequest, Policy, apply};
use crate::parse::diff::FileStatus;
use crate::parse::fixture;
use crate::run::GitError;
use crate::snapshot::{head_state, snapshot};
use crate::state::{HeadState, Op, SequenceKind};
use crate::worktree::tests::Scratch;

const TIP: &str = "26069c9b7d2bff600cc33810c9129bcb97f37acc";
const PICKED: &str = "55e32b25dd029c853dd9669fe7aeb3082a1da95e";
const BASE: &str = "4453527ad1242963aa0170dfe208f2522b255a54";

#[test]
fn the_captured_range_lists_both_commits_oldest_first() {
    let got = parse_range(&fixture("sync/rev-list.txt")).unwrap();
    let ids: Vec<&str> = got.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, [PICKED, TIP]);
    assert_eq!(got[0].parents, [BASE]);
    assert_eq!(got[1].parents, [PICKED]);
    assert_eq!(got[0].subject, "Shout the second line");
    assert_eq!(got[1].author, "Ada Lovelace");
    assert_eq!(got[1].refs, ["task"]);
    assert!(got[0].refs.is_empty());
}

#[test]
fn the_captured_cherry_marks_one_applied_and_one_not() {
    let got = parse_cherry(&fixture("sync/cherry.txt")).unwrap();
    assert_eq!(
        got,
        [
            Cherry {
                oid: PICKED.into(),
                applied: true
            },
            Cherry {
                oid: TIP.into(),
                applied: false
            },
        ]
    );
}

#[test]
fn the_captured_range_diff_has_a_changed_and_an_added_file() {
    let files = parse_diff(&fixture("sync/diff-base-tip.txt")).unwrap();
    let got: Vec<(&str, FileStatus)> = files.iter().map(|f| (f.path(), f.status)).collect();
    assert_eq!(
        got,
        [
            ("a.txt", FileStatus::Modified),
            ("b.txt", FileStatus::Added)
        ]
    );
    let base = String::from_utf8(fixture("sync/merge-base.txt")).unwrap();
    assert_eq!(base.trim(), BASE);
}

#[test]
fn a_cut_record_or_an_unknown_mark_is_refused() {
    let raw = fixture("sync/rev-list.txt");
    let cut = &raw[..raw.len() - 3];
    assert!(parse_range(cut).is_err(), "no NUL before the newline");
    assert!(parse_range(b"").unwrap().is_empty());
    assert!(parse_cherry(b"* 55e3\n").is_err());
    assert!(parse_cherry(b"+ not-hex\n").is_err());
    assert!(parse_cherry(b"+\n").is_err());
    assert!(parse_cherry(b"").unwrap().is_empty());
}

#[test]
fn a_revision_that_reads_as_an_option_never_runs() {
    let s = Scratch::new();
    let root = s.root();
    assert!(merge_base(&s.git, &root, "--all", "HEAD").is_err());
    assert!(range(&s.git, &root, "HEAD", "-x").is_err());
    assert!(cherry(&s.git, &root, "", "HEAD").is_err());
    assert!(diff_range(&s.git, &root, "HEAD", "--output=x").is_err());
    assert!(is_ancestor(&s.git, &root, "-v", "HEAD").is_err());
    assert!(resolve(&s.git, &root, "-q").is_err());
}

struct Pair {
    s: Scratch,
    wt: PathBuf,
}

impl Pair {
    fn new() -> Self {
        let s = Scratch::new();
        let wt = s.slot("0a0b0c0d");
        let at = wt.to_str().unwrap().to_owned();
        s.sh(&["worktree", "add", "-q", "-b", "task", &at]);
        Self { s, wt }
    }

    fn wt_sh(&self, argv: &[&str]) -> String {
        let out = self
            .s
            .git
            .run(&self.wt, argv, std::time::Duration::from_secs(30))
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn wt_commit(&self, file: &str, body: &str, msg: &str) -> String {
        std::fs::write(self.wt.join(file), body).unwrap();
        self.wt_sh(&["add", "-A"]);
        self.wt_sh(&["commit", "-q", "-m", msg]);
        self.wt_sh(&["rev-parse", "HEAD"])
    }

    fn main_commit(&self, file: &str, body: &str, msg: &str) -> String {
        std::fs::write(self.s.root().join(file), body).unwrap();
        self.s.sh(&["add", "-A"]);
        self.s.sh(&["commit", "-q", "-m", msg]);
        self.s.sh(&["rev-parse", "HEAD"])
    }

    fn policy() -> Policy {
        Policy {
            default_branch: "trunk".into(),
            direct_commits_allowed: false,
            remote: None,
        }
    }

    #[allow(
        clippy::needless_pass_by_value,
        reason = "callers build the request inline"
    )]
    fn sync(&self, req: OpRequest) -> crate::ops::Result<OpOutcome> {
        let root = self.s.root();
        let snap = snapshot(&self.s.git, &root, 1).unwrap();
        apply(&self.s.git, &root, &snap, &Self::policy(), &req)
    }
}

#[test]
fn the_reads_agree_with_git_on_a_real_worktree() {
    let p = Pair::new();
    let root = p.s.root();
    let git = &p.s.git;
    let main = resolve(git, &root, "HEAD").unwrap().unwrap();
    let one = p.wt_commit("a", "one\n", "first");
    let two = p.wt_commit("b", "two\n", "second");
    let tip = resolve(git, &p.wt, "HEAD").unwrap().unwrap();
    assert_eq!(tip, two);
    assert_eq!(
        merge_base(git, &root, "HEAD", &tip).unwrap(),
        Some(main.clone())
    );
    let ids: Vec<String> = range(git, &root, &main, &tip)
        .unwrap()
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(ids, [one, two]);
    let marks = cherry(git, &root, "HEAD", &tip).unwrap();
    assert!(marks.iter().all(|c| !c.applied));
    let files = diff_range(git, &root, &main, &tip).unwrap();
    assert_eq!(files.len(), 2);
    assert!(is_ancestor(git, &root, &main, &tip).unwrap());
    assert!(!is_ancestor(git, &root, &tip, &main).unwrap());
    assert_eq!(ahead(git, &root, &main, &tip).unwrap(), 2);
    assert!(ahead(git, &root, "-v", &tip).is_err());
    assert_eq!(resolve(git, &root, "no-such-branch").unwrap(), None);
    std::fs::write(p.wt.join("a"), "changed\n").unwrap();
    std::fs::write(p.wt.join("b"), "staged\n").unwrap();
    p.wt_sh(&["add", "b"]);
    let unstaged = uncommitted(git, &p.wt, false).unwrap();
    let staged = uncommitted(git, &p.wt, true).unwrap();
    assert_eq!(
        unstaged.iter().map(FileDiff::path).collect::<Vec<_>>(),
        ["a"]
    );
    assert_eq!(staged.iter().map(FileDiff::path).collect::<Vec<_>>(), ["b"]);
}

#[test]
fn sync_is_offered_on_a_branch_only_and_follows_the_default_branch_rule() {
    use crate::state::{Change, ChangeKind, Snapshot};
    let snap = |head: HeadState| Snapshot {
        generation: 1,
        head,
        staged: vec![Change {
            path: "a".into(),
            kind: ChangeKind::Modified,
            from: None,
        }],
        unstaged: vec![],
        untracked: vec![],
        conflicted: vec![],
        ahead: 0,
        behind: 0,
        upstream_gone: false,
        upstream: None,
        stamps: std::collections::BTreeMap::default(),
    };
    let on = |n: &str| HeadState::OnBranch { name: n.into() };
    let table = [
        (on("feat"), false, false, true),
        (on("trunk"), true, false, false),
        (on("trunk"), true, true, true),
        (
            HeadState::Detached { commit: "c".into() },
            false,
            true,
            false,
        ),
        (HeadState::CherryPicking, false, true, false),
        (
            HeadState::Merging {
                into: "feat".into(),
            },
            false,
            true,
            false,
        ),
        (
            HeadState::Sequencing {
                kind: SequenceKind::CherryPick,
                resumable: true,
            },
            false,
            true,
            false,
        ),
    ];
    for (head, _, direct, offered) in table {
        let policy = Policy {
            default_branch: "trunk".into(),
            direct_commits_allowed: direct,
            remote: None,
        };
        let s = snap(head.clone());
        assert_eq!(
            policy.allowed(&s).contains(&Op::Sync),
            offered,
            "{head:?} {direct}"
        );
    }
    let ff = OpRequest::FastForward { to: TIP.into() };
    let pick = OpRequest::CherryPick { oids: vec![] };
    assert_eq!((ff.op(), pick.op()), (Op::Sync, Op::Sync));
}

#[test]
fn a_fast_forward_moves_the_branch_to_the_worktree_tip() {
    let p = Pair::new();
    let tip = p.wt_commit("a", "next\n", "next");
    let done = p.sync(OpRequest::FastForward { to: tip.clone() }).unwrap();
    assert_eq!(done, OpOutcome::Done);
    assert_eq!(p.s.sh(&["rev-parse", "HEAD"]), tip);
    assert_eq!(
        std::fs::read_to_string(p.s.root().join("a")).unwrap(),
        "next\n"
    );
}

#[test]
fn a_fast_forward_that_cannot_fast_forward_fails_and_changes_nothing() {
    let p = Pair::new();
    let tip = p.wt_commit("a", "theirs\n", "theirs");
    let ours = p.main_commit("c", "ours\n", "ours");
    assert!(p.sync(OpRequest::FastForward { to: tip }).is_err());
    assert_eq!(p.s.sh(&["rev-parse", "HEAD"]), ours);
}

#[test]
fn a_clean_pick_copies_the_commits_in_order() {
    let p = Pair::new();
    let one = p.wt_commit("b", "one\n", "first");
    let two = p.wt_commit("c", "two\n", "second");
    p.main_commit("d", "main\n", "main moved");
    let done = p.sync(OpRequest::CherryPick {
        oids: vec![one, two],
    });
    assert_eq!(done.unwrap(), OpOutcome::Done);
    assert_eq!(p.s.sh(&["log", "-2", "--format=%s"]), "second\nfirst");
    let root = p.s.root();
    let marks = cherry(&p.s.git, &root, "HEAD", "task").unwrap();
    assert!(marks.iter().all(|c| c.applied), "{marks:?}");
}

#[test]
fn a_conflicting_pick_stops_and_closing_it_leaves_a_resumable_sequence() {
    let p = Pair::new();
    let one = p.wt_commit("a", "theirs\n", "theirs");
    let two = p.wt_commit("b", "two\n", "second");
    p.main_commit("a", "ours\n", "ours");
    let out = p
        .sync(OpRequest::CherryPick {
            oids: vec![one, two],
        })
        .unwrap();
    let OpOutcome::Conflicted(files) = out else {
        panic!("{out:?}")
    };
    assert_eq!(files.len(), 1);
    let root = p.s.root();
    assert_eq!(
        head_state(&p.s.git, &root).unwrap(),
        HeadState::CherryPicking
    );
    std::fs::write(root.join("a"), "both\n").unwrap();
    p.s.sh(&["add", "a"]);
    p.s.sh(&["commit", "-q", "--no-edit"]);
    let head = head_state(&p.s.git, &root).unwrap();
    assert_eq!(
        head,
        HeadState::Sequencing {
            kind: SequenceKind::CherryPick,
            resumable: true
        }
    );
}

#[test]
fn a_sync_on_a_stale_head_or_with_bad_ids_is_refused_before_git() {
    let p = Pair::new();
    let tip = p.wt_commit("a", "next\n", "next");
    let root = p.s.root();
    let snap = snapshot(&p.s.git, &root, 1).unwrap();
    p.s.sh(&["checkout", "-q", "--detach"]);
    let req = OpRequest::FastForward { to: tip.clone() };
    let err = apply(&p.s.git, &root, &snap, &Pair::policy(), &req).unwrap_err();
    assert!(
        matches!(
            err,
            Error::NotAllowed {
                op: Op::Sync,
                head: HeadState::Detached { .. }
            }
        ),
        "{err:?}"
    );
    p.s.sh(&["checkout", "-q", "main"]);
    for req in [
        OpRequest::FastForward { to: "HEAD".into() },
        OpRequest::CherryPick { oids: vec![] },
        OpRequest::CherryPick {
            oids: vec![tip.clone(), "--abort".into()],
        },
    ] {
        assert!(matches!(p.sync(req), Err(Error::Invalid { .. })));
    }
    assert_ne!(p.s.sh(&["rev-parse", "HEAD"]), tip, "nothing ran");
}

#[test]
fn a_commit_empty_from_the_start_is_skipped_never_left_mid_pick() {
    let p = Pair::new();
    p.wt_sh(&["commit", "-q", "--allow-empty", "-m", "checkpoint"]);
    let empty = p.wt_sh(&["rev-parse", "HEAD"]);
    let real = p.wt_commit("b", "work\n", "work");
    p.main_commit("d", "main\n", "main moved");
    let root = p.s.root();
    assert!(is_empty(&p.s.git, &root, &empty).unwrap());
    assert!(!is_empty(&p.s.git, &root, &real).unwrap());
    let done = p.sync(OpRequest::CherryPick {
        oids: vec![empty.clone(), real],
    });
    assert_eq!(done.unwrap(), OpOutcome::Done);
    let head = head_state(&p.s.git, &root).unwrap();
    assert!(matches!(head, HeadState::OnBranch { .. }), "{head:?}");
    assert_eq!(std::fs::read_to_string(root.join("b")).unwrap(), "work\n");
    let alone = p.sync(OpRequest::CherryPick { oids: vec![empty] });
    assert_eq!(alone.unwrap(), OpOutcome::Done, "a lone empty pick too");
    let head = head_state(&p.s.git, &root).unwrap();
    assert!(matches!(head, HeadState::OnBranch { .. }), "{head:?}");
}

#[test]
fn patch_ids_pair_a_picked_commit_with_its_source() {
    let picked = parse_patch_ids(&fixture("sync/patch-id-picked.txt")).unwrap();
    let landed = parse_patch_ids(&fixture("sync/patch-id-landed.txt")).unwrap();
    assert_eq!(picked.len(), 2);
    assert_eq!(picked[0].1, PICKED);
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].0, picked[0].0, "the same patch");
    assert!(landed[0].1.starts_with("2cd4c55"));
    assert!(parse_patch_ids(b"zz 12\n").is_err());
    assert!(parse_patch_ids(b"").unwrap().is_empty());
}

#[test]
fn a_refused_pick_names_the_files_in_its_way() {
    let raw = String::from_utf8(fixture("sync/cherry-pick-untracked-stderr.txt")).unwrap();
    assert_eq!(in_the_way(&raw), ["b.txt"]);
    assert!(in_the_way("fatal: bad revision").is_empty());
}

#[test]
fn the_patch_ids_of_a_real_pick_match_and_an_empty_commit_has_none() {
    let p = Pair::new();
    let one = p.wt_commit("b", "work\n", "work");
    p.wt_sh(&["commit", "-q", "--allow-empty", "-m", "checkpoint"]);
    let empty = p.wt_sh(&["rev-parse", "HEAD"]);
    let before = p.main_commit("d", "main\n", "main moved");
    p.sync(OpRequest::CherryPick {
        oids: vec![one.clone()],
    })
    .unwrap();
    let root = p.s.root();
    let span = format!("{before}..HEAD");
    let landed = patch_ids(&p.s.git, &root, &[&span], true).unwrap();
    let sources = patch_ids(&p.s.git, &root, &[&one, &empty], false).unwrap();
    assert_eq!(sources.len(), 1, "the empty commit has no patch");
    assert_eq!(sources[0].1, one);
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].0, sources[0].0);
    assert!(patch_ids(&p.s.git, &root, &["--all"], true).is_err());
}

#[test]
fn a_sync_request_names_the_argv_it_runs() {
    let ff = OpRequest::FastForward { to: TIP.into() };
    let got = crate::ops::sync_argv(&ff).unwrap();
    assert_eq!(got, ["merge", "--ff-only", "--no-edit", TIP]);
    let pick = OpRequest::CherryPick {
        oids: vec![PICKED.into()],
    };
    let got = crate::ops::sync_argv(&pick).unwrap();
    let want = [
        "-c",
        "core.editor=true",
        "cherry-pick",
        "--empty=drop",
        PICKED,
    ];
    assert_eq!(got, want);
    assert_eq!(crate::ops::sync_argv(&OpRequest::Fetch), None);
}

#[test]
fn a_merge_base_of_an_unknown_revision_is_a_git_failure_with_its_argv() {
    let s = Scratch::new();
    let got = merge_base(&s.git, &s.root(), "no-such-branch", "HEAD");
    match got {
        Err(ReadError::Git(GitError::Failed { argv, code, .. })) => {
            assert_eq!(argv[0], "merge-base");
            assert_eq!(code, Some(128));
        }
        other => panic!("{other:?}"),
    }
}
