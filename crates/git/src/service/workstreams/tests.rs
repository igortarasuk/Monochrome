use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use mono_core::domain::{RepoId, RepoMeta, TaskId, TaskSource};
use mono_core::store::{repos, tasks};

use super::*;

struct Env {
    _home: tempfile::TempDir,
    dir: tempfile::TempDir,
    git: Git,
    store: Store,
    repo: Repo,
    task: Task,
}

fn run(git: &Git, dir: &Path, argv: &[&str]) -> String {
    let out = git.run(dir, argv, LOCAL).unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

impl Env {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let mut git = Git::locate()
            .unwrap()
            .with_env("HOME", home.path())
            .with_env("GIT_CONFIG_NOSYSTEM", "1")
            .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
        for (k, v) in [
            ("GIT_AUTHOR_NAME", "Acme Dev"),
            ("GIT_AUTHOR_EMAIL", "dev@example.com"),
            ("GIT_COMMITTER_NAME", "Acme Dev"),
            ("GIT_COMMITTER_EMAIL", "dev@example.com"),
        ] {
            git = git.with_env(k, v);
        }
        let dir = tempfile::tempdir().unwrap();
        run(&git, dir.path(), &["init", "-q", "-b", "main"]);
        std::fs::write(dir.path().join("a"), "base\n").unwrap();
        run(&git, dir.path(), &["add", "-A"]);
        run(&git, dir.path(), &["commit", "-q", "-m", "base"]);
        let store = Store::open_in_memory().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: dir.path().to_path_buf(),
            name: "acme".into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: RepoMeta::default(),
        };
        repos::insert(store.conn(), &repo).unwrap();
        let task = new_task();
        tasks::insert(store.conn(), &task).unwrap();
        Env {
            _home: home,
            dir,
            git,
            store,
            repo,
            task,
        }
    }

    fn git(&self, argv: &[&str]) -> String {
        run(&self.git, self.dir.path(), argv)
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "--abbrev-ref", "HEAD"])
    }

    fn has_branch(&self, name: &str) -> bool {
        let full = format!("refs/heads/{name}");
        self.git(&["for-each-ref", "--format=%(refname)", &full]) == full
    }

    fn start(&self, name: &str) -> Started {
        start(&self.git, &self.repo, name.into(), "main").unwrap()
    }

    fn record(&self, s: Started) -> Result<Workstream, Error> {
        record(&self.store, &self.git, &self.repo, &self.task, s)
    }

    fn squat(&self, branch: &str) {
        let other = new_task();
        tasks::insert(self.store.conn(), &other).unwrap();
        let w = Workstream {
            id: WorkstreamId::new(),
            task: other.id,
            repo: self.repo.id,
            branch: branch.into(),
            merge_request: None,
            stage: Stage::Todo,
        };
        workstreams::insert(self.store.conn(), &w).unwrap();
    }
}

fn new_task() -> Task {
    Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "t".into(),
        purpose: String::new(),
        stage: Stage::Todo,
        tags: vec![],
        blocked_by: vec![],
    }
}

fn refused(r: Result<Workstream, Error>) -> Error {
    r.unwrap_err()
}

#[test]
fn a_refused_row_removes_the_branch_and_restores_head() {
    let e = Env::new();
    let s = e.start("x");
    assert_eq!(e.head(), "x");
    e.squat("x");
    let err = refused(e.record(s));
    assert!(
        matches!(&err, Error::Row(r) if r.is_unique_violation()),
        "{err}"
    );
    assert!(!e.has_branch("x"));
    assert_eq!(e.head(), "main");
}

#[test]
fn uncommitted_work_survives_a_rolled_back_creation() {
    let e = Env::new();
    let s = e.start("x");
    e.squat("x");
    std::fs::write(e.dir.path().join("a"), "edited\n").unwrap();
    assert!(e.record(s).is_err());
    let text = std::fs::read_to_string(e.dir.path().join("a")).unwrap();
    assert_eq!(text, "edited\n");
    assert_eq!(e.head(), "main");
}

#[test]
fn a_detached_head_is_restored_after_a_refused_row() {
    let e = Env::new();
    let commit = e.git(&["rev-parse", "HEAD"]);
    e.git(&["checkout", "-q", "--detach", &commit]);
    let s = start(&e.git, &e.repo, "y".into(), "HEAD").unwrap();
    e.squat("y");
    assert!(matches!(refused(e.record(s)), Error::Row(_)));
    assert_eq!(e.head(), "HEAD", "still detached");
    assert_eq!(e.git(&["rev-parse", "HEAD"]), commit);
    assert!(!e.has_branch("y"));
}

#[test]
fn a_commit_made_on_the_branch_before_the_refusal_is_not_lost() {
    let e = Env::new();
    let s = e.start("x");
    std::fs::write(e.dir.path().join("b"), "work\n").unwrap();
    e.git(&["add", "-A"]);
    e.git(&["commit", "-q", "-m", "work on x"]);
    let tip = e.git(&["rev-parse", "x"]);
    e.squat("x");
    match refused(e.record(s)) {
        Error::RowAndCleanup { branch, .. } => assert_eq!(branch, "x"),
        other => panic!("{other}"),
    }
    assert!(e.has_branch("x"));
    assert_eq!(e.git(&["rev-parse", "x"]), tip, "the commit is still there");
    assert_eq!(e.head(), "main");
}

