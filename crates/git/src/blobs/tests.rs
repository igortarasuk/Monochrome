use std::fs;
use std::path::PathBuf;

use super::*;

const X_BLOB: &str = "587be6b4c3f93f93c489c0111bba5596147a26cb";

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

fn put(root: &Path, rel: &str, text: &str) {
    let at = root.join(rel);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, text).unwrap();
}

fn sh(git: &Git, root: &Path, argv: &[&str]) -> String {
    let out = git.raw(root, argv, Duration::from_secs(20)).unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn repo() -> (tempfile::TempDir, Git) {
    let dir = tempfile::tempdir().unwrap();
    let git = git();
    let root = dir.path();
    sh(&git, root, &["init", "-q", "-b", "main"]);
    put(root, "a.txt", "x\n");
    put(root, "sub/b.rs", "fn b() {}\n");
    put(root, "docs/нотатка.md", "привіт\n");
    put(root, ".gitignore", "*.log\n");
    put(root, "ignored.log", "noise\n");
    std::os::unix::fs::symlink("a.txt", root.join("link")).unwrap();
    sh(&git, root, &["add", "-A"]);
    (dir, git)
}

fn keys(m: &BTreeMap<String, String>) -> Vec<&str> {
    m.keys().map(String::as_str).collect()
}

#[test]
fn staged_regular_files_are_listed_with_their_blob_ids() {
    let (dir, git) = repo();
    let root = dir.path();
    let got = working(&git, root).unwrap();
    assert_eq!(
        keys(&got),
        [".gitignore", "a.txt", "docs/нотатка.md", "sub/b.rs"],
        "no symlink, no ignored file, names unquoted"
    );
    assert_eq!(got["a.txt"], X_BLOB);
    assert_eq!(
        got["sub/b.rs"],
        sh(&git, root, &["hash-object", "sub/b.rs"])
    );
}

#[test]
fn the_working_copy_wins_over_the_index() {
    let (dir, git) = repo();
    let root = dir.path();
    put(root, "a.txt", "z\n");
    put(root, "new.rs", "fn new() {}\n");
    put(root, "other.log", "more noise\n");
    fs::remove_file(root.join("sub/b.rs")).unwrap();
    let got = working(&git, root).unwrap();
    assert_eq!(
        keys(&got),
        [".gitignore", "a.txt", "docs/нотатка.md", "new.rs"]
    );
    assert_ne!(got["a.txt"], X_BLOB, "edited, not staged");
    assert_eq!(got["a.txt"], sh(&git, root, &["hash-object", "a.txt"]));
    assert_eq!(got["new.rs"], sh(&git, root, &["hash-object", "new.rs"]));
}

#[test]
fn a_new_file_with_a_newline_in_its_name_is_left_out() {
    let (dir, git) = repo();
    let root = dir.path();
    put(root, "a\nodd.rs", "fn odd() {}\n");
    put(root, "fine.rs", "fn fine() {}\n");
    let got = working(&git, root).unwrap();
    assert!(got.contains_key("fine.rs"));
    assert!(got.keys().all(|k| !k.contains('\n')), "{:?}", keys(&got));
    assert_eq!(got["fine.rs"], sh(&git, root, &["hash-object", "fine.rs"]));
}

#[test]
fn a_folder_outside_any_repository_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let nested: PathBuf = dir.path().join("plain");
    fs::create_dir(&nested).unwrap();
    let git = git().with_env("GIT_CEILING_DIRECTORIES", dir.path());
    assert!(working(&git, &nested).is_err());
}
