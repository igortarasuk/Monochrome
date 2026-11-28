#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use mono_git::ops::{Error, OpOutcome, OpRequest, Policy, apply};
use mono_git::run::Git;
use mono_git::snapshot::snapshot;
use mono_git::state::{Conflict, ConflictKind, HeadState, Op, Snapshot};

struct Env {
    _home: tempfile::TempDir,
    root: tempfile::TempDir,
    git: Git,
}

impl Env {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let git = isolated_git(home.path());
        let root = tempfile::tempdir().unwrap();
        Env {
            _home: home,
            root,
            git,
        }
    }
    fn repo(&self, name: &str) -> std::path::PathBuf {
        let d = self.root.path().join(name);
        std::fs::create_dir_all(&d).unwrap();
        init(&self.git, &d);
        std::fs::write(d.join("a"), "base\n").unwrap();
        commit_all(&self.git, &d, "base");
        d
    }
    fn snap(&self, d: &Path) -> Snapshot {
        snapshot(&self.git, d, 1).unwrap()
    }
    #[allow(
        clippy::needless_pass_by_value,
        reason = "callers build the request inline"
    )]
    fn do_(&self, d: &Path, policy: &Policy, req: OpRequest) -> Result<OpOutcome, Error> {
        apply(&self.git, d, &self.snap(d), policy, &req)
    }
    fn ok(&self, d: &Path, req: OpRequest) {
        assert_eq!(self.do_(d, &free(), req).unwrap(), OpOutcome::Done);
    }
    fn try_git(&self, d: &Path, argv: &[&str]) {
        let _ = self.git.raw(d, argv, Duration::from_secs(60));
    }
    fn out(&self, d: &Path, argv: &[&str]) -> String {
        let o = self.git.raw(d, argv, Duration::from_secs(60)).unwrap();
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    }
}

fn free() -> Policy {
    Policy {
        default_branch: "trunk".into(),
        direct_commits_allowed: false,
        remote: None,
    }
}

fn default_main(direct: bool) -> Policy {
    Policy {
        default_branch: "main".into(),
        direct_commits_allowed: direct,
        remote: None,
    }
}

fn stage(p: &[&str]) -> OpRequest {
    OpRequest::Stage {
        paths: p.iter().map(ToString::to_string).collect(),
    }
}

fn not_allowed(r: Result<OpOutcome, Error>, want: Op) {
    match r {
        Err(Error::NotAllowed { op, .. }) => assert_eq!(op, want),
        other => panic!("expected NotAllowed({want:?}), got {other:?}"),
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "callers build the request inline"
)]
fn invalid(r: Result<OpOutcome, Error>) {
    assert!(matches!(r, Err(Error::Invalid { .. })), "{r:?}");
}

#[test]
fn stage_unstage_and_commit_with_awkward_message() {
    let e = Env::new();
    let d = e.repo("r");
    e.ok(
        &d,
        OpRequest::CreateBranchForTask {
            name: "task/x".into(),
            from: None,
        },
    );
    std::fs::write(d.join("a"), "changed\n").unwrap();
    std::fs::write(d.join("-weird file"), "x\n").unwrap();
    e.ok(&d, stage(&["a", "-weird file"]));
    assert_eq!(e.snap(&d).staged.len(), 2);
    e.ok(
        &d,
        OpRequest::Unstage {
            paths: vec!["-weird file".into()],
        },
    );
    assert_eq!(e.snap(&d).staged.len(), 1);
    let msg = "subject $(touch pwned) `x` \"q\" 'q'\n\n# not a comment\nbody\n";
    e.ok(
        &d,
        OpRequest::Commit {
            message: msg.into(),
        },
    );
    assert_eq!(e.out(&d, &["log", "-1", "--format=%B"]), msg.trim());
    assert!(!d.join("pwned").exists());
    assert!(e.snap(&d).staged.is_empty());
}

#[test]
fn stage_treats_pathspec_magic_literally() {
    let e = Env::new();
    let d = e.repo("r");
    std::fs::write(d.join("a"), "changed\n").unwrap();
    let r = e.do_(&d, &free(), stage(&[":(glob)*"]));
    assert!(matches!(r, Err(Error::Git(_))), "{r:?}");
    assert!(e.snap(&d).staged.is_empty());
}

#[test]
fn commit_refusals() {
    let e = Env::new();
    let d = e.repo("r");
    not_allowed(
        e.do_(
            &d,
            &free(),
            OpRequest::Commit {
                message: "m".into(),
            },
        ),
        Op::Commit,
    );
    std::fs::write(d.join("a"), "changed\n").unwrap();
    e.ok(&d, stage(&["a"]));
    let on_default = default_main(false);
    not_allowed(
        e.do_(
            &d,
            &on_default,
            OpRequest::Commit {
                message: "m".into(),
            },
        ),
        Op::Commit,
    );
    let opted = default_main(true);
    invalid(e.do_(
        &d,
        &opted,
        OpRequest::Commit {
            message: "  \n".into(),
        },
    ));
    e.do_(
        &d,
        &opted,
        OpRequest::Commit {
            message: "m".into(),
        },
    )
    .unwrap();
}

#[test]
fn validation_rejects_before_git() {
    let e = Env::new();
    let d = e.repo("r");
    for name in [
        "", "-x", "--detach", "a b", "a..b", "x.lock", "@{-1}", "a~1",
    ] {
        invalid(e.do_(
            &d,
            &free(),
            OpRequest::CreateBranchForTask {
                name: name.into(),
                from: None,
            },
        ));
        invalid(e.do_(&d, &free(), OpRequest::SwitchBranch { name: name.into() }));
    }
    invalid(e.do_(
        &d,
        &free(),
        OpRequest::CreateBranchForTask {
            name: "ok".into(),
            from: Some("--orphan".into()),
        },
    ));
    invalid(e.do_(&d, &free(), stage(&[])));
    invalid(e.do_(
        &d,
        &free(),
        OpRequest::Unstage {
            paths: vec![String::new()],
        },
    ));
    invalid(e.do_(
        &d,
        &free(),
        OpRequest::Push {
            remote: "--receive-pack=x".into(),
            confirmed: false,
        },
    ));
    not_allowed(
        e.do_(
            &d,
            &free(),
            OpRequest::Pull {
                remote: Some("-o".into()),
            },
        ),
        Op::Pull,
    );
    assert_eq!(e.out(&d, &["branch", "--show-current"]), "main");
}

