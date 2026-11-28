#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::{Path, PathBuf};

use common::*;
use mono_git::base::{BACKOFF, Memo, Notice, Refresh, refresh_with};
use mono_git::run::Git;
use mono_git::worktree;

struct Behind {
    _home: tempfile::TempDir,
    _root: tempfile::TempDir,
    git: Git,
    work: PathBuf,
}

impl Behind {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let git = isolated_git(home.path());
        let r = root.path();
        let origin = r.join("origin.git");
        let (work, peer) = (r.join("work"), r.join("peer"));
        g(&git, r, &["init", "-q", "--bare", "-b", "main", s(&origin)]);
        g(&git, r, &["clone", "-q", s(&origin), s(&peer)]);
        std::fs::write(peer.join("a.txt"), "one\n").unwrap();
        commit_all(&git, &peer, "init");
        g(&git, &peer, &["push", "-q", "origin", "main"]);
        g(&git, r, &["clone", "-q", s(&origin), s(&work)]);
        std::fs::write(peer.join("b.txt"), "two\n").unwrap();
        commit_all(&git, &peer, "upstream work");
        g(&git, &peer, &["push", "-q", "origin", "main"]);
        Self {
            _home: home,
            _root: root,
            git,
            work,
        }
    }

    fn listed(&self) -> Vec<worktree::Worktree> {
        worktree::list(&self.git, &self.work).unwrap()
    }

    fn tip(&self, rev: &str) -> String {
        let out = self
            .git
            .raw(&self.work, &["log", "-1", "--format=%s", rev], LIMIT);
        String::from_utf8(out.unwrap().stdout)
            .unwrap()
            .trim()
            .to_owned()
    }
}

fn refresh(
    git: &Git,
    work: &Path,
    base: &str,
    listed: &[worktree::Worktree],
    busy: Option<&str>,
) -> Refresh {
    let now = time::OffsetDateTime::now_utc();
    refresh_with(git, work, base, listed, busy, &mut Memo::default(), now)
}

const LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn warned(text: &str) -> Notice {
    Notice {
        text: text.into(),
        muted: false,
    }
}

#[test]
fn a_base_checked_out_after_the_list_was_read_is_not_moved() {
    let b = Behind::new();
    g(&b.git, &b.work, &["switch", "-q", "-c", "side"]);
    let stale = b.listed();
    g(&b.git, &b.work, &["switch", "-q", "main"]);
    let r = refresh(&b.git, &b.work, "main", &stale, None);
    assert_eq!(r.from, "refs/remotes/origin/main");
    let why = "main is behind origin/main, not moved; branched from origin/main";
    assert_eq!(r.notice, Some(warned(why)));
    assert_eq!(b.tip("main"), "init", "git refused the move");
}

#[test]
fn a_main_checkout_that_left_the_base_or_cannot_be_read_is_not_merged() {
    let b = Behind::new();
    let listed = b.listed();
    g(&b.git, &b.work, &["switch", "-q", "-c", "side"]);
    let r = refresh(&b.git, &b.work, "main", &listed, None);
    let why = "main is behind origin/main and the main checkout left main; \
               branched from origin/main";
    assert_eq!(r.notice, Some(warned(why)));
    g(&b.git, &b.work, &["switch", "-q", "main"]);
    let bin = tempfile::tempdir().unwrap();
    let fake = bin.path().join("git");
    let real = b.git.binary.display().to_string();
    let script = format!("#!/bin/sh\n[ \"$1\" = status ] && exit 128\nexec {real} \"$@\"\n");
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut git = b.git.clone();
    git.binary = fake;
    let r = refresh(&git, &b.work, "main", &b.listed(), None);
    assert_eq!(r.from, "refs/remotes/origin/main", "fails closed");
    let text = r.notice.unwrap().text;
    assert!(text.contains("status could not be read"), "{text}");
    assert!(!r.steps.iter().any(|s| s.argv[0] == "merge"));
}

