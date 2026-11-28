#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use mono_core::domain::RepoId;
use mono_core::events::{Bus, Event};
use mono_git::repo::RepoHandle;
use mono_git::state::{HeadState, Op, Snapshot};
use mono_git::watch::Watcher;

const DEADLINE: Duration = Duration::from_secs(20);

fn wait_for(h: &RepoHandle, what: &str, pred: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
    let end = Instant::now() + DEADLINE;
    loop {
        let s = h.latest();
        if pred(&s) {
            return s;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}: {s:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn setup() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    mono_git::run::Git,
    Arc<RepoHandle>,
) {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    init(&git, repo.path());
    std::fs::write(repo.path().join("a.txt"), "one\n").unwrap();
    commit_all(&git, repo.path(), "init");
    let h = RepoHandle::open(RepoId::new(), repo.path().to_owned(), &git).unwrap();
    (home, repo, git, h)
}

#[test]
fn snapshots_arrive_with_increasing_generations() {
    let (_home, repo, git, h) = setup();
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let _w = Watcher::start(h.clone(), git.clone(), bus).unwrap();
    let first = h.latest().generation;

    std::fs::write(repo.path().join("a.txt"), "two\n").unwrap();
    std::fs::write(repo.path().join("new.txt"), "x\n").unwrap();
    let s = wait_for(&h, "unstaged + untracked", |s| {
        !s.unstaged.is_empty() && s.untracked == ["new.txt"]
    });
    assert!(s.generation > first);
    assert!(matches!(&s.head, HeadState::OnBranch { name } if name == "main"));
    let ops = s.allowed(false, false);
    assert!(!ops.contains(&Op::Commit) && ops.contains(&Op::Stage));
    assert!(!ops.contains(&Op::RebaseContinue));

    g(&git, repo.path(), &["add", "a.txt"]);
    let s2 = wait_for(&h, "staged", |s| !s.staged.is_empty());
    assert!(s2.generation > s.generation);

    let mut last = 0;
    let mut seen_last = false;
    while let Ok(ev) = rx.try_recv() {
        if let Event::RepoChanged { repo, generation } = ev {
            assert_eq!(repo, h.id());
            assert!(generation > last, "{generation} after {last}");
            last = generation;
            seen_last |= generation == s2.generation;
        }
    }
    assert!(seen_last, "event for generation {} missing", s2.generation);
}

#[test]
fn rebase_conflict_is_reported() {
    let (_home, repo, git, h) = setup();
    let p: &Path = repo.path();
    g(&git, p, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(p.join("a.txt"), "feature\n").unwrap();
    commit_all(&git, p, "feature change");
    g(&git, p, &["checkout", "-q", "main"]);
    std::fs::write(p.join("a.txt"), "main\n").unwrap();
    commit_all(&git, p, "main change");
    g(&git, p, &["checkout", "-q", "feature"]);

    let _w = Watcher::start(h.clone(), git.clone(), Bus::new()).unwrap();
    wait_for(
        &h,
        "feature branch",
        |s| matches!(&s.head, HeadState::OnBranch { name } if name == "feature"),
    );

    assert!(
        git.raw(p, &["rebase", "main"], Duration::from_secs(60))
            .is_err()
    );
    let s = wait_for(&h, "rebasing", |s| {
        matches!(s.head, HeadState::Rebasing { .. }) && !s.conflicted.is_empty()
    });
    assert_eq!(s.conflicted.len(), 1);
    assert_eq!(s.conflicted[0].path, "a.txt");
    let ops = s.allowed(false, false);
    assert!(ops.contains(&Op::ResolveConflicts) && ops.contains(&Op::RebaseAbort));
    assert!(!ops.contains(&Op::Commit) && !ops.contains(&Op::RebaseContinue));

    g(&git, p, &["rebase", "--abort"]);
    wait_for(&h, "back on branch", |s| {
        matches!(s.head, HeadState::OnBranch { .. }) && s.conflicted.is_empty()
    });
}

#[test]
fn dropping_the_watcher_stops_publishing() {
    let (_home, repo, git, h) = setup();
    let w = Watcher::start(h.clone(), git, Bus::new()).unwrap();
    drop(w);
    let gen_after_drop = h.latest().generation;
    std::fs::write(repo.path().join("late.txt"), "x").unwrap();
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(h.latest().generation, gen_after_drop);
}

#[test]
fn info_exclude_change_updates_untracked() {
    let (_home, repo, git, h) = setup();
    std::fs::write(repo.path().join("secret.log"), "x").unwrap();
    let _w = Watcher::start(h.clone(), git, Bus::new()).unwrap();
    wait_for(&h, "untracked", |s| s.untracked == ["secret.log"]);
    std::fs::write(repo.path().join(".git/info/exclude"), "*.log\n").unwrap();
    wait_for(&h, "excluded", |s| s.untracked.is_empty());
}

#[test]
fn linked_worktree_sees_commits_on_the_common_dir() {
    let (home, repo, git, _main) = setup();
    let wt_parent = tempfile::tempdir().unwrap();
    let wt = wt_parent.path().join("wt");
    g(
        &git,
        repo.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt",
            wt.to_str().unwrap(),
            "main",
        ],
    );
    g(&git, &wt, &["branch", "-q", "--set-upstream-to=main", "wt"]);
    let h = RepoHandle::open(RepoId::new(), wt, &git).unwrap();
    assert_eq!(h.latest().behind, 0);
    let _w = Watcher::start(h.clone(), git.clone(), Bus::new()).unwrap();

    std::fs::write(repo.path().join("b.txt"), "b\n").unwrap();
    commit_all(&git, repo.path(), "on main");
    let s = wait_for(&h, "behind=1", |s| s.behind == 1);
    assert!(s.generation > 1);
    drop(home);
}

fn subjects(git: &mono_git::run::Git, repo: &Path) -> Vec<String> {
    let scope = mono_git::read::RefScope::Head;
    let log = mono_git::read::log_in(git, repo, 50, scope).unwrap();
    log.into_iter().map(|c| c.subject).collect()
}

#[test]
fn a_session_worktree_commit_leaves_main_and_a_fast_forward_refreshes_it() {
    let (_home, repo, git, h) = setup();
    let p: &Path = repo.path();
    std::fs::write(p.join(".git/info/exclude"), "/.monochrome-worktrees/\n").unwrap();
    let wt = p.join(".monochrome-worktrees/0a0b0c0d");
    let wt_s = wt.to_str().unwrap();
    g(
        &git,
        p,
        &["worktree", "add", "-q", "-b", "mono/s1", wt_s, "main"],
    );
    let _w = Watcher::start(h.clone(), git.clone(), Bus::new()).unwrap();
    let start = wait_for(&h, "first snapshot", |s| s.generation >= 1).generation;

    std::fs::write(wt.join("b.txt"), "b\n").unwrap();
    commit_all(&git, &wt, "in session");
    let s = wait_for(&h, "ref change seen", |s| s.generation > start);
    assert!(matches!(&s.head, HeadState::OnBranch { name } if name == "main"));
    assert!(s.untracked.is_empty(), "{:?}", s.untracked);
    assert_eq!(subjects(&git, p), ["init"]);

    let before = h.latest().generation;
    g(&git, p, &["merge", "-q", "--ff-only", "mono/s1"]);
    wait_for(&h, "fast-forward seen", |s| s.generation > before);
    assert_eq!(subjects(&git, p), ["in session", "init"]);

    let before = h.latest().generation;
    std::fs::write(wt.join("c.txt"), "c\n").unwrap();
    commit_all(&git, &wt, "second");
    let head = wt.join(".git");
    assert!(head.is_file());
    g(&git, p, &["update-ref", "refs/heads/main", "mono/s1"]);
    wait_for(&h, "update-ref seen", |s| s.generation > before);
    assert_eq!(subjects(&git, p), ["second", "in session", "init"]);
}

#[test]
fn slow_a_storm_inside_a_session_worktree_takes_no_snapshot_of_main() {
    let (_home, repo, git, h) = setup();
    let p: &Path = repo.path();
    std::fs::write(p.join(".git/info/exclude"), "/.monochrome-worktrees/\n").unwrap();
    let wt = p.join(".monochrome-worktrees/0a0b0c0d");
    g(
        &git,
        p,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "mono/s1",
            wt.to_str().unwrap(),
            "main",
        ],
    );
    let _w = Watcher::start(h.clone(), git, Bus::new()).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    let quiet = h.latest().generation;
    for d in 0..400 {
        let dir = wt.join(format!("target/debug/deps/d{d}"));
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..60 {
            std::fs::write(dir.join(format!("f{f}.o")), "x").unwrap();
        }
    }
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        h.latest().generation,
        quiet,
        "main snapshotted a worktree storm"
    );
}

