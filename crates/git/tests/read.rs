#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use mono_git::graph::layout;
use mono_git::ops::{Error, OpOutcome, OpRequest, Policy, apply};
use mono_git::parse::branch::{FORMAT, parse_branches};
use mono_git::parse::diff::{FileStatus, LineKind};
use mono_git::read::{self, RefScope};
use mono_git::run::Git;
use mono_git::snapshot::snapshot;
use mono_git::state::{HeadState, Op};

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
    fn dir(&self, name: &str) -> PathBuf {
        let d = self.root.path().join(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn repo(&self, name: &str) -> PathBuf {
        let d = self.dir(name);
        init(&self.git, &d);
        d
    }
    fn g(&self, d: &Path, argv: &[&str]) {
        g(&self.git, d, argv);
    }
    fn out(&self, d: &Path, argv: &[&str]) -> Vec<u8> {
        self.git
            .run(d, argv, Duration::from_secs(60))
            .unwrap_or_else(|e| panic!("{e}"))
            .stdout
    }
    fn write(d: &Path, file: &str, body: &str) {
        std::fs::write(d.join(file), body).unwrap();
    }
}

fn policy() -> Policy {
    Policy {
        default_branch: "main".into(),
        direct_commits_allowed: true,
        remote: None,
    }
}

fn letters(upper: &[usize]) -> String {
    (0..20)
        .map(|i| {
            let c = char::from(b'a' + u8::try_from(i).unwrap());
            if upper.contains(&i) {
                format!("{}\n", c.to_ascii_uppercase())
            } else {
                format!("{c}\n")
            }
        })
        .collect()
}

#[test]
fn empty_repository_has_an_empty_log() {
    let e = Env::new();
    let d = e.repo("r");
    assert!(read::log(&e.git, &d, 5000).unwrap().is_empty());
    let b = read::branches(&e.git, &d, None).unwrap();
    assert!(b.list.is_empty() && b.default.is_none());
}

#[test]
fn log_covers_all_branches_and_lays_out() {
    let e = Env::new();
    let d = e.repo("r");
    Env::write(&d, "a", "1\n");
    commit_all(&e.git, &d, "base");
    e.g(&d, &["switch", "-q", "-c", "feat"]);
    Env::write(&d, "b", "2\n");
    commit_all(&e.git, &d, "feat work");
    e.g(&d, &["switch", "-q", "main"]);
    Env::write(&d, "c", "3\n");
    commit_all(&e.git, &d, "main work");
    e.g(&d, &["tag", "v1"]);
    let log = read::log(&e.git, &d, 5000).unwrap();
    assert_eq!(log.len(), 3);
    assert!(log.iter().any(|c| c.subject == "feat work"));
    assert!(log.iter().any(|c| c.refs.iter().any(|r| r == "tag: v1")));
    let g = layout(&log);
    assert_eq!(g.lane_count, 2);
    assert_eq!(read::log(&e.git, &d, 1).unwrap().len(), 1);
    assert!(read::remotes(&e.git, &d).unwrap().is_empty());
    e.g(
        &d,
        &["remote", "add", "origin", "https://example.com/acme.git"],
    );
    assert_eq!(read::remotes(&e.git, &d).unwrap(), ["origin"]);
}

#[test]
fn the_current_branch_log_follows_head_and_a_switch_changes_it() {
    let e = Env::new();
    let d = e.repo("r");
    let subjects = |d: &Path| -> Vec<String> {
        let log = read::log_in(&e.git, d, 5000, RefScope::Head).unwrap();
        log.into_iter().map(|c| c.subject).collect()
    };
    assert!(subjects(&d).is_empty(), "an unborn HEAD has no log");
    Env::write(&d, "a", "1\n");
    commit_all(&e.git, &d, "base");
    e.g(&d, &["switch", "-q", "-c", "feat"]);
    Env::write(&d, "b", "2\n");
    commit_all(&e.git, &d, "feat work");
    e.g(&d, &["switch", "-q", "main"]);
    Env::write(&d, "c", "3\n");
    commit_all(&e.git, &d, "main work");
    assert_eq!(subjects(&d), ["main work", "base"]);
    e.g(&d, &["switch", "-q", "feat"]);
    assert_eq!(subjects(&d), ["feat work", "base"]);
    let feat = read::log_in(&e.git, &d, 5000, RefScope::Head).unwrap();
    assert!(
        feat[0].refs.iter().any(|r| r.contains("feat")),
        "the tip keeps its chips: {:?}",
        feat[0].refs
    );
    assert_eq!(RefScope::default(), RefScope::Head);
}

#[test]
fn the_log_hides_foreign_refs_until_all_refs_is_asked() {
    let e = Env::new();
    let d = e.repo("r");
    Env::write(&d, "a", "1\n");
    commit_all(&e.git, &d, "base");
    Env::write(&d, "b", "2\n");
    commit_all(&e.git, &d, "tool checkpoint");
    let name = "refs/tool/checkpoints/u1/u2/after";
    e.g(&d, &["update-ref", name, "HEAD"]);
    e.g(&d, &["reset", "-q", "--hard", "HEAD~1"]);
    Env::write(&d, "a", "changed\n");
    e.g(&d, &["stash", "push", "-q"]);
    let subjects = |scope| -> Vec<String> {
        let log = read::log_in(&e.git, &d, 5000, scope).unwrap();
        log.into_iter().map(|c| c.subject).collect()
    };
    assert_eq!(subjects(RefScope::Standard), ["base"]);
    assert_eq!(read::log(&e.git, &d, 5000).unwrap().len(), 1);
    assert_eq!(subjects(RefScope::All), ["tool checkpoint", "base"]);
    let all = read::log_in(&e.git, &d, 5000, RefScope::All).unwrap();
    assert_eq!(all[0].refs, [name]);
    let p = read::log_path_in(&e.git, &d, "b", 5000, RefScope::Standard).unwrap();
    assert!(p.is_empty());
    let p = read::log_path_in(&e.git, &d, "b", 5000, RefScope::All).unwrap();
    assert_eq!(p.len(), 1);
    assert!(read::log_path(&e.git, &d, "b", 5000).unwrap().is_empty());
}

#[test]
fn diff_path_staged_unstaged_and_show() {
    let e = Env::new();
    let d = e.repo("r");
    Env::write(&d, "l.txt", &letters(&[]));
    Env::write(&d, "ýŋä ƒáĵľú.txt", "x\n");
    commit_all(&e.git, &d, "base");
    Env::write(&d, "l.txt", &letters(&[1]));
    e.g(&d, &["add", "l.txt"]);
    Env::write(&d, "l.txt", &letters(&[1, 15]));
    Env::write(&d, "ýŋä ƒáĵľú.txt", "y\n");

    let staged = read::diff_path(&e.git, &d, "l.txt", true).unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].hunks.len(), 1);
    assert!(
        staged[0].hunks[0]
            .lines
            .iter()
            .any(|l| l.kind == LineKind::Added && l.text() == "B")
    );
    let unstaged = read::diff_path(&e.git, &d, "l.txt", false).unwrap();
    assert_eq!(unstaged[0].hunks.len(), 1);
    assert!(unstaged[0].hunks[0].lines.iter().any(|l| l.text() == "P"));
    let accented = read::diff_path(&e.git, &d, "ýŋä ƒáĵľú.txt", false).unwrap();
    assert_eq!(accented[0].path(), "ýŋä ƒáĵľú.txt");
    assert!(
        read::diff_path(&e.git, &d, "nothing", false)
            .unwrap()
            .is_empty()
    );

    commit_all(&e.git, &d, "second");
    let head = String::from_utf8(e.out(&d, &["rev-parse", "HEAD"])).unwrap();
    let shown = read::show_commit(&e.git, &d, head.trim()).unwrap();
    assert_eq!(shown.commit.subject, "second");
    assert_eq!(shown.files.len(), 2);
    assert!(read::show_commit(&e.git, &d, "--all").is_err());

    let root = String::from_utf8(e.out(&d, &["rev-list", "--max-parents=0", "HEAD"])).unwrap();
    let first = read::show_commit(&e.git, &d, root.trim()).unwrap();
    assert!(first.files.iter().all(|f| f.status == FileStatus::Added));
}

