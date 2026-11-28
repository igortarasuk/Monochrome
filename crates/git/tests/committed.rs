#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::Path;

use common::*;
use mono_git::committed::{Committed, committed};
use mono_git::run::Git;
use mono_git::snapshot::snapshot;
use mono_git::state::ChangeKind;

fn layer(git: &Git, d: &Path) -> Option<Committed> {
    let snap = snapshot(git, d, 1).unwrap();
    committed(git, d, &snap).unwrap()
}

fn kinds(c: &Committed) -> Vec<(String, ChangeKind)> {
    let mut out: Vec<_> = c.changes.iter().map(|x| (x.path.clone(), x.kind)).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn local_commits_are_a_layer_until_pushed_and_a_new_branch_counts_from_its_fork() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("remote.git");
    std::fs::create_dir(&bare).unwrap();
    g(&git, &bare, &["init", "-q", "--bare", "-b", "main"]);
    let d = root.path().join("acme");
    std::fs::create_dir(&d).unwrap();
    init(&git, &d);
    std::fs::write(d.join("a.txt"), "one\n").unwrap();
    std::fs::write(d.join("old.txt"), "keep this line\nand this one\n").unwrap();
    commit_all(&git, &d, "base");
    g(
        &git,
        &d,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    );
    g(&git, &d, &["push", "-q", "-u", "origin", "main"]);
    assert_eq!(layer(&git, &d), None, "pushed: nothing to show");

    std::fs::write(d.join("a.txt"), "two\n").unwrap();
    std::fs::write(d.join("b.txt"), "new\n").unwrap();
    g(&git, &d, &["mv", "old.txt", "moved.txt"]);
    commit_all(&git, &d, "local");
    std::fs::write(d.join("c.txt"), "not committed\n").unwrap();
    let c = layer(&git, &d).expect("one local commit");
    assert_eq!(
        (c.label.as_str(), c.upstream, c.commits),
        ("origin/main", true, 1)
    );
    assert_eq!(
        kinds(&c),
        [
            ("a.txt".to_owned(), ChangeKind::Modified),
            ("b.txt".to_owned(), ChangeKind::Added),
            ("moved.txt".to_owned(), ChangeKind::Renamed),
        ],
        "only committed files; c.txt is the working tree's"
    );

    g(&git, &d, &["push", "-q"]);
    assert_eq!(layer(&git, &d), None, "after push the layer is gone");

    std::fs::remove_file(d.join("c.txt")).unwrap();
    g(&git, &d, &["switch", "-q", "-c", "feature"]);
    std::fs::write(d.join("a.txt"), "three\n").unwrap();
    commit_all(&git, &d, "feature work");
    let c = layer(&git, &d).expect("a branch with no upstream");
    assert_eq!(
        (c.label.as_str(), c.upstream, c.commits),
        ("origin/main", false, 1)
    );
    assert_eq!(kinds(&c), [("a.txt".to_owned(), ChangeKind::Modified)]);
}
