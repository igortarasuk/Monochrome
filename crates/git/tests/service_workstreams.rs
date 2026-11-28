#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::Path;

use common::*;
use mono_core::domain::{Repo, RepoId, RepoMeta, Stage, Task, TaskId, TaskSource, Workstream};
use mono_core::store::{Store, repos, tasks, workstreams};
use mono_git::ops;
use mono_git::run::{Git, GitError};
use mono_git::service::workstreams::{Error, create_branch_for_task};

struct Env {
    _home: tempfile::TempDir,
    dir: tempfile::TempDir,
    git: Git,
    store: Store,
    repo: Repo,
    task: Task,
}

impl Env {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let git = isolated_git(home.path());
        let dir = tempfile::tempdir().unwrap();
        init(&git, dir.path());
        std::fs::write(dir.path().join("a"), "base\n").unwrap();
        commit_all(&git, dir.path(), "base");
        Self::with(home, git, dir)
    }

    fn with(home: tempfile::TempDir, git: Git, dir: tempfile::TempDir) -> Self {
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
        let task = Task {
            id: TaskId::new(),
            parent: None,
            source: TaskSource::Linear {
                identifier: "ENG-1".into(),
                url: "https://example.com/ENG-1".into(),
            },
            title: "Add a check".into(),
            purpose: String::new(),
            stage: Stage::Todo,
            tags: vec![],
            blocked_by: vec![],
        };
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

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn out(&self, argv: &[&str]) -> String {
        let o = self
            .git
            .raw(self.path(), argv, std::time::Duration::from_secs(60))
            .unwrap();
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    }

    fn try_git(&self, argv: &[&str]) {
        let _ = self
            .git
            .raw(self.path(), argv, std::time::Duration::from_secs(60));
    }

    fn branches(&self) -> Vec<String> {
        let out = self.out(&["for-each-ref", "--format=%(refname:short)", "refs/heads"]);
        out.lines().map(str::to_owned).collect()
    }

    fn head(&self) -> String {
        self.out(&["rev-parse", "--abbrev-ref", "HEAD"])
    }

    fn create(&self, name: Option<&str>, from: Option<&str>) -> Result<Workstream, Error> {
        create_branch_for_task(
            &self.store,
            &self.git,
            &self.task,
            &self.repo,
            name.map(str::to_owned),
            from,
        )
    }

    fn rows(&self) -> Vec<Workstream> {
        workstreams::for_repo(self.store.conn(), self.repo.id).unwrap()
    }

    fn commit_file(&self, file: &str, text: &str, msg: &str) {
        std::fs::write(self.path().join(file), text).unwrap();
        commit_all(&self.git, self.path(), msg);
    }

    fn nothing_changed(&self, branches: &[&str]) {
        assert!(self.rows().is_empty());
        assert_eq!(self.branches(), branches);
    }
}

#[test]
fn the_default_name_comes_from_the_task_and_the_row_is_doing() {
    let e = Env::new();
    let w = e.create(None, None).unwrap();
    assert_eq!(w.branch, "eng-1-add-a-check");
    assert_eq!(
        (w.task, w.repo, w.stage),
        (e.task.id, e.repo.id, Stage::Doing)
    );
    assert_eq!(w.merge_request, None);
    assert_eq!(e.rows(), vec![w.clone()]);
    assert_eq!(e.head(), w.branch, "the new branch is checked out");
}

#[test]
fn an_edited_name_is_used_as_given() {
    let e = Env::new();
    let w = e.create(Some("eng-1/custom"), None).unwrap();
    assert_eq!(w.branch, "eng-1/custom");
    assert_eq!(e.head(), "eng-1/custom");
}

#[test]
fn the_branch_starts_at_the_default_branch_unless_head_is_named() {
    let e = Env::new();
    g(&e.git, e.path(), &["switch", "-q", "-c", "side"]);
    e.commit_file("b", "side\n", "side work");
    let main = e.out(&["rev-parse", "main"]);
    let side = e.out(&["rev-parse", "side"]);
    assert_ne!(main, side);
    e.create(Some("from-default"), None).unwrap();
    assert_eq!(e.out(&["rev-parse", "from-default"]), main);
    g(&e.git, e.path(), &["switch", "-q", "side"]);
    e.create(Some("stacked"), Some("HEAD")).unwrap();
    assert_eq!(e.out(&["rev-parse", "stacked"]), side);
}