#[test]
fn branch_list_from_real_for_each_ref() {
    let e = Env::new();
    let remote = e.dir("remote.git");
    e.g(&remote, &["init", "-q", "--bare", "-b", "main"]);
    let d = e.repo("r");
    Env::write(&d, "a", "1\n");
    commit_all(&e.git, &d, "base");
    let remote_s = remote.to_str().unwrap();
    e.g(&d, &["remote", "add", "origin", remote_s]);
    e.g(&d, &["push", "-q", "-u", "origin", "main"]);

    e.g(&d, &["branch", "merged"]);
    e.g(&d, &["switch", "-q", "-c", "tracked"]);
    Env::write(&d, "t", "1\n");
    commit_all(&e.git, &d, "tracked one");
    e.g(&d, &["push", "-q", "-u", "origin", "tracked"]);
    Env::write(&d, "t", "2\n");
    commit_all(&e.git, &d, "tracked two");
    let other = e.dir("other");
    e.g(&other, &["clone", "-q", remote_s, "."]);
    e.g(&other, &["switch", "-q", "tracked"]);
    Env::write(&other, "u", "1\n");
    commit_all(&e.git, &other, "remote only");
    e.g(&other, &["push", "-q", "origin", "tracked"]);
    e.g(&d, &["fetch", "-q", "origin"]);
    e.g(&d, &["switch", "-q", "-c", "doomed", "main"]);
    e.g(&d, &["push", "-q", "-u", "origin", "doomed"]);
    e.g(&other, &["push", "-q", "origin", "--delete", "doomed"]);
    e.g(&d, &["fetch", "-q", "--prune", "origin"]);
    e.g(&d, &["switch", "-q", "main"]);

    let fmt = format!("--format={FORMAT}");
    let raw = e.out(&d, &["for-each-ref", &fmt, "--sort=refname", "refs/heads"]);
    let list = parse_branches(&raw).unwrap();
    let names: Vec<&str> = list.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["doomed", "main", "merged", "tracked"]);
    let by = |n: &str| list.iter().find(|b| b.name == n).unwrap();
    assert!(by("main").head && !by("merged").head);
    assert_eq!(by("main").upstream.as_deref(), Some("origin/main"));
    assert_eq!(by("merged").upstream, None);
    let t = by("tracked");
    assert_eq!((t.ahead, t.behind, t.upstream_gone), (1, 1, false));
    assert_eq!(t.subject, "tracked two");
    assert!(by("doomed").upstream_gone);
    assert_eq!(by("main").oid.len(), 40);

    let b = read::branches(&e.git, &d, None).unwrap();
    assert_eq!(b.list, list);
    assert_eq!(b.default.as_deref(), Some("main"));
    assert_eq!(b.is_merged("merged"), Some(true));
    assert_eq!(b.is_merged("doomed"), Some(true));
    assert_eq!(b.is_merged("tracked"), Some(false));
    let none = read::branches(&e.git, &d, Some("nope")).unwrap();
    assert_eq!(none.default, None);
    assert_eq!(none.is_merged("merged"), None);
}

