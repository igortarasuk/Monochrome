#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use mono_git::ops::{Error, OpOutcome, OpRequest, Policy, apply};
use mono_git::run::Git;
use mono_git::snapshot::snapshot;
use mono_git::state::{HeadState, Op, SequenceKind, Snapshot};

struct Env {
    _home: tempfile::TempDir,
    root: tempfile::TempDir,
    git: Git,
}

impl Env {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let git = isolated_git(home.path());
        Env {
            _home: home,
            root: tempfile::tempdir().unwrap(),
            git,
        }
    }

    fn snap(&self, d: &Path) -> Snapshot {
        snapshot(&self.git, d, 1).unwrap()
    }

    #[allow(
        clippy::needless_pass_by_value,
        reason = "callers build the request inline"
    )]
    fn apply(&self, d: &Path, req: OpRequest) -> Result<OpOutcome, Error> {
        let policy = Policy {
            default_branch: "trunk".into(),
            direct_commits_allowed: false,
            remote: None,
        };
        apply(&self.git, d, &self.snap(d), &policy, &req)
    }

    fn try_git(&self, d: &Path, argv: &[&str]) -> bool {
        self.git.raw(d, argv, Duration::from_secs(60)).is_ok()
    }

    fn out(&self, d: &Path, argv: &[&str]) -> String {
        let o = self.git.raw(d, argv, Duration::from_secs(60)).unwrap();
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    }

    fn repo(&self) -> PathBuf {
        let d = self.root.path().join("r");
        std::fs::create_dir_all(&d).unwrap();
        init(&self.git, &d);
        std::fs::write(d.join("a"), "base\n").unwrap();
        commit_all(&self.git, &d, "base");
        g(&self.git, &d, &["switch", "-q", "-c", "feat"]);
        std::fs::write(d.join("a"), "one\n").unwrap();
        commit_all(&self.git, &d, "one");
        std::fs::write(d.join("c"), "two\n").unwrap();
        commit_all(&self.git, &d, "two");
        g(&self.git, &d, &["switch", "-q", "main"]);
        std::fs::write(d.join("a"), "mine\n").unwrap();
        commit_all(&self.git, &d, "mine");
        d
    }
}

fn on_main() -> HeadState {
    HeadState::OnBranch {
        name: "main".into(),
    }
}

fn stop_between_picks(e: &Env, d: &Path) {
    std::fs::write(d.join("c"), "untracked\n").unwrap();
    assert!(!e.try_git(d, &["cherry-pick", "feat~1", "feat"]));
    assert_eq!(e.snap(d).head, HeadState::CherryPicking, "stopped on one");
    assert!(!e.try_git(d, &["cherry-pick", "--skip"]));
    assert!(d.join(".git/sequencer").is_dir());
    assert!(!d.join(".git/CHERRY_PICK_HEAD").exists());
}

#[test]
fn skip_into_the_sequencer_only_state_is_seen_and_aborts_back_to_the_branch() {
    let e = Env::new();
    let d = e.repo();
    let head = e.out(&d, &["rev-parse", "HEAD"]);
    stop_between_picks(&e, &d);

    let s = e.snap(&d);
    assert_eq!(
        s.head,
        HeadState::Sequencing {
            kind: SequenceKind::CherryPick,
            resumable: false
        }
    );
    let policy = Policy {
        default_branch: "trunk".into(),
        direct_commits_allowed: true,
        remote: None,
    };
    assert_eq!(policy.allowed(&s), [Op::CherryPickAbort]);
    assert!(matches!(
        e.apply(
            &d,
            OpRequest::Commit {
                message: "x".into()
            }
        ),
        Err(Error::NotAllowed { op: Op::Commit, .. })
    ));
    for req in [OpRequest::CherryPickContinue, OpRequest::RevertContinue] {
        let op = req.op();
        assert!(matches!(
            e.apply(&d, req),
            Err(Error::NotAllowed { op: o, .. }) if o == op
        ));
    }
    assert!(matches!(
        e.apply(&d, OpRequest::RevertAbort),
        Err(Error::NotAllowed {
            op: Op::RevertAbort,
            ..
        })
    ));

    assert_eq!(
        e.apply(&d, OpRequest::CherryPickAbort).unwrap(),
        OpOutcome::Done
    );
    assert_eq!(e.snap(&d).head, on_main());
    assert!(!d.join(".git/sequencer").exists());
    assert_eq!(e.out(&d, &["rev-parse", "HEAD"]), head);
}