#[test]
fn a_busy_main_checkout_is_not_merged() {
    let b = Behind::new();
    let busy = Some("an editor has unsaved changes");
    let r = refresh(&b.git, &b.work, "main", &b.listed(), busy);
    let why = "main is behind origin/main and an editor has unsaved changes; \
               branched from origin/main";
    assert_eq!(
        (r.from.as_str(), r.notice),
        ("refs/remotes/origin/main", Some(warned(why)))
    );
    assert_eq!(b.tip("main"), "init");
}

#[test]
fn credentials_in_a_failing_remote_never_reach_the_notice_or_the_audit() {
    let b = Behind::new();
    let url = "https://user:s3cret-fake@127.0.0.1:1/x.git?private_token=fake";
    g(&b.git, &b.work, &["remote", "set-url", "origin", url]);
    let r = refresh(&b.git, &b.work, "main", &b.listed(), None);
    let notice = r.notice.unwrap();
    assert!(!notice.muted, "a failed fetch warns");
    let outcomes: Vec<&str> = r.steps.iter().map(|s| s.outcome.as_str()).collect();
    for text in std::iter::once(notice.text.as_str()).chain(outcomes) {
        assert!(!text.contains("s3cret-fake"), "{text}");
        assert!(!text.contains("private_token=fake"), "{text}");
    }
}

#[test]
fn a_fetch_that_times_out_starts_from_the_local_base_with_a_muted_note() {
    let b = Behind::new();
    let bin = tempfile::tempdir().unwrap();
    let fake = bin.path().join("git");
    let real = b.git.binary.display().to_string();
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = fetch ] && [ \"$3\" != . ] && sleep 30\nexec {real} \"$@\"\n"
    );
    std::fs::write(&fake, script).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&fake, mode).unwrap();
    let mut git = b
        .git
        .clone()
        .with_timeout_cap(std::time::Duration::from_secs(1));
    git.binary = fake;
    let started = std::time::Instant::now();
    let r = refresh(&git, &b.work, "main", &b.listed(), None);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    let text = "fetch timed out; run git fetch yourself; branched from local main";
    let note = Notice {
        text: text.into(),
        muted: true,
    };
    assert_eq!((r.from.as_str(), r.notice), ("main", Some(note)));
}

#[test]
fn a_failed_remote_is_skipped_for_ten_minutes_then_asked_again() {
    let b = Behind::new();
    let gone = b.work.with_file_name("gone.git");
    g(&b.git, &b.work, &["remote", "set-url", "origin", s(&gone)]);
    let mut memo = Memo::default();
    let now = time::OffsetDateTime::now_utc();
    let run =
        |memo: &mut Memo, now| refresh_with(&b.git, &b.work, "main", &b.listed(), None, memo, now);
    let first = run(&mut memo, now);
    assert!(first.steps.iter().any(|s| s.argv[0] == "fetch" && !s.ok));
    assert_eq!(memo.failed.get("origin"), Some(&now.unix_timestamp()));
    let later = now + time::Duration::minutes(5);
    let skipped = run(&mut memo, later);
    assert!(skipped.steps.is_empty(), "{:?}", skipped.steps);
    let note = skipped.notice.unwrap();
    assert!(note.muted);
    let when = format!("{:02}:{:02} UTC", now.hour(), now.minute());
    let want = format!("not fetched: origin failed at {when}; branched from local main");
    assert_eq!((skipped.from.as_str(), note.text), ("main", want));
    let origin = b.work.with_file_name("origin.git");
    g(
        &b.git,
        &b.work,
        &["remote", "set-url", "origin", s(&origin)],
    );
    let after = now + BACKOFF;
    let again = run(&mut memo, after);
    assert!(again.steps.iter().any(|s| s.argv[0] == "fetch" && s.ok));
    assert!(memo.failed.is_empty(), "{memo:?}");
}