#[test]
fn create_and_switch_branch() {
    let e = Env::new();
    let d = e.repo("r");
    e.ok(
        &d,
        OpRequest::CreateBranchForTask {
            name: "task/one".into(),
            from: None,
        },
    );
    assert_eq!(e.out(&d, &["branch", "--show-current"]), "task/one");
    e.ok(
        &d,
        OpRequest::SwitchBranch {
            name: "main".into(),
        },
    );
    e.ok(
        &d,
        OpRequest::CreateBranchForTask {
            name: "task/two".into(),
            from: Some("main".into()),
        },
    );
    assert_eq!(e.out(&d, &["branch", "--show-current"]), "task/two");
    let r = e.do_(
        &d,
        &free(),
        OpRequest::CreateBranchForTask {
            name: "main".into(),
            from: None,
        },
    );
    assert!(matches!(r, Err(Error::Git(_))), "{r:?}");
    let r = e.do_(
        &d,
        &free(),
        OpRequest::SwitchBranch {
            name: "nope".into(),
        },
    );
    assert!(matches!(r, Err(Error::Git(_))), "{r:?}");
}

#[test]
fn detached_head_checkout_and_branch() {
    let e = Env::new();
    let d = e.repo("r");
    e.ok(
        &d,
        OpRequest::CreateBranchForTask {
            name: "t".into(),
            from: None,
        },
    );
    e.out(&d, &["checkout", "-q", "--detach"]);
    assert!(matches!(e.snap(&d).head, HeadState::Detached { .. }));
    not_allowed(e.do_(&d, &free(), stage(&["a"])), Op::Stage);
    not_allowed(
        e.do_(
            &d,
            &free(),
            OpRequest::SwitchBranch {
                name: "main".into(),
            },
        ),
        Op::SwitchBranch,
    );
    e.ok(
        &d,
        OpRequest::Checkout {
            target: "main".into(),
        },
    );
    assert_eq!(e.out(&d, &["branch", "--show-current"]), "main");
    e.out(&d, &["checkout", "-q", "--detach"]);
    e.ok(
        &d,
        OpRequest::CreateBranchForTask {
            name: "rescue".into(),
            from: None,
        },
    );
    assert_eq!(e.out(&d, &["branch", "--show-current"]), "rescue");
    invalid({
        e.out(&d, &["checkout", "-q", "--detach"]);
        e.do_(
            &d,
            &free(),
            OpRequest::Checkout {
                target: "--force".into(),
            },
        )
    });
}