#[test]
fn stage_one_hunk_of_two_then_unstage_it() {
    let e = Env::new();
    let d = e.repo("r");
    Env::write(&d, "l.txt", &letters(&[]));
    commit_all(&e.git, &d, "base");
    e.g(&d, &["switch", "-q", "-c", "feat"]);
    Env::write(&d, "l.txt", &letters(&[1, 15]));
    let files = read::diff_path(&e.git, &d, "l.txt", false).unwrap();
    assert_eq!(files[0].hunks.len(), 2);
    let patch = files[0].hunk_patch(1).unwrap();
    let snap = snapshot(&e.git, &d, 1).unwrap();
    let r = apply(
        &e.git,
        &d,
        &snap,
        &policy(),
        &OpRequest::StagePatch { patch },
    );
    assert_eq!(r.unwrap(), OpOutcome::Done);
    let s = snapshot(&e.git, &d, 2).unwrap();
    assert!(s.staged.iter().any(|c| c.path == "l.txt"));
    assert!(s.unstaged.iter().any(|c| c.path == "l.txt"));
    let staged = read::diff_path(&e.git, &d, "l.txt", true).unwrap();
    assert_eq!(staged[0].hunks.len(), 1);
    assert!(staged[0].hunks[0].lines.iter().any(|l| l.text() == "P"));

    let patch = staged[0].hunk_patch(0).unwrap();
    let r = apply(
        &e.git,
        &d,
        &s,
        &policy(),
        &OpRequest::UnstagePatch { patch },
    );
    assert_eq!(r.unwrap(), OpOutcome::Done);
    let s = snapshot(&e.git, &d, 3).unwrap();
    assert!(s.staged.is_empty());
    assert!(s.unstaged.iter().any(|c| c.path == "l.txt"));

    let bad = OpRequest::StagePatch {
        patch: b"rm -rf /".to_vec(),
    };
    assert!(matches!(
        apply(&e.git, &d, &s, &policy(), &bad),
        Err(Error::Invalid { .. })
    ));
    assert_eq!(
        OpRequest::UnstagePatch { patch: Vec::new() }.op(),
        Op::Unstage
    );
}

