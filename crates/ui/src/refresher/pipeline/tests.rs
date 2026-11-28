use std::path::PathBuf;

use mono_core::domain::{Repo, RepoMeta};

use super::*;
use crate::testing::isolated_git;

fn registered(dir: &Path, origin: bool) -> (Store, Git, Repo) {
    let (repo, home) = (dir.join("repo"), dir.join("home"));
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let git = isolated_git(&home);
    let g = |argv: &[&str]| {
        git.raw(&repo, argv, Duration::from_secs(30)).unwrap();
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["commit", "-q", "--allow-empty", "-m", "base"]);
    if origin {
        g(&[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widget.git",
        ]);
    }
    let store = Store::open(&dir.join("m.db")).unwrap();
    let row = Repo {
        id: RepoId::new(),
        path: repo.canonicalize().unwrap(),
        name: "widget".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &row).unwrap();
    (store, git, row)
}

fn run(git: &Git, path: &Path, argv: &[&str]) {
    git.raw(path, argv, Duration::from_secs(30)).unwrap();
}

#[test]
fn the_target_is_the_row_the_origin_and_the_current_branch() {
    let dir = tempfile::tempdir().unwrap();
    let (store, git, row) = registered(dir.path(), true);
    let want = Target {
        path: row.path.clone(),
        origin_url: "https://github.com/acme/widget.git".into(),
        branch: "main".into(),
    };
    assert_eq!(lookup(&store, &git, row.id), Some(want));
    run(&git, &row.path, &["switch", "-q", "-c", "feat/x"]);
    let found = lookup(&store, &git, row.id).unwrap();
    assert_eq!(found.branch, "feat/x", "read at each call, not kept");
}

#[test]
fn a_detached_head_has_no_branch_to_ask_about() {
    let dir = tempfile::tempdir().unwrap();
    let (store, git, row) = registered(dir.path(), true);
    run(&git, &row.path, &["checkout", "-q", "--detach"]);
    assert_eq!(current_branch(&git, &row.path), None);
    assert_eq!(lookup(&store, &git, row.id), None);
}

#[test]
fn an_unborn_branch_has_no_branch_to_ask_about() {
    let dir = tempfile::tempdir().unwrap();
    let (store, git, row) = registered(dir.path(), true);
    run(&git, &row.path, &["checkout", "-q", "--orphan", "fresh"]);
    assert_eq!(current_branch(&git, &row.path), None);
    assert_eq!(lookup(&store, &git, row.id), None);
}

#[test]
fn a_repository_without_origin_or_row_or_directory_has_no_target() {
    let dir = tempfile::tempdir().unwrap();
    let (store, git, row) = registered(dir.path(), false);
    assert_eq!(current_branch(&git, &row.path), Some("main".into()));
    assert_eq!(lookup(&store, &git, row.id), None, "no origin");
    assert_eq!(lookup(&store, &git, RepoId::new()), None, "not registered");
    assert_eq!(current_branch(&git, &PathBuf::from("/nonexistent/x")), None);
}

#[test]
fn a_start_whose_git_settings_are_unreadable_says_so() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("bad.db");
    crate::testing::corrupt_settings(&db);
    let key =
        super::super::wanted(&super::super::Period::every(60), true, vec![RepoId::new()]).unwrap();
    let runners = no_tools();
    let cache = Arc::new(PipelineCache::new());
    let e = start(
        &db,
        OsStr::new(""),
        &Bus::new(),
        runners,
        cache,
        &key,
        rt.handle(),
    )
    .err();
    assert!(e.is_some_and(|e| e.contains("git settings")));
}

#[test]
fn a_start_that_cannot_open_the_database_says_so() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let key =
        super::super::wanted(&super::super::Period::every(60), true, vec![RepoId::new()]).unwrap();
    let runners = no_tools();
    let cache = Arc::new(PipelineCache::new());
    let search = crate::testing::git_search();
    let e = start(
        dir.path(),
        &search,
        &Bus::new(),
        runners,
        cache,
        &key,
        rt.handle(),
    )
    .err();
    assert!(e.is_some_and(|e| !e.is_empty()));
}

fn no_tools() -> RunnerFor {
    Arc::new(|forge| Err(mono_agents::forge::Error::MissingTool(forge.tool())))
}

#[test]
fn runners_without_tools_name_the_missing_tool() {
    let runners = no_tools();
    let err = runners(mono_agents::forge::Forge::GitHub).err().unwrap();
    assert!(matches!(err, mono_agents::forge::Error::MissingTool(_)));
}