#[test]
fn push_and_pull_against_local_bare_remote() {
    let e = Env::new();
    let bare = e.root.path().join("remote.git");
    std::fs::create_dir(&bare).unwrap();
    e.out(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let a = e.repo("a");
    e.out(&a, &["remote", "add", "origin", bare.to_str().unwrap()]);
    e.ok(
        &a,
        OpRequest::Push {
            remote: "origin".into(),
            confirmed: false,
        },
    );
    assert_eq!(
        e.out(&bare, &["rev-parse", "main"]),
        e.out(&a, &["rev-parse", "HEAD"])
    );

    let b = e.root.path().join("b");
    e.out(e.root.path(), &["clone", "-q", bare.to_str().unwrap(), "b"]);
    std::fs::write(b.join("new"), "n\n").unwrap();
    commit_all(&e.git, &b, "from b");
    e.out(&b, &["push", "-q"]);
    e.ok(&a, OpRequest::Pull { remote: None });
    assert!(a.join("new").exists());

    std::fs::write(a.join("x"), "1\n").unwrap();
    commit_all(&e.git, &a, "a side");
    std::fs::write(b.join("y"), "2\n").unwrap();
    commit_all(&e.git, &b, "b side");
    e.out(&b, &["push", "-q"]);
    let r = e.do_(
        &a,
        &free(),
        OpRequest::Pull {
            remote: Some("origin".into()),
        },
    );
    assert!(matches!(r, Err(Error::Git(_))), "{r:?}");
    assert!(!matches!(e.snap(&a).head, HeadState::Merging { .. }));
    invalid(e.do_(
        &a,
        &free(),
        OpRequest::Pull {
            remote: Some("-o".into()),
        },
    ));
}

fn tracked(e: &Env) -> (std::path::PathBuf, std::path::PathBuf) {
    let bare = e.root.path().join("remote.git");
    std::fs::create_dir(&bare).unwrap();
    e.out(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let a = e.repo("a");
    e.out(&a, &["remote", "add", "origin", bare.to_str().unwrap()]);
    e.ok(
        &a,
        OpRequest::Push {
            remote: "origin".into(),
            confirmed: false,
        },
    );
    (bare, a)
}

#[test]
fn fetch_updates_remote_branches_and_leaves_the_work_tree() {
    let e = Env::new();
    let (bare, a) = tracked(&e);
    let b = e.root.path().join("b");
    e.out(e.root.path(), &["clone", "-q", bare.to_str().unwrap(), "b"]);
    std::fs::write(b.join("new"), "n\n").unwrap();
    commit_all(&e.git, &b, "from b");
    e.out(&b, &["push", "-q"]);
    e.out(&b, &["push", "-q", "origin", "HEAD:refs/heads/side"]);
    assert_eq!(e.snap(&a).behind, 0, "not fetched yet");
    let r = e.do_(&a, &default_main(false), OpRequest::Fetch).unwrap();
    assert_eq!(r, OpOutcome::Done);
    let s = e.snap(&a);
    assert_eq!((s.ahead, s.behind), (0, 1));
    assert!(!a.join("new").exists(), "the work tree is untouched");
    assert_eq!(
        e.out(&a, &["rev-parse", "origin/side"]),
        e.out(&b, &["rev-parse", "HEAD"])
    );
    e.out(&b, &["push", "-q", "origin", "--delete", "side"]);
    e.ok(&a, OpRequest::Fetch);
    assert_eq!(e.out(&a, &["branch", "-r", "--list", "origin/side"]), "");
    e.ok(&a, OpRequest::Pull { remote: None });
    assert!(a.join("new").exists());
    assert_eq!(e.snap(&a).behind, 0);
}

#[test]
fn pull_is_refused_without_an_upstream_or_when_it_is_gone() {
    let e = Env::new();
    let (bare, a) = tracked(&e);
    e.out(&a, &["switch", "-q", "-c", "feat"]);
    not_allowed(
        e.do_(&a, &free(), OpRequest::Pull { remote: None }),
        Op::Pull,
    );
    e.ok(
        &a,
        OpRequest::Push {
            remote: "origin".into(),
            confirmed: false,
        },
    );
    assert!(e.snap(&a).allowed(false, false).contains(&Op::Pull));
    e.out(&bare, &["branch", "-D", "feat"]);
    e.ok(&a, OpRequest::Fetch);
    let s = e.snap(&a);
    assert!(s.upstream_gone, "{s:?}");
    not_allowed(
        e.do_(&a, &free(), OpRequest::Pull { remote: None }),
        Op::Pull,
    );
}

#[test]
fn fetch_mid_rebase_leaves_the_rebase_alone() {
    let e = Env::new();
    let d = e.repo("r");
    conflicting_rebase(&e, &d);
    let before = e.snap(&d).head;
    assert!(matches!(before, HeadState::Rebasing { .. }));
    e.ok(&d, OpRequest::Fetch);
    assert_eq!(e.snap(&d).head, before);
    not_allowed(
        e.do_(&d, &free(), OpRequest::Pull { remote: None }),
        Op::Pull,
    );
}

#[test]
fn push_refused_without_a_remote_is_a_git_error() {
    let e = Env::new();
    let d = e.repo("r");
    let r = e.do_(
        &d,
        &free(),
        OpRequest::Push {
            remote: "origin".into(),
            confirmed: false,
        },
    );
    assert!(matches!(r, Err(Error::Git(_))), "{r:?}");
}

fn conflicting_rebase(e: &Env, d: &Path) {
    e.out(d, &["switch", "-q", "-c", "feature"]);
    std::fs::write(d.join("a"), "feature\n").unwrap();
    commit_all(&e.git, d, "feature change");
    e.out(d, &["switch", "-q", "main"]);
    std::fs::write(d.join("a"), "main\n").unwrap();
    commit_all(&e.git, d, "main change");
    e.out(d, &["switch", "-q", "feature"]);
    e.try_git(d, &["rebase", "main"]);
}

#[test]
fn rebase_conflict_resolve_continue() {
    let e = Env::new();
    let d = e.repo("r");
    conflicting_rebase(&e, &d);
    let s = e.snap(&d);
    assert!(matches!(s.head, HeadState::Rebasing { .. }));
    not_allowed(
        apply(&e.git, &d, &s, &free(), &OpRequest::RebaseContinue),
        Op::RebaseContinue,
    );
    not_allowed(
        apply(
            &e.git,
            &d,
            &s,
            &free(),
            &OpRequest::Commit {
                message: "m".into(),
            },
        ),
        Op::Commit,
    );
    not_allowed(
        apply(&e.git, &d, &s, &free(), &OpRequest::MergeAbort),
        Op::MergeAbort,
    );
    assert_eq!(
        apply(&e.git, &d, &s, &free(), &OpRequest::ResolveConflicts).unwrap(),
        OpOutcome::Conflicted(vec![Conflict {
            path: "a".into(),
            kind: ConflictKind::BothModified
        }])
    );
    std::fs::write(d.join("a"), "resolved\n").unwrap();
    e.ok(&d, stage(&["a"]));
    e.ok(&d, OpRequest::RebaseContinue);
    assert!(matches!(e.snap(&d).head, HeadState::OnBranch { .. }));
    assert_eq!(e.out(&d, &["show", "HEAD:a"]), "resolved");
    assert_eq!(e.out(&d, &["log", "-1", "--format=%s"]), "feature change");
}

#[test]
fn rebase_skip_and_abort() {
    let e = Env::new();
    let d = e.repo("r");
    conflicting_rebase(&e, &d);
    e.out(&d, &["checkout", "--ours", "a"]);
    e.ok(&d, stage(&["a"]));
    e.ok(&d, OpRequest::RebaseSkip);
    assert!(matches!(e.snap(&d).head, HeadState::OnBranch { .. }));
    assert_eq!(e.out(&d, &["log", "-1", "--format=%s"]), "main change");

    let d2 = e.repo("r2");
    conflicting_rebase(&e, &d2);
    let before = e.out(&d2, &["rev-parse", "feature"]);
    e.ok(&d2, OpRequest::RebaseAbort);
    assert!(matches!(e.snap(&d2).head, HeadState::OnBranch { .. }));
    assert_eq!(e.out(&d2, &["rev-parse", "feature"]), before);
}

fn conflicting_merge(e: &Env, d: &Path) {
    e.out(d, &["switch", "-q", "-c", "feature"]);
    std::fs::write(d.join("a"), "feature\n").unwrap();
    commit_all(&e.git, d, "feature change");
    e.out(d, &["switch", "-q", "main"]);
    std::fs::write(d.join("a"), "main\n").unwrap();
    commit_all(&e.git, d, "main change");
    e.try_git(d, &["merge", "feature"]);
}

#[test]
fn merge_continue_needs_resolution_and_opens_no_editor() {
    let e = Env::new();
    let d = e.repo("r");
    conflicting_merge(&e, &d);
    let s = e.snap(&d);
    assert!(matches!(s.head, HeadState::Merging { .. }));
    not_allowed(
        apply(&e.git, &d, &s, &free(), &OpRequest::MergeContinue),
        Op::MergeContinue,
    );
    assert_eq!(
        apply(&e.git, &d, &s, &free(), &OpRequest::ResolveConflicts).unwrap(),
        OpOutcome::Conflicted(vec![Conflict {
            path: "a".into(),
            kind: ConflictKind::BothModified
        }])
    );
    std::fs::write(d.join("a"), "both\n").unwrap();
    e.ok(&d, stage(&["a"]));
    let git = e
        .git
        .clone()
        .with_env("GIT_EDITOR", "false")
        .with_env("EDITOR", "false");
    let s = snapshot(&git, &d, 2).unwrap();
    apply(&git, &d, &s, &free(), &OpRequest::MergeContinue).unwrap();
    assert!(matches!(e.snap(&d).head, HeadState::OnBranch { .. }));
    assert_eq!(e.out(&d, &["show", "HEAD:a"]), "both");
}

#[test]
fn merge_abort_restores_branch() {
    let e = Env::new();
    let d = e.repo("r");
    conflicting_merge(&e, &d);
    let before = e.out(&d, &["rev-parse", "HEAD"]);
    e.ok(&d, OpRequest::MergeAbort);
    assert!(matches!(e.snap(&d).head, HeadState::OnBranch { .. }));
    assert_eq!(e.out(&d, &["rev-parse", "HEAD"]), before);
    not_allowed(e.do_(&d, &free(), OpRequest::MergeAbort), Op::MergeAbort);
    not_allowed(e.do_(&d, &free(), OpRequest::RebaseAbort), Op::RebaseAbort);
    not_allowed(
        e.do_(&d, &free(), OpRequest::ResolveConflicts),
        Op::ResolveConflicts,
    );
}

#[test]
fn payload_maps_to_its_own_op() {
    assert_eq!(OpRequest::Pull { remote: None }.op(), Op::Pull);
    assert_eq!(stage(&["a"]).op(), Op::Stage);
    assert_eq!(OpRequest::Fetch.op(), Op::Fetch);
}

#[test]
fn rebase_over_two_conflicting_steps() {
    let e = Env::new();
    let d = e.repo("r");
    e.out(&d, &["switch", "-q", "-c", "feature"]);
    for (n, c) in [("f1", "one"), ("f2", "two")] {
        std::fs::write(d.join("a"), format!("{n}\n")).unwrap();
        commit_all(&e.git, &d, c);
    }
    e.out(&d, &["switch", "-q", "main"]);
    std::fs::write(d.join("a"), "main\n").unwrap();
    commit_all(&e.git, &d, "main change");
    e.out(&d, &["switch", "-q", "feature"]);
    e.try_git(&d, &["rebase", "main"]);

    std::fs::write(d.join("a"), "r1\n").unwrap();
    e.ok(&d, stage(&["a"]));
    let out = e.do_(&d, &free(), OpRequest::RebaseContinue).unwrap();
    assert_eq!(
        out,
        OpOutcome::Conflicted(vec![Conflict {
            path: "a".into(),
            kind: ConflictKind::BothModified
        }])
    );
    assert!(matches!(e.snap(&d).head, HeadState::Rebasing { .. }));

    std::fs::write(d.join("a"), "r2\n").unwrap();
    e.ok(&d, stage(&["a"]));
    e.ok(&d, OpRequest::RebaseContinue);
    assert!(matches!(e.snap(&d).head, HeadState::OnBranch { .. }));
    assert_eq!(e.out(&d, &["show", "HEAD:a"]), "r2");
    assert_eq!(e.out(&d, &["log", "-2", "--format=%s"]), "two\none");
}

#[test]
fn skip_is_offered_while_conflicted() {
    let e = Env::new();
    let d = e.repo("r");
    conflicting_rebase(&e, &d);
    assert!(!e.snap(&d).conflicted.is_empty());
    e.ok(&d, OpRequest::RebaseSkip);
    assert!(matches!(e.snap(&d).head, HeadState::OnBranch { .. }));
}

#[test]
fn unstaging_a_rename_leaves_nothing_behind() {
    let e = Env::new();
    let d = e.repo("r");
    e.out(&d, &["mv", "a", "b"]);
    let s = e.snap(&d);
    assert_eq!(s.staged.len(), 1, "{s:?}");
    assert_eq!(s.staged[0].from.as_deref(), Some("a"));
    e.ok(
        &d,
        OpRequest::Unstage {
            paths: vec!["b".into()],
        },
    );
    let s = e.snap(&d);
    assert!(s.staged.is_empty(), "{s:?}");
}

#[test]
fn stale_snapshot_is_refused() {
    let e = Env::new();
    let d = e.repo("r");
    let before = e.snap(&d);
    e.out(&d, &["switch", "-q", "-c", "other"]);
    let r = apply(
        &e.git,
        &d,
        &before,
        &free(),
        &OpRequest::SwitchBranch {
            name: "main".into(),
        },
    );
    match r {
        Err(Error::NotAllowed {
            head: HeadState::OnBranch { name },
            ..
        }) => {
            assert_eq!(name, "other");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(e.out(&d, &["branch", "--show-current"]), "other");
}

#[test]
fn default_branch_is_derived_from_head_not_a_flag() {
    let e = Env::new();
    let bare = e.root.path().join("remote.git");
    std::fs::create_dir(&bare).unwrap();
    e.out(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let d = e.repo("r");
    e.out(&d, &["remote", "add", "origin", bare.to_str().unwrap()]);
    let push = || OpRequest::Push {
        remote: "origin".into(),
        confirmed: false,
    };
    not_allowed(e.do_(&d, &default_main(false), push()), Op::Push);
    let r = e.do_(&d, &default_main(true), push());
    assert!(matches!(r, Err(Error::ConfirmRequired)), "{r:?}");
    let confirmed = OpRequest::Push {
        remote: "origin".into(),
        confirmed: true,
    };
    e.do_(&d, &default_main(true), confirmed).unwrap();
    e.ok(
        &d,
        OpRequest::CreateBranchForTask {
            name: "task/p".into(),
            from: None,
        },
    );
    e.do_(&d, &default_main(false), push()).unwrap();
    assert_eq!(
        e.out(&bare, &["rev-parse", "task/p"]),
        e.out(&d, &["rev-parse", "HEAD"])
    );
}

fn diverged(e: &Env, d: &Path) -> String {
    e.out(d, &["switch", "-q", "-c", "feature"]);
    std::fs::write(d.join("a"), "feature\n").unwrap();
    commit_all(&e.git, d, "feature change");
    let pick = e.out(d, &["rev-parse", "HEAD"]);
    e.out(d, &["switch", "-q", "main"]);
    std::fs::write(d.join("a"), "main\n").unwrap();
    commit_all(&e.git, d, "main change");
    pick
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "callers build the request inline"
)]
fn assert_aborts(e: &Env, d: &Path, state: HeadState, head: &str, req: OpRequest) {
    let before = e.snap(d);
    assert_eq!(before.head, state);
    e.ok(d, req);
    let after = e.snap(d);
    assert_eq!(
        after.head,
        HeadState::OnBranch {
            name: "main".into()
        }
    );
    assert!(after.conflicted.is_empty());
    assert_eq!(e.out(d, &["rev-parse", "HEAD"]), head);
}

#[test]
fn am_abort_restores_branch() {
    let e = Env::new();
    let d = e.repo("r");
    let feature = diverged(&e, &d);
    let patch = e.out(&d, &["format-patch", "-1", "--stdout", &feature]);
    let pf = e.root.path().join("p.patch");
    std::fs::write(&pf, format!("{patch}\n")).unwrap();
    let head = e.out(&d, &["rev-parse", "HEAD"]);
    e.try_git(&d, &["am", pf.to_str().unwrap()]);
    assert_aborts(&e, &d, HeadState::Applying, &head, OpRequest::AmAbort);
}

#[test]
fn cherry_pick_abort_restores_branch() {
    let e = Env::new();
    let d = e.repo("r");
    let feature = diverged(&e, &d);
    let head = e.out(&d, &["rev-parse", "HEAD"]);
    e.try_git(&d, &["cherry-pick", &feature]);
    let s = e.snap(&d);
    assert!(!s.conflicted.is_empty());
    assert_aborts(
        &e,
        &d,
        HeadState::CherryPicking,
        &head,
        OpRequest::CherryPickAbort,
    );
}

#[test]
fn revert_abort_restores_branch() {
    let e = Env::new();
    let d = e.repo("r");
    std::fs::write(d.join("a"), "one\n").unwrap();
    commit_all(&e.git, &d, "one");
    let one = e.out(&d, &["rev-parse", "HEAD"]);
    std::fs::write(d.join("a"), "two\n").unwrap();
    commit_all(&e.git, &d, "two");
    let head = e.out(&d, &["rev-parse", "HEAD"]);
    e.try_git(&d, &["revert", "--no-edit", &one]);
    assert!(!e.snap(&d).conflicted.is_empty());
    assert_aborts(&e, &d, HeadState::Reverting, &head, OpRequest::RevertAbort);
}

#[test]
fn bisect_reset_restores_branch() {
    let e = Env::new();
    let d = e.repo("r");
    let first = e.out(&d, &["rev-parse", "HEAD"]);
    for n in 1..=3 {
        std::fs::write(d.join("a"), format!("{n}\n")).unwrap();
        commit_all(&e.git, &d, &format!("c{n}"));
    }
    let head = e.out(&d, &["rev-parse", "HEAD"]);
    e.out(&d, &["bisect", "start"]);
    e.out(&d, &["bisect", "bad", "HEAD"]);
    e.out(&d, &["bisect", "good", &first]);
    assert_ne!(e.out(&d, &["rev-parse", "HEAD"]), head);
    assert_aborts(&e, &d, HeadState::Bisecting, &head, OpRequest::BisectReset);
}

#[test]
fn abort_ops_are_refused_on_a_branch() {
    let e = Env::new();
    let d = e.repo("r");
    for req in [
        OpRequest::AmAbort,
        OpRequest::CherryPickAbort,
        OpRequest::CherryPickContinue,
        OpRequest::RevertAbort,
        OpRequest::RevertContinue,
        OpRequest::BisectReset,
    ] {
        let op = req.op();
        not_allowed(e.do_(&d, &free(), req), op);
    }
}

#[test]
fn a_push_from_the_default_branch_needs_the_flag_any_other_branch_does_not() {
    let e = Env::new();
    let bare = e.root.path().join("remote.git");
    std::fs::create_dir(&bare).unwrap();
    e.out(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let d = e.repo("r");
    e.out(&d, &["remote", "add", "origin", bare.to_str().unwrap()]);
    let push = |confirmed| OpRequest::Push {
        remote: "origin".into(),
        confirmed,
    };
    let r = e.do_(&d, &default_main(true), push(false));
    assert!(matches!(r, Err(Error::ConfirmRequired)), "{r:?}");
    assert!(
        e.git
            .raw(&bare, &["rev-parse", "main"], Duration::from_secs(10))
            .is_err(),
        "nothing was pushed"
    );
    e.do_(&d, &default_main(true), push(true)).unwrap();
    assert_eq!(
        e.out(&bare, &["rev-parse", "main"]),
        e.out(&d, &["rev-parse", "HEAD"])
    );
    not_allowed(e.do_(&d, &default_main(false), push(true)), Op::Push);
    let fresh = e.root.path().join("fresh.git");
    std::fs::create_dir(&fresh).unwrap();
    e.out(&fresh, &["init", "-q", "--bare", "-b", "main"]);
    let d2 = e.repo("r2");
    e.out(&d2, &["remote", "add", "origin", fresh.to_str().unwrap()]);
    e.out(&d2, &["switch", "-q", "-c", "feat"]);
    let r = e.do_(&d2, &default_main(false), push(false));
    assert_eq!(r.unwrap(), OpOutcome::Done);
    assert_eq!(
        e.out(&fresh, &["rev-parse", "feat"]),
        e.out(&d2, &["rev-parse", "HEAD"])
    );
}

#[test]
fn a_merged_branch_checked_out_in_a_worktree_is_not_deleted() {
    let e = Env::new();
    let d = e.repo("r");
    let wt = e.root.path().join("0a0b0c0d");
    let at = wt.to_str().unwrap().to_owned();
    e.out(
        &d,
        &[
            "worktree",
            "add",
            "-q",
            "--no-track",
            "-b",
            "mc/0a0b0c0d",
            &at,
        ],
    );
    let oid = e.out(&d, &["rev-parse", "mc/0a0b0c0d"]);
    let req = OpRequest::DeleteMergedBranch {
        name: "mc/0a0b0c0d".into(),
        oid: oid.clone(),
    };
    let why = reason(e.do_(&d, &default_main(true), req));
    assert!(
        why.contains("checked out at") && why.contains("0a0b0c0d"),
        "{why}"
    );
    assert_eq!(
        e.out(&d, &["rev-parse", "mc/0a0b0c0d"]),
        oid,
        "the ref stays"
    );
    assert_eq!(
        e.out(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "mc/0a0b0c0d"
    );
    e.out(&d, &["worktree", "remove", &at]);
    let req = OpRequest::DeleteMergedBranch {
        name: "mc/0a0b0c0d".into(),
        oid,
    };
    let done = e.do_(&d, &default_main(true), req).unwrap();
    assert_eq!(done, OpOutcome::Done);
    assert_eq!(
        e.out(&d, &["branch", "--list", "mc/*"]),
        "",
        "free: deleted"
    );
}

#[test]
fn deleting_a_branch_when_merged_cannot_be_told_is_refused() {
    let e = Env::new();
    let d = e.repo("r");
    e.out(&d, &["branch", "old"]);
    let oid = e.out(&d, &["rev-parse", "old"]);
    let gone = Policy {
        default_branch: "no-such-branch".into(),
        direct_commits_allowed: true,
        remote: None,
    };
    let r = e.do_(
        &d,
        &gone,
        OpRequest::DeleteMergedBranch {
            name: "old".into(),
            oid,
        },
    );
    assert!(
        matches!(&r, Err(Error::Invalid { reason, .. }) if reason.contains("cannot tell")),
        "{r:?}"
    );
}

#[test]
fn a_merge_started_on_a_detached_head_merges_into_head() {
    let e = Env::new();
    let d = e.repo("r");
    e.out(&d, &["switch", "-q", "-c", "side"]);
    std::fs::write(d.join("a"), "side\n").unwrap();
    commit_all(&e.git, &d, "side");
    e.out(&d, &["switch", "-q", "--detach", "main"]);
    std::fs::write(d.join("a"), "detached\n").unwrap();
    commit_all(&e.git, &d, "detached");
    e.try_git(&d, &["merge", "side"]);
    assert_eq!(
        e.snap(&d).head,
        HeadState::Merging {
            into: "HEAD".into()
        }
    );
}

fn discard(p: &[&str]) -> OpRequest {
    OpRequest::Discard {
        paths: p.iter().map(ToString::to_string).collect(),
    }
}

fn reason(r: Result<OpOutcome, Error>) -> String {
    match r {
        Err(Error::Invalid { reason, .. }) => reason,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn discard_restores_tracked_files_and_deletes_untracked_ones_only() {
    let e = Env::new();
    let d = e.repo("r");
    std::fs::write(d.join("b"), "keep\n").unwrap();
    std::fs::write(d.join(".gitignore"), "*.log\n").unwrap();
    commit_all(&e.git, &d, "more");
    std::fs::write(d.join("a"), "changed\n").unwrap();
    std::fs::remove_file(d.join("b")).unwrap();
    std::fs::create_dir(d.join("credentials")).unwrap();
    std::fs::write(d.join("credentials/stats"), "secret\n").unwrap();
    std::fs::write(d.join("credentials/run.log"), "ignored\n").unwrap();
    std::fs::write(d.join("other.txt"), "left alone\n").unwrap();
    e.ok(&d, discard(&["a", "b", "credentials/stats"]));
    assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "base\n");
    assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "keep\n");
    assert!(!d.join("credentials/stats").exists());
    assert!(d.join("credentials/run.log").exists(), "ignored files stay");
    let s = e.snap(&d);
    assert_eq!(s.untracked, ["other.txt"], "{s:?}");
    assert!(s.unstaged.is_empty() && s.staged.is_empty(), "{s:?}");
}

#[test]
fn discard_keeps_what_is_staged_of_a_file() {
    let e = Env::new();
    let d = e.repo("r");
    std::fs::write(d.join("a"), "staged\n").unwrap();
    e.ok(&d, stage(&["a"]));
    std::fs::write(d.join("a"), "staged\nand more\n").unwrap();
    e.ok(&d, discard(&["a"]));
    assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "staged\n");
    let s = e.snap(&d);
    assert_eq!(s.staged.len(), 1, "{s:?}");
    assert!(s.unstaged.is_empty(), "{s:?}");
}

#[test]
fn discard_refuses_staged_clean_conflicted_and_changed_paths() {
    let e = Env::new();
    let d = e.repo("r");
    std::fs::write(d.join("a"), "staged\n").unwrap();
    e.ok(&d, stage(&["a"]));
    let why = reason(e.do_(&d, &free(), discard(&["a"])));
    assert!(why.contains("unstage it first"), "{why}");
    let why = reason(e.do_(&d, &free(), discard(&["nothing"])));
    assert!(why.contains("no change"), "{why}");
    std::fs::write(d.join("x"), "new\n").unwrap();
    let why = reason(e.do_(&d, &free(), discard(&[":(glob)*"])));
    assert!(why.contains("no change"), "{why}");
    assert!(d.join("x").exists());
    let before = e.snap(&d);
    e.ok(&d, stage(&["x"]));
    let r = apply(&e.git, &d, &before, &free(), &discard(&["x"]));
    assert!(reason(r).contains("changed since it was read"));
    assert!(d.join("x").exists());
    invalid(e.do_(&d, &free(), discard(&[])));
}

#[test]
fn discard_refuses_a_conflicted_file_and_a_detached_head() {
    let e = Env::new();
    let d = e.repo("r");
    conflicting_merge(&e, &d);
    let s = e.snap(&d);
    let path = s.conflicted[0].path.clone();
    let why = reason(e.do_(&d, &free(), discard(&[path.as_str()])));
    assert!(why.contains("resolve it first"), "{why}");
    e.ok(&d, OpRequest::MergeAbort);
    e.out(&d, &["switch", "-q", "--detach"]);
    std::fs::write(d.join("a"), "changed\n").unwrap();
    not_allowed(e.do_(&d, &free(), discard(&["a"])), Op::Discard);
    assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "changed\n");
}

#[test]
fn amend_replaces_the_head_commit_and_follows_the_push_rule() {
    let e = Env::new();
    let d = e.repo("r");
    let count = |e: &Env| e.out(&d, &["rev-list", "--count", "HEAD"]);
    let before = count(&e);
    std::fs::write(d.join("a"), "amended\n").unwrap();
    e.ok(&d, stage(&["a"]));
    e.ok(
        &d,
        OpRequest::Amend {
            message: "Reworded".into(),
        },
    );
    assert_eq!(count(&e), before);
    assert_eq!(e.out(&d, &["log", "-1", "--format=%s"]), "Reworded");
    assert!(e.snap(&d).staged.is_empty());
    let branch = e.out(&d, &["branch", "--show-current"]);
    let read_only = Policy {
        default_branch: branch,
        ..default_main(false)
    };
    let r = e.do_(
        &d,
        &read_only,
        OpRequest::Amend {
            message: "Again".into(),
        },
    );
    not_allowed(r, Op::Amend);
    invalid(e.do_(
        &d,
        &free(),
        OpRequest::Amend {
            message: " \n".into(),
        },
    ));
}

#[test]
fn amend_is_refused_on_a_branch_with_no_commit_of_its_own() {
    let e = Env::new();
    let d = e.repo("r");
    e.ok(
        &d,
        OpRequest::CreateBranchForTask {
            name: "task/x".into(),
            from: None,
        },
    );
    std::fs::write(d.join("a"), "more\n").unwrap();
    e.ok(&d, stage(&["a"]));
    let main_tip = e.out(&d, &["rev-parse", "main"]);
    let r = e.do_(
        &d,
        &default_main(false),
        OpRequest::Amend {
            message: "Rewrites main".into(),
        },
    );
    let why = reason(r);
    assert!(why.contains("no commit of its own"), "{why}");
    assert_eq!(e.out(&d, &["rev-parse", "main"]), main_tip);
    assert_eq!(e.out(&d, &["rev-parse", "HEAD"]), main_tip);
}

#[test]
fn amend_is_not_offered_once_the_head_commit_is_pushed() {
    let e = Env::new();
    let d = e.repo("r");
    let bare = e.root.path().join("remote.git");
    std::fs::create_dir_all(&bare).unwrap();
    e.out(&bare, &["init", "-q", "--bare", "-b", "main"]);
    e.out(&d, &["remote", "add", "origin", bare.to_str().unwrap()]);
    e.ok(
        &d,
        OpRequest::CreateBranchForTask {
            name: "task/x".into(),
            from: None,
        },
    );
    std::fs::write(d.join("a"), "own\n").unwrap();
    commit_all(&e.git, &d, "own");
    std::fs::write(d.join("a"), "own, again\n").unwrap();
    e.ok(&d, stage(&["a"]));
    let amend = || OpRequest::Amend {
        message: "Reworded".into(),
    };
    assert!(e.snap(&d).allowed(false, false).contains(&Op::Amend));
    e.out(&d, &["push", "-q", "-u", "origin", "task/x"]);
    not_allowed(e.do_(&d, &default_main(false), amend()), Op::Amend);
}

#[test]
fn discard_refuses_a_file_written_after_it_was_read() {
    let e = Env::new();
    let d = e.repo("r");
    std::fs::write(d.join("a"), "changed\n").unwrap();
    let before = e.snap(&d);
    std::fs::write(d.join("a"), "changed, and an agent kept writing\n").unwrap();
    let r = apply(&e.git, &d, &before, &free(), &discard(&["a"]));
    assert!(reason(r).contains("changed since it was read"));
    assert_eq!(
        std::fs::read_to_string(d.join("a")).unwrap(),
        "changed, and an agent kept writing\n"
    );
}

#[test]
fn discard_refuses_a_nested_repository_and_a_submodule() {
    let e = Env::new();
    let d = e.repo("r");
    let nested = d.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    init(&e.git, &nested);
    std::fs::write(nested.join("f"), "x\n").unwrap();
    commit_all(&e.git, &nested, "inner");
    let why = reason(e.do_(&d, &free(), discard(&["nested/"])));
    assert!(why.contains("repository"), "{why}");
    assert!(nested.join("f").exists());

    let sub = e.root.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    init(&e.git, &sub);
    std::fs::write(sub.join("f"), "x\n").unwrap();
    commit_all(&e.git, &sub, "inner");
    let d2 = e.repo("r2");
    e.out(
        &d2,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub.to_str().unwrap(),
            "vendor",
        ],
    );
    commit_all(&e.git, &d2, "add submodule");
    std::fs::write(d2.join("vendor/f"), "edited\n").unwrap();
    commit_all(&e.git, &d2.join("vendor"), "inner two");
    let s = e.snap(&d2);
    assert!(s.unstaged.iter().any(|c| c.path == "vendor"), "{s:?}");
    let why = reason(e.do_(&d2, &free(), discard(&["vendor"])));
    assert!(why.contains("submodule"), "{why}");
}

#[test]
fn discard_all_leaves_a_nested_repository_and_a_submodule_and_names_them() {
    let e = Env::new();
    let sub = e.root.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    init(&e.git, &sub);
    std::fs::write(sub.join("f"), "x\n").unwrap();
    commit_all(&e.git, &sub, "inner");
    let d = e.repo("r");
    e.out(
        &d,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub.to_str().unwrap(),
            "vendor",
        ],
    );
    commit_all(&e.git, &d, "add submodule");
    std::fs::write(d.join("vendor/f"), "edited\n").unwrap();
    commit_all(&e.git, &d.join("vendor"), "inner two");
    let nested = d.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    init(&e.git, &nested);
    std::fs::write(nested.join("f"), "x\n").unwrap();
    commit_all(&e.git, &nested, "inner");
    std::fs::write(d.join("a"), "changed\n").unwrap();
    std::fs::write(d.join("loose.txt"), "new\n").unwrap();
    let paths = ["a", "loose.txt", "nested/", "vendor"];
    let all = OpRequest::DiscardAll {
        paths: paths.iter().map(ToString::to_string).collect(),
    };
    let done = e.do_(&d, &free(), all).unwrap();
    assert_eq!(
        done,
        OpOutcome::Skipped(vec!["nested/".into(), "vendor".into()])
    );
    assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "base\n");
    assert!(!d.join("loose.txt").exists());
    assert!(nested.join("f").exists(), "the nested repository stays");
    let why = reason(e.do_(&d, &free(), discard(&["vendor"])));
    assert!(why.contains("submodule"), "one file still refuses: {why}");
}

#[test]
fn discard_removes_an_intent_to_add_file_instead_of_leaving_it_empty() {
    let e = Env::new();
    let d = e.repo("r");
    std::fs::write(d.join("new.txt"), "content\n").unwrap();
    e.out(&d, &["add", "-N", "new.txt"]);
    e.ok(&d, discard(&["new.txt"]));
    assert!(!d.join("new.txt").exists());
    let s = e.snap(&d);
    assert!(s.unstaged.is_empty() && s.staged.is_empty(), "{s:?}");
    assert!(s.untracked.is_empty(), "{s:?}");
}

fn amend(e: &Env, d: &Path, policy: &Policy) -> Result<OpOutcome, Error> {
    e.do_(
        d,
        policy,
        OpRequest::Amend {
            message: "reworded".into(),
        },
    )
}

fn why(r: Result<OpOutcome, Error>) -> String {
    match r {
        Err(Error::Invalid { reason, .. }) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn amend_follows_the_branchs_own_upstream() {
    let e = Env::new();
    let (_bare, a) = tracked(&e);
    e.out(&a, &["switch", "-q", "-c", "feat"]);
    std::fs::write(a.join("f"), "own\n").unwrap();
    commit_all(&e.git, &a, "own commit");
    let policy = default_main(false);
    amend(&e, &a, &policy).unwrap();
    e.out(&a, &["push", "-q", "-u", "origin", "feat"]);
    std::fs::write(a.join("g"), "newer\n").unwrap();
    commit_all(&e.git, &a, "newer");
    amend(&e, &a, &policy).unwrap();
}

#[test]
fn amend_uses_the_default_branchs_own_remote_not_origin() {
    let e = Env::new();
    let (bare, a) = tracked(&e);
    e.out(&a, &["remote", "rename", "origin", "up"]);
    e.out(&a, &["remote", "add", "origin", bare.to_str().unwrap()]);
    e.out(&a, &["config", "branch.main.remote", "up"]);
    e.out(&a, &["switch", "-q", "-c", "feat"]);
    std::fs::write(a.join("n"), "n\n").unwrap();
    commit_all(&e.git, &a, "new on main upstream");
    e.out(&a, &["push", "-q", "up", "HEAD:main"]);
    e.out(&a, &["fetch", "-q", "up"]);
    let text = why(amend(&e, &a, &default_main(false)));
    assert!(text.contains("already on up/main"), "{text}");
}

#[test]
fn a_timeout_removing_the_config_section_does_not_undo_the_deletion() {
    use std::os::unix::fs::PermissionsExt;
    let e = Env::new();
    let d = e.repo("r");
    e.out(&d, &["branch", "gone"]);
    e.out(&d, &["config", "branch.gone.remote", "origin"]);
    let oid = e.out(&d, &["rev-parse", "gone"]);
    let wrapper = e.root.path().join("slow-config-git");
    let real = e.git.binary.display();
    std::fs::write(
        &wrapper,
        format!("#!/bin/sh\n[ \"$1\" = config ] && exec sleep 30\nexec '{real}' \"$@\"\n"),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let slow = Git::new(wrapper).with_timeout_cap(Duration::from_secs(2));
    mono_git::ops::delete_branch(&slow, &d, "gone", &oid).unwrap();
    assert_eq!(e.out(&d, &["branch", "--list", "gone"]), "");
}
