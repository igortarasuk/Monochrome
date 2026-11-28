#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use mono_git::parse::cat_file::Entry;
use mono_git::run::Git;
use mono_git::{base, committed, ops, read, sync};

const WAIT: Duration = Duration::from_secs(30);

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
        init(&git, root.path());
        Self {
            _home: home,
            root,
            git,
        }
    }

    fn dir(&self) -> &Path {
        self.root.path()
    }

    fn commit(&self, file: &str, text: &str) {
        std::fs::write(self.dir().join(file), text).unwrap();
        commit_all(&self.git, self.dir(), file);
    }

    fn out(&self, argv: &[&str]) -> String {
        let o = self.git.raw(self.dir(), argv, WAIT).unwrap();
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    }
}

#[test]
fn a_branch_names_its_remote_and_the_remote_its_url() {
    let e = Env::new();
    e.commit("a", "1\n");
    assert_eq!(read::branch_remote(&e.git, e.dir(), "main"), None);
    g(
        &e.git,
        e.dir(),
        &["remote", "add", "up", "https://example.com/x.git"],
    );
    g(&e.git, e.dir(), &["config", "branch.main.remote", "up"]);
    assert_eq!(
        read::branch_remote(&e.git, e.dir(), "main").as_deref(),
        Some("up")
    );
    g(&e.git, e.dir(), &["config", "branch.main.remote", "."]);
    assert_eq!(read::branch_remote(&e.git, e.dir(), "main"), None);
    assert_eq!(
        read::remote_url(&e.git, e.dir(), "up").unwrap(),
        "https://example.com/x.git"
    );
    assert!(read::remote_url(&e.git, e.dir(), "nope").is_err());
}

#[test]
fn tips_roots_and_reflogs_read_back() {
    let e = Env::new();
    e.commit("a", "1\n");
    let first = e.out(&["rev-parse", "HEAD"]);
    e.commit("b", "2\n");
    let second = e.out(&["rev-parse", "HEAD"]);
    g(&e.git, e.dir(), &["branch", "side", &first]);
    assert_eq!(
        read::root_commits(&e.git, e.dir()).unwrap(),
        [first.as_str()]
    );
    let mut tips = read::head_tips(&e.git, e.dir()).unwrap();
    tips.sort();
    assert_eq!(
        tips,
        [
            ("main".to_owned(), second.clone()),
            ("side".to_owned(), first.clone())
        ]
    );
    assert_eq!(
        read::reflog(&e.git, e.dir(), "main").unwrap(),
        [second.as_str(), first.as_str()]
    );
    assert_eq!(sync::branch_tip(&e.git, e.dir(), "side"), Some(first));
    assert_eq!(sync::branch_tip(&e.git, e.dir(), "gone"), None);
    assert!(sync::exists(&e.git, e.dir(), "refs/heads/main"));
    assert!(!sync::exists(&e.git, e.dir(), "refs/heads/gone"));
    assert!(read::reflog(&e.git, e.dir(), "gone").is_err());
}

#[test]
fn files_hash_and_head_blobs_are_found_or_missing() {
    let e = Env::new();
    e.commit("a.txt", "x\n");
    let blob = e.out(&["rev-parse", "HEAD:a.txt"]);
    std::fs::write(e.dir().join("new.txt"), "x\n").unwrap();
    let ids = read::hash_files(&e.git, e.dir(), &["a.txt", "new.txt"]).unwrap();
    assert_eq!(ids, [blob.clone(), blob.clone()]);
    assert!(read::hash_files(&e.git, e.dir(), &["gone.txt"]).is_err());
    let got = read::blobs_at_head(&e.git, e.dir(), &["a.txt", "gone", "a\nb"]).unwrap();
    assert_eq!(
        got,
        [
            Entry::Found {
                id: blob,
                kind: "blob".into()
            },
            Entry::Missing,
            Entry::Missing
        ]
    );
    assert!(
        read::blobs_at_head(&e.git, e.dir(), &[])
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        read::blobs_at_head(&e.git, e.dir(), &["a\nb"]).unwrap(),
        [Entry::Missing]
    );
}

