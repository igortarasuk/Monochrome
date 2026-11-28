#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use common::*;
use mono_git::run::Git;
use mono_git::search::{Limits, Query, list_files, replace, search, walk_files};

struct Env {
    _home: tempfile::TempDir,
    _root: tempfile::TempDir,
    git: Git,
    repo: PathBuf,
}

impl Env {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let git = isolated_git(home.path());
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("r");
        std::fs::create_dir_all(&repo).unwrap();
        init(&git, &repo);
        Env {
            _home: home,
            _root: root,
            git,
            repo,
        }
    }
    fn write(&self, name: &str, body: &str) {
        let p = self.repo.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    fn files(&self) -> Vec<String> {
        let v = list_files(&self.git, &self.repo).unwrap();
        v.iter().map(|p| p.display().to_string()).collect()
    }
}

fn q(text: &str) -> Query {
    Query {
        text: text.into(),
        ..Query::default()
    }
}

#[test]
fn the_list_has_tracked_and_untracked_files_but_not_ignored_ones() {
    let e = Env::new();
    e.write(".gitignore", "target/\n*.log\n");
    e.write("src/lib.rs", "pub fn x() {}\n");
    e.write("target/debug/out", "junk\n");
    e.write("run.log", "log\n");
    commit_all(&e.git, &e.repo, "first");
    e.write("src/new.rs", "new\n");
    e.write("src/also.log", "ignored\n");
    assert_eq!(e.files(), [".gitignore", "src/lib.rs", "src/new.rs"]);
}

#[test]
fn the_list_is_sorted_unique_and_keeps_awkward_names() {
    let e = Env::new();
    e.write("b.txt", "b\n");
    e.write("with space/ķľůč.txt", "k\n");
    e.write("a.txt", "a\n");
    commit_all(&e.git, &e.repo, "first");
    e.write("a.txt", "a changed\n");
    let files = e.files();
    assert_eq!(files, ["a.txt", "b.txt", "with space/ķľůč.txt"]);
}

#[test]
fn a_tracked_file_deleted_from_disk_is_listed_but_cannot_be_searched() {
    let e = Env::new();
    e.write("gone.txt", "needle\n");
    e.write("kept.txt", "needle\n");
    commit_all(&e.git, &e.repo, "first");
    std::fs::remove_file(e.repo.join("gone.txt")).unwrap();
    let files = list_files(&e.git, &e.repo).unwrap();
    assert_eq!(files.len(), 2);
    let none = AtomicBool::new(false);
    let hits = search(&e.repo, &files, &q("needle"), &Limits::default(), &none).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, PathBuf::from("kept.txt"));
}

#[test]
fn a_directory_that_is_not_a_repository_is_an_error() {
    let e = Env::new();
    let plain = tempfile::tempdir().unwrap();
    let r = list_files(
        &e.git.with_env("GIT_CEILING_DIRECTORIES", "/"),
        plain.path(),
    );
    assert!(r.is_err());
}

#[test]
fn a_folder_without_a_repository_is_walked_instead_of_listed() {
    let plain = tempfile::tempdir().unwrap();
    let root = plain.path();
    std::fs::create_dir_all(root.join("notes/deep")).unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/config"), "x\n").unwrap();
    std::fs::write(root.join("notes/deep/needle.md"), "a needle here\n").unwrap();
    std::fs::write(root.join("top.txt"), "nothing\n").unwrap();
    std::os::unix::fs::symlink(root.join("top.txt"), root.join("link.txt")).unwrap();
    let files = walk_files(root);
    assert_eq!(
        files,
        [
            PathBuf::from("notes/deep/needle.md"),
            PathBuf::from("top.txt")
        ]
    );
    let none = AtomicBool::new(false);
    let hits = search(root, &files, &q("needle"), &Limits::default(), &none).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, PathBuf::from("notes/deep/needle.md"));
}

#[test]
fn session_worktrees_are_neither_listed_nor_walked() {
    let e = Env::new();
    e.write("src/lib.rs", "pub fn x() {}\n");
    commit_all(&e.git, &e.repo, "first");
    let wt = e.repo.join(".monochrome-worktrees/0a0b0c0d");
    let wt_s = wt.to_str().unwrap();
    g(
        &e.git,
        &e.repo,
        &["worktree", "add", "-q", "-b", "mono/s1", wt_s],
    );
    std::fs::write(wt.join("loose.txt"), "x\n").unwrap();
    assert_eq!(e.files(), ["src/lib.rs"]);
    let walked = walk_files(&e.repo);
    assert!(
        walked
            .iter()
            .all(|p| !p.starts_with(".monochrome-worktrees")),
        "{walked:?}"
    );
    assert!(walked.contains(&PathBuf::from("src/lib.rs")));
}

#[test]
fn search_and_replace_never_touch_ignored_files() {
    let e = Env::new();
    e.write(".gitignore", "build/\n");
    e.write("src/a.rs", "let old = 1;\n");
    e.write("build/gen.rs", "let old = 2;\n");
    commit_all(&e.git, &e.repo, "first");
    let files = list_files(&e.git, &e.repo).unwrap();
    let none = AtomicBool::new(false);
    let hits = search(&e.repo, &files, &q("old"), &Limits::default(), &none).unwrap();
    assert_eq!(hits.len(), 1);
    let done = replace(&e.repo, &files, &q("old"), "new").unwrap();
    assert_eq!(done.count, 1);
    let read = |n: &str| std::fs::read_to_string(e.repo.join(n)).unwrap();
    assert_eq!(read("src/a.rs"), "let new = 1;\n");
    assert_eq!(read("build/gen.rs"), "let old = 2;\n");
}