#[test]
fn a_cleanup_that_fails_names_the_branch_left_behind() {
    let e = Env::new();
    let hook = e.dir.path().join(".git/hooks/post-checkout");
    std::fs::write(&hook, "#!/bin/sh\ntouch .git/refs/heads/q.lock\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let s = e.start("q");
    e.squat("q");
    let err = refused(e.record(s));
    assert!(matches!(&err, Error::RowAndCleanup { branch, .. } if branch == "q"));
    assert!(err.to_string().contains("left behind"), "{err}");
    assert!(e.has_branch("q"));
}

#[test]
fn a_git_that_cannot_run_is_an_error_not_an_answer() {
    let e = Env::new();
    let bogus = Git::new(PathBuf::from("/nonexistent/git"));
    assert!(matches!(
        branch_exists(&bogus, &e.repo, "x"),
        Err(GitError::Io { .. })
    ));
    assert!(matches!(
        has_commit(&bogus, &e.repo),
        Err(GitError::Io { .. })
    ));
    let head = HeadState::Applying;
    let oid = e.git(&["rev-parse", "HEAD"]);
    assert!(undo(&bogus, &e.repo, "x", &oid, &head).is_err());
}

#[test]
fn undo_without_a_known_head_only_deletes_the_branch() {
    let e = Env::new();
    e.git(&["branch", "x"]);
    let oid = e.git(&["rev-parse", "x"]);
    undo(&e.git, &e.repo, "x", &oid, &HeadState::Applying).unwrap();
    assert!(!e.has_branch("x"));
    assert_eq!(e.head(), "main", "HEAD was not touched");
}

#[test]
fn undo_refuses_when_the_branch_moved() {
    let e = Env::new();
    e.git(&["branch", "x"]);
    let old = e.git(&["rev-parse", "x"]);
    e.git(&["commit", "-q", "--allow-empty", "-m", "more"]);
    e.git(&["branch", "-f", "x", "HEAD"]);
    assert!(undo(&e.git, &e.repo, "x", &old, &HeadState::Applying).is_err());
    assert!(e.has_branch("x"));
}

impl Env {
    fn slot(&self, name: &str) -> PathBuf {
        let root = self.dir.path().canonicalize().unwrap();
        root.join(crate::worktree::DIR).join(name)
    }

    fn worktrees(&self) -> usize {
        crate::worktree::list(&self.git, self.dir.path())
            .unwrap()
            .len()
    }
}

fn create_worktree_for_task(
    store: &Store,
    git: &Git,
    task: &Task,
    repo: &Repo,
    path: &Path,
) -> Result<Workstream, Error> {
    let name = check_new_task_branch(store, task, repo)?;
    let oid = make_task_branch(git, task, repo, path, &repo.default_branch)?;
    let w = Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: repo.id,
        branch: name.clone(),
        merge_request: None,
        stage: Stage::Doing,
    };
    match workstreams::insert(store.conn(), &w) {
        Ok(()) => Ok(w),
        Err(row) => Err(refuse_task_row(git, repo, (path, &name, &oid), row)),
    }
}

#[test]
fn a_task_branch_in_a_worktree_gets_its_row_and_leaves_head_alone() {
    let e = Env::new();
    let at = e.slot("0a0b0c0d");
    let w = create_worktree_for_task(&e.store, &e.git, &e.task, &e.repo, &at).unwrap();
    assert_eq!(w.branch, branch_name::for_task(&e.task));
    assert_eq!(e.head(), "main", "the main checkout did not move");
    assert!(e.has_branch(&w.branch));
    let listed = crate::worktree::list(&e.git, e.dir.path()).unwrap();
    assert_eq!(listed[1].branch.as_deref(), Some(w.branch.as_str()));
    let again = create_worktree_for_task(&e.store, &e.git, &e.task, &e.repo, &e.slot("x"));
    assert!(matches!(again, Err(Error::BranchOwned(_))));
}

#[test]
fn a_refused_worktree_row_removes_the_worktree_and_the_branch() {
    let e = Env::new();
    let ghost = new_task();
    let at = e.slot("1a1b1c1d");
    let err = create_worktree_for_task(&e.store, &e.git, &ghost, &e.repo, &at).unwrap_err();
    assert!(
        matches!(&err, Error::Row(r) if r.is_foreign_key_violation()),
        "{err}"
    );
    assert!(!at.exists());
    assert_eq!(e.worktrees(), 1);
    assert!(!e.has_branch(&branch_name::for_task(&ghost)));
}

#[test]
fn a_worktree_touched_before_the_refusal_is_kept_with_its_branch() {
    let e = Env::new();
    let hook = e.dir.path().join(".git/hooks/post-checkout");
    std::fs::write(&hook, "#!/bin/sh\ntouch made-by-hook\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ghost = new_task();
    let at = e.slot("2a2b2c2d");
    let err = create_worktree_for_task(&e.store, &e.git, &ghost, &e.repo, &at).unwrap_err();
    assert!(matches!(&err, Error::RowAndCleanup { .. }), "{err}");
    assert!(at.join("made-by-hook").exists(), "nothing was lost");
    assert!(e.has_branch(&branch_name::for_task(&ghost)));
}

#[test]
fn an_existing_branch_name_refuses_before_any_worktree() {
    let e = Env::new();
    e.git(&["branch", &branch_name::for_task(&e.task)]);
    let at = e.slot("3a3b3c3d");
    let err = create_worktree_for_task(&e.store, &e.git, &e.task, &e.repo, &at).unwrap_err();
    assert!(matches!(err, Error::BranchExists(_)));
    assert_eq!(e.worktrees(), 1);
}