fn origin_and_clones(
    git: &mono_git::run::Git,
    root: &Path,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let origin = root.join("origin.git");
    let (work, peer) = (root.join("work"), root.join("peer"));
    g(
        git,
        root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    for c in [&work, &peer] {
        g(
            git,
            root,
            &["clone", "-q", origin.to_str().unwrap(), c.to_str().unwrap()],
        );
    }
    std::fs::write(peer.join("a.txt"), "one\n").unwrap();
    commit_all(git, &peer, "init");
    g(git, &peer, &["push", "-q", "origin", "main"]);
    g(git, &work, &["pull", "-q", "origin", "main"]);
    g(
        git,
        &work,
        &["branch", "-q", "--set-upstream-to=origin/main", "main"],
    );
    (work, peer)
}

#[test]
fn a_fetch_refreshes_behind_and_the_upstream_commit_is_readable() {
    let home = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let (work, peer) = origin_and_clones(&git, root.path());
    let h = RepoHandle::open(RepoId::new(), work.clone(), &git).unwrap();
    let _w = Watcher::start(h.clone(), git.clone(), Bus::new()).unwrap();
    wait_for(&h, "upstream", |s| {
        s.upstream.as_deref() == Some("origin/main")
    });
    std::fs::write(peer.join("b.txt"), "b\n").unwrap();
    commit_all(&git, &peer, "from origin");
    g(&git, &peer, &["push", "-q", "origin", "main"]);
    g(&git, &work, &["fetch", "-q", "origin"]);
    wait_for(&h, "behind=1", |s| s.behind == 1);
    let head = mono_git::read::RefScope::Head;
    let log = mono_git::read::log_in(&git, &work, 50, head).unwrap();
    let subjects: Vec<&str> = log.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(
        subjects,
        ["from origin", "init"],
        "the branch log shows its upstream"
    );
}

#[test]
fn a_switch_made_outside_moves_the_snapshot_and_the_log() {
    let (_home, repo, git, h) = setup();
    let p: &Path = repo.path();
    g(&git, p, &["switch", "-q", "-c", "other"]);
    std::fs::write(p.join("o.txt"), "o\n").unwrap();
    commit_all(&git, p, "on other");
    g(&git, p, &["switch", "-q", "main"]);
    let _w = Watcher::start(h.clone(), git.clone(), Bus::new()).unwrap();
    g(&git, p, &["switch", "-q", "other"]);
    wait_for(
        &h,
        "on other",
        |s| matches!(&s.head, HeadState::OnBranch { name } if name == "other"),
    );
    assert_eq!(subjects(&git, p), ["on other", "init"]);
}

#[test]
fn without_the_exclude_line_status_still_lists_no_session_worktree() {
    let (_home, repo, git, _h) = setup();
    let p: &Path = repo.path();
    let wt = p.join(".monochrome-worktrees/0a0b0c0d");
    g(
        &git,
        p,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "mono/s1",
            wt.to_str().unwrap(),
            "main",
        ],
    );
    std::fs::write(p.join("loose.txt"), "x\n").unwrap();
    let s = mono_git::snapshot::snapshot(&git, p, 7).unwrap();
    assert_eq!(
        s.untracked,
        ["loose.txt"],
        "the worktree is no untracked dir"
    );
}

#[test]
fn fetched_commits_are_marked_and_file_history_stays_on_head() {
    let home = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let (work, peer) = origin_and_clones(&git, root.path());
    std::fs::write(work.join("a.txt"), "local\n").unwrap();
    commit_all(&git, &work, "local work");
    std::fs::write(peer.join("a.txt"), "upstream\n").unwrap();
    commit_all(&git, &peer, "from origin");
    g(&git, &peer, &["push", "-q", "origin", "main"]);
    g(&git, &work, &["fetch", "-q", "origin"]);
    let head = mono_git::read::RefScope::Head;
    let m = mono_git::read::log_marked(&git, &work, 50, head).unwrap();
    assert_eq!(m.upstream.as_deref(), Some("refs/remotes/origin/main"));
    let only: Vec<&str> = (m.commits.iter())
        .filter(|c| m.upstream_only.contains(&c.id))
        .map(|c| c.subject.as_str())
        .collect();
    assert_eq!(
        only,
        ["from origin"],
        "local and shared commits are unmarked"
    );
    let file = mono_git::read::log_path_in(&git, &work, "a.txt", 50, head).unwrap();
    let subjects: Vec<&str> = file.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(subjects, ["local work", "init"], "no upstream-only change");
}