#[test]
fn continue_in_this_state_drops_the_pick_that_failed_to_start() {
    let e = Env::new();
    let d = e.repo();
    stop_between_picks(&e, &d);
    std::fs::remove_file(d.join("c")).unwrap();
    assert!(e.try_git(&d, &["cherry-pick", "--continue"]));
    assert_eq!(e.snap(&d).head, on_main());
    assert!(!d.join("c").exists(), "commit `two` was dropped");
}

fn stop_revert_sequence(e: &Env, d: &Path) -> String {
    assert!(e.try_git(d, &["merge", "-q", "--no-edit", "-X", "theirs", "feat"]));
    let head = e.out(d, &["rev-parse", "HEAD"]);
    std::fs::write(d.join("c"), "dirty\n").unwrap();
    assert!(!e.try_git(d, &["revert", "--no-edit", "feat", "feat~1"]));
    head
}

#[test]
fn a_stopped_revert_sequence_is_a_revert_and_aborts_with_its_own_command() {
    let e = Env::new();
    let d = e.repo();
    let head = stop_revert_sequence(&e, &d);
    let s = e.snap(&d);
    assert_eq!(
        s.head,
        HeadState::Sequencing {
            kind: SequenceKind::Revert,
            resumable: false
        }
    );
    assert_eq!(Policy::default().allowed(&s), [Op::RevertAbort]);
    assert_eq!(
        e.apply(&d, OpRequest::RevertAbort).unwrap(),
        OpOutcome::Done
    );
    assert_eq!(e.snap(&d).head, on_main());
    assert_eq!(e.out(&d, &["rev-parse", "HEAD"]), head);
}

#[test]
fn either_abort_command_rolls_back_any_sequence() {
    let e = Env::new();
    let d = e.repo();
    stop_between_picks(&e, &d);
    assert!(e.try_git(&d, &["revert", "--abort"]));
    assert_eq!(e.snap(&d).head, on_main());
}

#[test]
fn a_revert_sequence_is_rolled_back_by_cherry_pick_abort_too() {
    let e = Env::new();
    let d = e.repo();
    let head = stop_revert_sequence(&e, &d);
    assert!(e.try_git(&d, &["cherry-pick", "--abort"]));
    assert_eq!(e.snap(&d).head, on_main());
    assert_eq!(e.out(&d, &["rev-parse", "HEAD"]), head);
}

fn resolve_and_commit(e: &Env, d: &Path, argv: &[&str]) {
    assert!(!e.try_git(d, argv));
    assert!(d.join(".git/CHERRY_PICK_HEAD").exists() || d.join(".git/REVERT_HEAD").exists());
    std::fs::write(d.join("a"), "resolved\n").unwrap();
    g(&e.git, d, &["add", "a"]);
    g(&e.git, d, &["commit", "-q"]);
    assert!(d.join(".git/sequencer").is_dir());
}

#[test]
fn a_pick_closed_with_commit_is_resumable_and_continue_applies_the_rest() {
    let e = Env::new();
    let d = e.repo();
    g(&e.git, &d, &["switch", "-q", "feat"]);
    std::fs::write(d.join("d"), "three\n").unwrap();
    commit_all(&e.git, &d, "three");
    g(&e.git, &d, &["switch", "-q", "main"]);
    resolve_and_commit(&e, &d, &["cherry-pick", "feat~2", "feat~1", "feat"]);

    let s = e.snap(&d);
    assert_eq!(
        s.head,
        HeadState::Sequencing {
            kind: SequenceKind::CherryPick,
            resumable: true
        }
    );
    let policy = Policy::default();
    assert_eq!(
        policy.allowed(&s),
        [Op::CherryPickContinue, Op::CherryPickAbort]
    );
    assert_eq!(
        e.apply(&d, OpRequest::CherryPickContinue).unwrap(),
        OpOutcome::Done
    );
    assert_eq!(e.snap(&d).head, on_main());
    assert!(!d.join(".git/sequencer").exists());
    assert_eq!(e.out(&d, &["show", "HEAD:c"]), "two");
    assert_eq!(e.out(&d, &["show", "HEAD:d"]), "three");
    assert_eq!(e.out(&d, &["show", "HEAD:a"]), "resolved");
    assert_eq!(
        e.out(&d, &["log", "--format=%s", "-4"]),
        "three\ntwo\none\nmine"
    );
}