#[test]
fn patch_ops_follow_stage_permission() {
    let e = Env::new();
    let d = e.repo("r");
    Env::write(&d, "a", "1\n");
    commit_all(&e.git, &d, "base");
    let head = String::from_utf8(e.out(&d, &["rev-parse", "HEAD"])).unwrap();
    e.g(&d, &["checkout", "-q", head.trim()]);
    Env::write(&d, "a", "2\n");
    let files = read::diff_path(&e.git, &d, "a", false).unwrap();
    let patch = files[0].hunk_patch(0).unwrap();
    let s = snapshot(&e.git, &d, 1).unwrap();
    assert!(matches!(s.head, HeadState::Detached { .. }));
    match apply(&e.git, &d, &s, &policy(), &OpRequest::StagePatch { patch }) {
        Err(Error::NotAllowed { op, .. }) => assert_eq!(op, Op::Stage),
        other => panic!("{other:?}"),
    }
}

#[test]
fn delete_only_merged_branches_never_forced() {
    let e = Env::new();
    let d = e.repo("r");
    Env::write(&d, "a", "1\n");
    commit_all(&e.git, &d, "base");
    e.g(&d, &["branch", "done"]);
    e.g(&d, &["switch", "-q", "-c", "wip"]);
    Env::write(&d, "w", "1\n");
    commit_all(&e.git, &d, "wip");
    e.g(&d, &["switch", "-q", "main"]);
    let del = |name: &str| {
        let s = snapshot(&e.git, &d, 1).unwrap();
        apply(
            &e.git,
            &d,
            &s,
            &policy(),
            &OpRequest::DeleteMergedBranch {
                name: name.into(),
                oid: tip(&e, &d, if name.starts_with('-') { "main" } else { name }),
            },
        )
    };
    assert!(matches!(del("wip"), Err(Error::Invalid { .. })));
    assert!(matches!(del("main"), Err(Error::Invalid { .. })));
    assert!(matches!(del("-D"), Err(Error::Invalid { .. })));
    assert_eq!(del("done").unwrap(), OpOutcome::Done);
    let b = read::branches(&e.git, &d, Some("main")).unwrap();
    let names: Vec<&str> = b.list.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["main", "wip"]);
    e.g(&d, &["switch", "-q", "-c", "here"]);
    assert!(matches!(del("here"), Err(Error::Invalid { .. })));
    assert_eq!(
        OpRequest::DeleteMergedBranch {
            name: "x".into(),
            oid: String::new()
        }
        .op(),
        Op::DeleteBranch
    );
}