#[test]
fn staged_and_range_text_are_empty_when_there_is_nothing() {
    let e = Env::new();
    e.commit("a", "1\n");
    assert_eq!(
        read::staged_text(&e.git, e.dir()),
        read::StagedText::default()
    );
    std::fs::write(e.dir().join("a"), "2\n").unwrap();
    g(&e.git, e.dir(), &["add", "a"]);
    let staged = read::staged_text(&e.git, e.dir());
    assert!(staged.stat.contains("a |"));
    assert!(staged.patch.contains("+2"));
    commit_all(&e.git, e.dir(), "second");
    g(&e.git, e.dir(), &["branch", "base", "HEAD~1"]);
    let range = read::range_text(&e.git, e.dir(), "base");
    assert_eq!(range.subjects.trim(), "second");
    assert!(range.stat.contains("a |"));
    assert!(range.patch.contains("+2"));
    assert_eq!(
        read::range_text(&e.git, e.dir(), "no-such-ref"),
        read::RangeText::default()
    );
}

#[test]
fn the_compare_ref_prefers_a_remote_tracking_branch() {
    let e = Env::new();
    e.commit("a", "1\n");
    assert_eq!(
        base::compare_ref(&e.git, e.dir(), Some("origin"), "main"),
        "main"
    );
    assert_eq!(base::compare_ref(&e.git, e.dir(), None, "main"), "main");
    g(
        &e.git,
        e.dir(),
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    assert_eq!(
        base::compare_ref(&e.git, e.dir(), Some("origin"), "main"),
        "origin/main"
    );
}

#[test]
fn switching_forcing_and_fetching_branches() {
    let e = Env::new();
    e.commit("a", "1\n");
    let first = e.out(&["rev-parse", "HEAD"]);
    e.commit("b", "2\n");
    let origin = tempfile::tempdir().unwrap();
    g(
        &e.git,
        origin.path(),
        &["init", "-q", "--bare", "-b", "main"],
    );
    let url = origin.path().to_str().unwrap();
    g(&e.git, e.dir(), &["remote", "add", "origin", url]);
    g(&e.git, e.dir(), &["push", "-q", "origin", "main"]);
    ops::fetch(&e.git, e.dir(), "origin", WAIT).unwrap();
    assert!(ops::fetch(&e.git, e.dir(), "nope", WAIT).is_err());
    ops::switch_new(&e.git, e.dir(), "topic", Some("origin/main")).unwrap();
    assert_eq!(e.out(&["branch", "--show-current"]), "topic");
    let tracked = e
        .git
        .raw(e.dir(), &["config", "--get", "branch.topic.remote"], WAIT);
    assert!(tracked.is_err(), "--no-track leaves no upstream");
    ops::switch_new(&e.git, e.dir(), "plain", None).unwrap();
    assert_eq!(e.out(&["branch", "--show-current"]), "plain");
    ops::force_branch(&e.git, e.dir(), "main", &first).unwrap();
    assert_eq!(e.out(&["rev-parse", "main"]), first);
    assert!(ops::switch_new(&e.git, e.dir(), "plain", None).is_err());
}

#[test]
fn a_branch_work_is_the_range_the_merge_brought_in() {
    let e = Env::new();
    e.commit("base", "0\n");
    g(&e.git, e.dir(), &["switch", "-q", "-c", "feat"]);
    e.commit("one", "1\n");
    e.commit("two", "2\n");
    g(&e.git, e.dir(), &["switch", "-q", "main"]);
    e.commit("main-only", "m\n");
    let open = sync::branch_work(&e.git, e.dir(), "main", "feat")
        .unwrap()
        .unwrap();
    let subjects: Vec<&str> = open.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(
        subjects,
        ["one", "two"],
        "since the fork point, oldest first"
    );
    assert_eq!(open[1].files, ["two"]);
    g(
        &e.git,
        e.dir(),
        &["merge", "-q", "--no-ff", "-m", "land", "feat"],
    );
    let landed = sync::branch_work(&e.git, e.dir(), "main", "feat")
        .unwrap()
        .unwrap();
    assert_eq!(landed, open);
    assert_eq!(
        sync::branch_work(&e.git, e.dir(), "main", "gone").unwrap(),
        None
    );
    let lone = sync::branch_work(&e.git, e.dir(), "absent-default", "main")
        .unwrap()
        .unwrap();
    assert_eq!(lone.len(), 1, "no default branch: the tip alone");
}

#[test]
fn commits_between_two_instants_list_their_files() {
    let e = Env::new();
    e.commit("a", "1\n");
    let all = committed::between(
        &e.git,
        e.dir(),
        "2000-01-01T00:00:00Z",
        "2037-01-01T00:00:00Z",
    )
    .unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].1, ["a"]);
    let none = committed::between(
        &e.git,
        e.dir(),
        "2000-01-01T00:00:00Z",
        "2000-01-02T00:00:00Z",
    )
    .unwrap();
    assert!(none.is_empty());
}