#[test]
fn a_revert_sequence_closed_with_commit_continues_with_revert() {
    let e = Env::new();
    let d = e.repo();
    assert!(e.try_git(&d, &["merge", "-q", "--no-edit", "-X", "theirs", "feat"]));
    std::fs::write(d.join("a"), "later\n").unwrap();
    commit_all(&e.git, &d, "later");
    resolve_and_commit(&e, &d, &["revert", "--no-edit", "feat~1", "feat"]);
    let s = e.snap(&d);
    assert_eq!(
        s.head,
        HeadState::Sequencing {
            kind: SequenceKind::Revert,
            resumable: true
        }
    );
    assert_eq!(
        Policy::default().allowed(&s),
        [Op::RevertContinue, Op::RevertAbort]
    );
    assert_eq!(
        e.apply(&d, OpRequest::RevertContinue).unwrap(),
        OpOutcome::Done
    );
    assert_eq!(e.snap(&d).head, on_main());
    assert!(!d.join("c").exists(), "`two` was reverted");
}

#[test]
fn continue_stops_on_the_next_conflict_and_reports_it() {
    let e = Env::new();
    let d = e.repo();
    g(&e.git, &d, &["switch", "-q", "feat"]);
    std::fs::write(d.join("a"), "two-edit\n").unwrap();
    commit_all(&e.git, &d, "three");
    g(&e.git, &d, &["switch", "-q", "main"]);
    resolve_and_commit(&e, &d, &["cherry-pick", "feat~2", "feat~1", "feat"]);
    let out = e.apply(&d, OpRequest::CherryPickContinue).unwrap();
    assert!(matches!(out, OpOutcome::Conflicted(c) if c.len() == 1));
    assert_eq!(e.snap(&d).head, HeadState::CherryPicking);
}

fn refused_second_pick(e: &Env) -> PathBuf {
    let d = e.root.path().join("refused");
    std::fs::create_dir_all(&d).unwrap();
    init(&e.git, &d);
    std::fs::write(d.join("a"), "base\n").unwrap();
    std::fs::write(d.join("t"), "base\n").unwrap();
    commit_all(&e.git, &d, "base");
    g(&e.git, &d, &["switch", "-q", "-c", "feat"]);
    std::fs::write(d.join("x"), "x\n").unwrap();
    commit_all(&e.git, &d, "A");
    std::fs::write(d.join("t"), "feat\n").unwrap();
    commit_all(&e.git, &d, "B");
    std::fs::write(d.join("y"), "y\n").unwrap();
    commit_all(&e.git, &d, "C");
    g(&e.git, &d, &["switch", "-q", "main"]);
    std::fs::write(d.join("a"), "mine\n").unwrap();
    commit_all(&e.git, &d, "mine");
    std::fs::write(d.join("t"), "local\n").unwrap();
    assert!(!e.try_git(&d, &["cherry-pick", "feat~2", "feat~1", "feat"]));
    assert!(
        !d.join(".git/CHERRY_PICK_HEAD").exists(),
        "refused, not stopped"
    );
    d
}

#[test]
fn committing_local_changes_after_a_refused_pick_does_not_offer_continue() {
    let e = Env::new();
    let d = refused_second_pick(&e);
    let later = e
        .git
        .clone()
        .with_env("GIT_AUTHOR_DATE", "2031-01-01T00:00:00 +0000");
    later
        .raw(
            &d,
            &["commit", "-q", "-a", "-m", "my own change"],
            Duration::from_secs(60),
        )
        .unwrap();
    let s = e.snap(&d);
    assert!(
        matches!(s.head, HeadState::Sequencing { .. }),
        "{:?}",
        s.head
    );
    assert_eq!(Policy::default().allowed(&s), [Op::CherryPickAbort]);
}

#[test]
fn a_refused_pick_with_nothing_committed_still_offers_only_abort() {
    let e = Env::new();
    let d = refused_second_pick(&e);
    let s = e.snap(&d);
    assert_eq!(Policy::default().allowed(&s), [Op::CherryPickAbort]);
}

#[test]
fn committing_local_changes_after_a_refused_revert_does_not_offer_continue() {
    let e = Env::new();
    let d = e.repo();
    stop_revert_sequence(&e, &d);
    let later = e
        .git
        .clone()
        .with_env("GIT_AUTHOR_DATE", "2031-01-01T00:00:00 +0000");
    g(&e.git, &d, &["add", "c"]);
    later
        .raw(
            &d,
            &["commit", "-q", "-m", "my own change"],
            Duration::from_secs(60),
        )
        .unwrap();
    let s = e.snap(&d);
    assert!(
        matches!(
            s.head,
            HeadState::Sequencing {
                kind: SequenceKind::Revert,
                resumable: false
            }
        ),
        "{:?}",
        s.head
    );
    assert_eq!(Policy::default().allowed(&s), [Op::RevertAbort]);
}
