#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::{Path, PathBuf};

use common::*;
use mono_git::ops::{
    Error, OpOutcome, blame, stash_apply, stash_drop, stash_list, stash_pop, stash_push,
    stash_show_stat,
};
use mono_git::run::{Git, GitError};
use mono_git::state::ConflictKind;

const T: std::time::Duration = std::time::Duration::from_secs(30);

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
        std::fs::write(repo.join("a"), "base\n").unwrap();
        commit_all(&git, &repo, "base");
        Env {
            _home: home,
            _root: root,
            git,
            repo,
        }
    }
    fn write(&self, name: &str, body: &str) {
        std::fs::write(self.repo.join(name), body).unwrap();
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.repo.join(name)).unwrap()
    }
    fn exists(&self, name: &str) -> bool {
        Path::new(&self.repo).join(name).exists()
    }
    fn stash(&self, msg: Option<&str>, untracked: bool) -> bool {
        stash_push(&self.git, &self.repo, msg, untracked).unwrap()
    }
    fn oid(&self, index: u32) -> String {
        let v = stash_list(&self.git, &self.repo).unwrap();
        match v.iter().find(|s| s.index == index) {
            Some(s) => s.oid.clone(),
            None => "0".repeat(40),
        }
    }
    fn apply(&self, index: u32) -> Result<OpOutcome, Error> {
        stash_apply(&self.git, &self.repo, index, &self.oid(index))
    }
    fn pop(&self, index: u32) -> Result<OpOutcome, Error> {
        stash_pop(&self.git, &self.repo, index, &self.oid(index))
    }
    fn drop(&self, index: u32) -> Result<(), Error> {
        stash_drop(&self.git, &self.repo, index, &self.oid(index))
    }
    fn messages(&self) -> Vec<String> {
        let v = stash_list(&self.git, &self.repo).unwrap();
        v.into_iter().map(|s| s.message).collect()
    }
}

#[test]
fn pushing_with_nothing_to_stash_reports_false() {
    let e = Env::new();
    assert!(!e.stash(Some("nothing"), false));
    assert!(e.messages().is_empty());
}

#[test]
fn push_stashes_tracked_changes_with_the_message() {
    let e = Env::new();
    e.write("a", "changed\n");
    assert!(e.stash(Some("  my wip  "), false));
    assert_eq!(e.read("a"), "base\n");
    let v = stash_list(&e.git, &e.repo).unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].index, 0);
    assert_eq!(v[0].message, "On main: my wip");
    assert_eq!(v[0].oid.len(), 40);
    assert!(v[0].time > 1_600_000_000);
}

#[test]
fn a_blank_or_missing_message_gets_gits_default() {
    let e = Env::new();
    for (n, msg) in [None, Some("   ")].into_iter().enumerate() {
        e.write("a", &format!("changed {n}\n"));
        assert!(e.stash(msg, false));
    }
    for m in e.messages() {
        assert!(m.starts_with("WIP on main: "), "{m}");
    }
}

#[test]
fn untracked_files_are_stashed_only_when_asked() {
    let e = Env::new();
    e.write("new.txt", "fresh\n");
    assert!(!e.stash(None, false));
    assert!(e.exists("new.txt"));
    assert!(e.stash(None, true));
    assert!(!e.exists("new.txt"));
    e.pop(0).unwrap();
    assert_eq!(e.read("new.txt"), "fresh\n");
}

#[test]
fn a_message_with_a_nul_byte_is_refused_before_git() {
    let e = Env::new();
    e.write("a", "changed\n");
    let r = stash_push(&e.git, &e.repo, Some("a\0b"), false);
    assert!(matches!(r, Err(Error::Invalid { .. })), "{r:?}");
    assert_eq!(e.read("a"), "changed\n");
}

#[test]
fn a_message_that_looks_like_an_option_is_only_a_message() {
    let e = Env::new();
    e.write("a", "changed\n");
    assert!(e.stash(Some("--include-untracked"), false));
    assert_eq!(e.messages(), ["On main: --include-untracked"]);
}