#[test]
fn hunk_of_a_non_utf8_file_stages_byte_for_byte() {
    let e = Env::new();
    let d = e.repo("r");
    let body = |a: &[u8], b: &[u8]| -> Vec<u8> {
        let mut v = Vec::new();
        for i in 0..20u8 {
            let line: &[u8] = match i {
                1 => a,
                15 => b,
                _ => b"caf\xe9 plain",
            };
            v.extend_from_slice(line);
            v.extend_from_slice(format!(" {i}\n").as_bytes());
        }
        v
    };
    std::fs::write(d.join("l1.txt"), body(b"caf\xe9", b"caf\xe9")).unwrap();
    commit_all(&e.git, &d, "base");
    e.g(&d, &["switch", "-q", "-c", "feat"]);
    std::fs::write(d.join("l1.txt"), body(b"CAF\xc9", b"CAF\xc9")).unwrap();
    let files = read::diff_path(&e.git, &d, "l1.txt", false).unwrap();
    assert_eq!(files[0].hunks.len(), 2);
    let patch = files[0].hunk_patch(0).unwrap();
    let snap = snapshot(&e.git, &d, 1).unwrap();
    let r = apply(
        &e.git,
        &d,
        &snap,
        &policy(),
        &OpRequest::StagePatch { patch },
    );
    assert_eq!(r.unwrap(), OpOutcome::Done);
    let staged = e.out(&d, &["show", ":l1.txt"]);
    assert_eq!(staged, body(b"CAF\xc9", b"caf\xe9"));
}

#[test]
fn delete_merged_into_default_while_head_is_elsewhere() {
    let e = Env::new();
    let d = e.repo("r");
    Env::write(&d, "a", "1\n");
    commit_all(&e.git, &d, "base");
    e.g(&d, &["switch", "-q", "-c", "feat"]);
    Env::write(&d, "f", "1\n");
    commit_all(&e.git, &d, "feat work");
    e.g(&d, &["switch", "-q", "-c", "done", "main"]);
    Env::write(&d, "x", "1\n");
    commit_all(&e.git, &d, "done work");
    e.g(&d, &["switch", "-q", "main"]);
    e.g(&d, &["merge", "-q", "--ff-only", "done"]);
    e.g(&d, &["switch", "-q", "feat"]);
    let s = snapshot(&e.git, &d, 1).unwrap();
    let r = apply(
        &e.git,
        &d,
        &s,
        &policy(),
        &OpRequest::DeleteMergedBranch {
            name: "done".into(),
            oid: tip(&e, &d, "done"),
        },
    );
    assert_eq!(r.unwrap(), OpOutcome::Done);
    let b = read::branches(&e.git, &d, Some("main")).unwrap();
    let names: Vec<&str> = b.list.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["feat", "main"]);
}

fn tip(e: &Env, d: &Path, name: &str) -> String {
    String::from_utf8(e.out(d, &["rev-parse", name]))
        .unwrap()
        .trim()
        .to_owned()
}

#[test]
fn delete_refuses_a_branch_that_moved_and_drops_its_config() {
    let e = Env::new();
    let d = e.repo("r");
    Env::write(&d, "a", "1\n");
    commit_all(&e.git, &d, "base");
    let base = tip(&e, &d, "main");
    e.g(&d, &["branch", "old"]);
    e.g(&d, &["config", "branch.old.remote", "origin"]);
    Env::write(&d, "b", "1\n");
    commit_all(&e.git, &d, "second");
    e.g(&d, &["branch", "-f", "old", "main"]);
    let del = |oid: String| {
        let s = snapshot(&e.git, &d, 1).unwrap();
        let req = OpRequest::DeleteMergedBranch {
            name: "old".into(),
            oid,
        };
        apply(&e.git, &d, &s, &policy(), &req)
    };
    assert!(matches!(del(base), Err(Error::Git(_))));
    assert!(matches!(del("abc".into()), Err(Error::Invalid { .. })));
    assert_eq!(del(tip(&e, &d, "old")).unwrap(), OpOutcome::Done);
    let cfg = e.git.run(
        &d,
        &["config", "--get-regexp", "^branch\\.old\\."],
        Duration::from_secs(5),
    );
    assert!(cfg.is_err(), "branch.old.* config left behind");
}