#[test]
fn the_no_remote_note_is_given_once_per_memo() {
    let b = Behind::new();
    g(&b.git, &b.work, &["remote", "remove", "origin"]);
    let mut memo = Memo::default();
    let now = time::OffsetDateTime::now_utc();
    let first = refresh_with(&b.git, &b.work, "main", &b.listed(), None, &mut memo, now);
    let note = first.notice.unwrap();
    assert!(note.muted && note.text.starts_with("no remote to refresh main"));
    assert!(memo.no_remote_noted);
    let second = refresh_with(&b.git, &b.work, "main", &b.listed(), None, &mut memo, now);
    assert_eq!((second.from.as_str(), second.notice), ("main", None));
}

#[test]
fn a_fetch_made_by_hand_inside_the_back_off_is_used() {
    let b = Behind::new();
    let origin = b.work.with_file_name("origin.git");
    let gone = b.work.with_file_name("gone.git");
    g(&b.git, &b.work, &["remote", "set-url", "origin", s(&gone)]);
    let mut memo = Memo::default();
    let now = time::OffsetDateTime::now_utc();
    let _ = refresh_with(&b.git, &b.work, "main", &b.listed(), None, &mut memo, now);
    assert!(memo.failed.contains_key("origin"), "{memo:?}");
    let spec = "main:refs/remotes/origin/main";
    g(&b.git, &b.work, &["fetch", "-q", s(&origin), spec]);
    assert_eq!(b.tip("main"), "init");
    let later = now + time::Duration::minutes(5);
    let r = refresh_with(&b.git, &b.work, "main", &b.listed(), None, &mut memo, later);
    let network = r
        .steps
        .iter()
        .any(|s| s.argv[0] == "fetch" && s.argv[2] != ".");
    assert!(!network, "no network fetch: {:?}", r.steps);
    assert_eq!(b.tip("main"), "upstream work", "fast-forwarded");
    let when = format!("{:02}:{:02} UTC", now.hour(), now.minute());
    let want = format!("not fetched: origin failed at {when}; branched from local main");
    assert_eq!(
        (r.from.as_str(), r.notice.map(|n| n.text)),
        ("main", Some(want))
    );
}

#[test]
fn the_remote_is_the_branchs_own_then_the_defaults_then_origin() {
    use mono_git::base::choose_remote;
    assert_eq!(choose_remote(Some("up"), Some("fork")), "up");
    assert_eq!(choose_remote(None, Some("fork")), "fork");
    assert_eq!(choose_remote(None, None), "origin");
}

#[test]
fn the_default_branch_is_read_from_the_remotes_head_and_main_is_last() {
    use mono_git::base::guess_default;
    let home = tempfile::tempdir().unwrap();
    let git = common::isolated_git(home.path());
    let d = tempfile::tempdir().unwrap();
    common::init(&git, d.path());
    assert_eq!(guess_default(&git, d.path()), "main", "no remote");
    let run = |argv: &[&str]| common::g(&git, d.path(), argv);
    run(&["remote", "add", "origin", "/srv/acme/widget"]);
    assert_eq!(guess_default(&git, d.path()), "main", "no remote HEAD");
    run(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/master",
    ]);
    assert_eq!(guess_default(&git, d.path()), "master", "a master repo");
}

#[test]
fn a_failed_fetch_without_a_local_base_starts_from_the_remote_one() {
    let b = Behind::new();
    g(&b.git, &b.work, &["checkout", "-q", "-b", "audit"]);
    g(&b.git, &b.work, &["branch", "-q", "-D", "main"]);
    let gone = b.work.with_file_name("gone.git");
    g(&b.git, &b.work, &["remote", "set-url", "origin", s(&gone)]);
    let r = refresh(&b.git, &b.work, "main", &b.listed(), None);
    assert_eq!(r.from, "refs/remotes/origin/main");
    let text = r.notice.unwrap().text;
    assert!(text.ends_with("; branched from origin/main"), "{text}");
    let at = b.work.with_file_name("wt");
    let what = worktree::Branch::New {
        name: "mc/acme".into(),
        from: r.from,
    };
    worktree::add(&b.git, &b.work, &at, &what).unwrap();
    assert!(at.join("a.txt").is_file());
}