#[test]
fn apply_keeps_the_stash_and_pop_removes_it() {
    let e = Env::new();
    e.write("a", "changed\n");
    e.stash(Some("one"), false);
    let done = e.apply(0).unwrap();
    assert_eq!(done, OpOutcome::Done);
    assert_eq!(e.read("a"), "changed\n");
    assert_eq!(e.messages().len(), 1);
    e.write("a", "base\n");
    assert_eq!(e.pop(0).unwrap(), OpOutcome::Done);
    assert_eq!(e.read("a"), "changed\n");
    assert!(e.messages().is_empty());
}

#[test]
fn an_older_stash_is_reached_by_its_index() {
    let e = Env::new();
    e.write("a", "first\n");
    e.stash(Some("first"), false);
    e.write("a", "second\n");
    e.stash(Some("second"), false);
    assert_eq!(e.messages(), ["On main: second", "On main: first"]);
    e.pop(1).unwrap();
    assert_eq!(e.read("a"), "first\n");
    assert_eq!(e.messages(), ["On main: second"]);
}

#[test]
fn pop_on_a_conflict_reports_the_paths_and_keeps_the_stash() {
    let e = Env::new();
    e.write("a", "stashed\n");
    e.stash(Some("clash"), false);
    e.write("a", "committed\n");
    commit_all(&e.git, &e.repo, "other");
    match e.pop(0).unwrap() {
        OpOutcome::Conflicted(c) => {
            assert_eq!(c.len(), 1);
            assert_eq!(c[0].path, "a");
            assert_eq!(c[0].kind, ConflictKind::BothModified);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(e.messages(), ["On main: clash"]);
}

#[test]
fn apply_on_a_conflict_reports_the_paths_too() {
    let e = Env::new();
    e.write("a", "stashed\n");
    e.stash(Some("clash"), false);
    e.write("a", "committed\n");
    commit_all(&e.git, &e.repo, "other");
    let r = e.apply(0).unwrap();
    assert!(matches!(r, OpOutcome::Conflicted(c) if c[0].path == "a"));
}

#[test]
fn apply_over_local_changes_is_a_git_error_not_a_conflict() {
    let e = Env::new();
    e.write("a", "stashed\n");
    e.stash(None, false);
    e.write("a", "dirty\n");
    let r = e.apply(0);
    assert!(
        matches!(r, Err(Error::Git(GitError::Failed { .. }))),
        "{r:?}"
    );
    assert_eq!(e.read("a"), "dirty\n");
}

#[test]
fn a_missing_index_is_a_stale_stash_for_every_verb() {
    let e = Env::new();
    assert!(matches!(
        e.apply(3),
        Err(Error::StaleStash { index: 3, .. })
    ));
    assert!(matches!(e.pop(3), Err(Error::StaleStash { index: 3, .. })));
    assert!(matches!(e.drop(3), Err(Error::StaleStash { index: 3, .. })));
    assert!(stash_show_stat(&e.git, &e.repo, 3).is_err());
}

#[test]
fn a_stale_index_is_refused_after_another_stash_is_pushed() {
    let e = Env::new();
    e.write("a", "first\n");
    e.stash(Some("first"), false);
    let listed = e.oid(0);
    e.write("a", "second\n");
    e.stash(Some("second"), false);
    let r = stash_drop(&e.git, &e.repo, 0, &listed);
    assert!(
        matches!(r, Err(Error::StaleStash { index: 0, .. })),
        "{r:?}"
    );
    let r = stash_pop(&e.git, &e.repo, 0, &listed);
    assert!(matches!(r, Err(Error::StaleStash { .. })), "{r:?}");
    let r = stash_apply(&e.git, &e.repo, 0, &listed);
    assert!(matches!(r, Err(Error::StaleStash { .. })), "{r:?}");
    assert_eq!(e.messages(), ["On main: second", "On main: first"]);
    assert_eq!(e.read("a"), "base\n");
    stash_drop(&e.git, &e.repo, 1, &listed).unwrap();
    assert_eq!(e.messages(), ["On main: second"]);
}

#[test]
fn an_empty_or_wrong_oid_never_matches() {
    let e = Env::new();
    e.write("a", "changed\n");
    e.stash(None, false);
    for bad in ["", "abc", &"f".repeat(40)] {
        let r = stash_drop(&e.git, &e.repo, 0, bad);
        assert!(matches!(r, Err(Error::StaleStash { .. })), "{bad:?}");
    }
    assert_eq!(e.messages().len(), 1);
}

#[test]
fn apply_and_pop_are_refused_while_merging_but_drop_is_not() {
    let e = Env::new();
    e.write("a", "stashed\n");
    e.stash(Some("s"), false);
    g(&e.git, &e.repo, &["switch", "-q", "-c", "feat"]);
    e.write("a", "feat\n");
    commit_all(&e.git, &e.repo, "feat");
    g(&e.git, &e.repo, &["switch", "-q", "main"]);
    e.write("a", "main\n");
    commit_all(&e.git, &e.repo, "main");
    let _ = e.git.raw(&e.repo, &["merge", "feat"], T);
    for r in [e.apply(0), e.pop(0)] {
        assert!(
            matches!(r, Err(Error::Invalid { what: "stash", .. })),
            "{r:?}"
        );
    }
    assert_eq!(e.messages().len(), 1);
    e.drop(0).unwrap();
    assert!(e.messages().is_empty());
}

#[test]
fn drop_removes_one_entry_and_shifts_the_rest() {
    let e = Env::new();
    for name in ["one", "two", "three"] {
        e.write("a", &format!("{name}\n"));
        e.stash(Some(name), false);
    }
    e.drop(1).unwrap();
    assert_eq!(e.messages(), ["On main: three", "On main: one"]);
    assert_eq!(e.read("a"), "base\n");
}

#[test]
fn show_stat_lists_tracked_and_untracked_files() {
    let e = Env::new();
    e.write("a", "changed\n");
    e.write("new.txt", "fresh\n");
    e.stash(Some("both"), true);
    let stat = stash_show_stat(&e.git, &e.repo, 0).unwrap();
    assert!(stat.contains("a       |"), "{stat}");
    assert!(stat.contains("new.txt |"), "{stat}");
    assert!(stat.contains("2 files changed"), "{stat}");
}

#[test]
fn blame_names_each_line_and_marks_the_uncommitted_one() {
    let e = Env::new();
    e.write("notes.md", "one\ntwo\n");
    commit_all(&e.git, &e.repo, "Add notes");
    e.write("notes.md", "one\ntwo changed\nthree\n");
    let v = blame(&e.git, &e.repo, "notes.md", T).unwrap();
    assert_eq!(v.len(), 3);
    assert_eq!(v[0].line, 1);
    assert_eq!(v[0].author, "Acme Dev");
    assert_eq!(v[0].author_mail, "dev@example.com");
    assert_eq!(v[0].summary, "Add notes");
    assert_eq!(v[0].oid.as_ref().map(String::len), Some(40));
    assert!(v[0].author_time > 1_600_000_000);
    assert_eq!(v[1].oid, None);
    assert_eq!(v[1].previous, v[0].oid);
    assert_eq!(v[2].oid, None);
    assert_eq!(v[2].line, 3);
}

#[test]
fn blame_of_an_untracked_or_bad_path_is_an_error() {
    let e = Env::new();
    e.write("loose.txt", "x\n");
    let r = blame(&e.git, &e.repo, "loose.txt", T);
    assert!(
        matches!(r, Err(Error::Git(GitError::Failed { .. }))),
        "{r:?}"
    );
    assert!(matches!(
        blame(&e.git, &e.repo, "", T),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(
        blame(&e.git, &e.repo, "a\0b", T),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn blame_treats_a_leading_dash_as_a_file_name() {
    let e = Env::new();
    e.write("-n", "dash\n");
    commit_all(&e.git, &e.repo, "dash");
    let v = blame(&e.git, &e.repo, "-n", T).unwrap();
    assert_eq!(v.len(), 1);
}