#[test]
fn a_duplicate_branch_is_refused_before_any_row() {
    let e = Env::new();
    g(&e.git, e.path(), &["branch", "taken"]);
    let err = e.create(Some("taken"), None).unwrap_err();
    assert!(
        matches!(&err, Error::BranchExists(n) if n == "taken"),
        "{err}"
    );
    assert!(err.to_string().contains("exists"), "{err}");
    assert!(e.rows().is_empty());
    assert_eq!(e.head(), "main");
}

#[test]
fn a_name_a_workstream_owns_is_refused_before_the_branch() {
    let e = Env::new();
    let first = e.create(Some("one"), None).unwrap();
    g(&e.git, e.path(), &["switch", "-q", "main"]);
    g(&e.git, e.path(), &["branch", "-D", "one"]);
    let err = e.create(Some("one"), None).unwrap_err();
    assert!(matches!(&err, Error::BranchOwned(n) if n == "one"), "{err}");
    assert!(err.to_string().contains("workstream"), "{err}");
    assert_eq!(e.rows(), vec![first]);
    assert_eq!(e.branches(), ["main"], "no branch was made");
}

#[test]
fn a_bad_branch_name_is_refused_before_any_row() {
    let e = Env::new();
    let err = e.create(Some("bad name"), None).unwrap_err();
    assert!(matches!(err, Error::Op(_)), "{err}");
    e.nothing_changed(&["main"]);
}

#[test]
fn a_missing_repository_is_a_git_error() {
    let e = Env::new();
    let mut gone = e.repo.clone();
    gone.path = e.path().join("nowhere");
    let err = create_branch_for_task(&e.store, &e.git, &e.task, &gone, Some("z".into()), None)
        .unwrap_err();
    assert!(matches!(err, Error::Git(GitError::Io { .. })), "{err}");
    e.nothing_changed(&["main"]);
}

#[test]
fn an_unborn_head_is_refused_up_front() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let dir = tempfile::tempdir().unwrap();
    init(&git, dir.path());
    let e = Env::with(home, git, dir);
    let err = e.create(Some("x"), None).unwrap_err();
    assert!(matches!(err, Error::UnbornHead), "{err}");
    assert!(err.to_string().contains("no commit"), "{err}");
    assert!(e.rows().is_empty());
}

fn conflict(e: &Env) {
    g(&e.git, e.path(), &["switch", "-q", "-c", "side"]);
    e.commit_file("a", "side\n", "side");
    g(&e.git, e.path(), &["switch", "-q", "main"]);
    e.commit_file("a", "main\n", "main");
}

#[test]
fn creation_is_refused_mid_merge() {
    let e = Env::new();
    conflict(&e);
    e.try_git(&["merge", "side"]);
    let err = e.create(Some("x"), None).unwrap_err();
    assert!(
        matches!(err, Error::Op(ops::Error::NotAllowed { .. })),
        "{err}"
    );
    e.nothing_changed(&["main", "side"]);
}

#[test]
fn creation_is_refused_mid_rebase() {
    let e = Env::new();
    conflict(&e);
    g(&e.git, e.path(), &["switch", "-q", "side"]);
    e.try_git(&["rebase", "main"]);
    let err = e.create(Some("x"), None).unwrap_err();
    assert!(
        matches!(err, Error::Op(ops::Error::NotAllowed { .. })),
        "{err}"
    );
    assert!(e.rows().is_empty());
    assert!(!e.branches().contains(&"x".to_owned()));
}

#[test]
fn the_store_error_is_carried_when_the_lookup_fails() {
    let e = Env::new();
    e.store
        .conn()
        .execute_batch("DROP TABLE workstream")
        .unwrap();
    let err = e.create(Some("x"), None).unwrap_err();
    assert!(matches!(err, Error::Store(_)), "{err}");
    assert_eq!(e.branches(), ["main"]);
}