#[test]
fn the_user_name_is_the_projects_git_config_or_nothing() {
    let e = Env::new();
    let d = e.repo("named");
    assert_eq!(read::user_name(&e.git, &d), None, "unset");
    e.g(&d, &["config", "user.name", "Acme Dev"]);
    assert_eq!(read::user_name(&e.git, &d).as_deref(), Some("Acme Dev"));
}

fn put(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn blobs_come_back_whole_missing_or_too_large() {
    let e = Env::new();
    let d = e.repo("blobs");
    put(&d, "a.txt", "hello\n");
    commit_all(&e.git, &d, "one");
    let spec = "HEAD:a.txt";
    assert_eq!(
        read::blob(&e.git, &d, spec, 1024).unwrap(),
        read::Blob::Bytes(b"hello\n".to_vec())
    );
    assert_eq!(
        read::blob(&e.git, &d, spec, 5).unwrap(),
        read::Blob::TooLarge
    );
    assert_eq!(
        read::blob(&e.git, &d, "HEAD:gone.txt", 1024).unwrap(),
        read::Blob::Missing
    );
}

#[test]
fn numstat_untracked_and_the_hash_follow_the_work_tree() {
    let e = Env::new();
    let d = e.repo("tree");
    put(&d, "a.txt", "one\ntwo\n");
    commit_all(&e.git, &d, "one");
    put(&d, "a.txt", "one\nthree\nfour\n");
    put(&d, "new/b.txt", "x\n");
    let stats = read::numstat(&e.git, &d, "HEAD").unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!((stats[0].added, stats[0].deleted), (Some(2), Some(1)));
    assert_eq!(
        read::untracked(&e.git, &d).unwrap(),
        [PathBuf::from("new/b.txt")]
    );
    let blob = read::hash_object(&e.git, &d, "a.txt").unwrap();
    assert_eq!(blob.len(), 40);
    assert!(read::hash_object(&e.git, &d, "missing.txt").is_err());
}

#[test]
fn the_branch_the_toplevel_the_exclude_file_and_the_commit_message_come_from_one_call_each() {
    let e = Env::new();
    let d = e.repo("facts");
    assert_eq!(read::current_branch(&e.git, &d).as_deref(), Some("main"));
    put(&d, "a.txt", "x\n");
    commit_all(&e.git, &d, "subject\n\nbody");
    let oid = String::from_utf8(e.out(&d, &["rev-parse", "HEAD"])).unwrap();
    let oid = oid.trim();
    assert_eq!(
        read::commit_message(&e.git, &d, oid).unwrap().trim(),
        "subject\n\nbody"
    );
    assert!(read::commit_message(&e.git, &d, "abc").is_err());
    assert_eq!(
        read::toplevel(&e.git, &d).unwrap(),
        d.canonicalize().unwrap()
    );
    assert_eq!(
        read::info_exclude(&e.git, &d).unwrap(),
        d.join(".git/info/exclude")
    );
    e.g(&d, &["checkout", "-q", "--detach"]);
    assert_eq!(read::current_branch(&e.git, &d), None);
}

#[test]
fn remote_branches_list_only_the_remote_refs() {
    let e = Env::new();
    let d = e.repo("remote");
    put(&d, "a.txt", "x\n");
    commit_all(&e.git, &d, "one");
    assert!(read::remote_branches(&e.git, &d).unwrap().is_empty());
    e.g(&d, &["update-ref", "refs/remotes/up/dev", "HEAD"]);
    let names: Vec<String> = read::remote_branches(&e.git, &d)
        .unwrap()
        .into_iter()
        .map(|b| b.name)
        .collect();
    assert_eq!(names, ["refs/remotes/up/dev"]);
}
