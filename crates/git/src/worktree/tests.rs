use std::time::Duration;

use super::*;
use crate::parse::fixture;

pub(crate) struct Scratch {
    _home: tempfile::TempDir,
    pub(crate) dir: tempfile::TempDir,
    pub(crate) git: Git,
}

impl Scratch {
    pub(crate) fn new() -> Self {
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
        let s = Scratch {
            _home: home,
            dir,
            git,
        };
        s.sh(&["init", "-q", "-b", "main"]);
        std::fs::write(s.root().join("a"), "base\n").unwrap();
        s.sh(&["add", "-A"]);
        s.sh(&["commit", "-q", "-m", "base"]);
        s
    }

    pub(crate) fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    pub(crate) fn sh(&self, argv: &[&str]) -> String {
        let out = self
            .git
            .run(&self.root(), argv, Duration::from_secs(30))
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    pub(crate) fn slot(&self, name: &str) -> PathBuf {
        self.root().join(DIR).join(name)
    }
}

#[test]
fn the_worktree_dir_and_its_contents_are_worktree_paths() {
    let table = [
        (".monochrome-worktrees", true),
        (".monochrome-worktrees/0a0b0c0d", true),
        (".monochrome-worktrees/0a0b0c0d/site/tasks/main.yml", true),
        ("./.monochrome-worktrees/0a0b0c0d", false),
        (".monochrome-worktrees-not/a", false),
        (".monochrome-worktrees.txt", false),
        ("site/.monochrome-worktrees/a", false),
        ("site/tasks/main.yml", false),
        ("", false),
    ];
    for (rel, want) in table {
        assert_eq!(is_worktree_path(Path::new(rel)), want, "{rel:?}");
    }
}

#[test]
fn the_captured_list_parses_every_case() {
    let got = parse_list(&fixture("worktree/list-porcelain-z.txt")).unwrap();
    let paths: Vec<&str> = got.iter().map(|w| w.path.to_str().unwrap()).collect();
    let base = "/srv/acme/widget/.monochrome-worktrees";
    assert_eq!(
        paths,
        [
            "/srv/acme/widget".to_owned(),
            format!("{base}/1a2b3c4d"),
            format!("{base}/5e6f7a8b"),
            format!("{base}/9c0d1e2f"),
            format!("{base}/a1b2c3d4"),
            format!("{base}/with space"),
        ]
    );
    let head = "51ce9e87ebe3dd7e2b9532640406e6e21269e8c8";
    assert!(got.iter().all(|w| w.head.as_deref() == Some(head)));
    let branches: Vec<Option<&str>> = got.iter().map(|w| w.branch.as_deref()).collect();
    assert_eq!(
        branches,
        [
            Some("main"),
            Some("feat"),
            None,
            Some("locked-br"),
            Some("gone-br"),
            Some("space-br")
        ]
    );
    assert!(got[2].detached && !got[1].detached);
    assert_eq!(got[3].locked.as_deref(), Some("on a removable disk"));
    assert_eq!(got[1].locked, None);
    let why = "gitdir file points to non-existent location";
    assert_eq!(got[4].prunable.as_deref(), Some(why));
    assert!(got.iter().all(|w| !w.bare));
}

#[test]
fn a_truncated_or_headless_list_is_refused() {
    assert!(parse_list(b"").unwrap().is_empty());
    assert!(parse_list(b"HEAD abc\0\0").is_err(), "no worktree line");
    assert!(parse_list(b"worktree\0\0").is_err(), "no path");
    let one = parse_list(b"worktree /srv/acme/widget\0bare\0").unwrap();
    assert!(one[0].bare, "the last record needs no empty line");
}

#[test]
fn add_new_existing_and_detached_then_list_them() {
    let s = Scratch::new();
    let root = s.root();
    s.sh(&["branch", "feat"]);
    let new = Branch::New {
        name: "ENG-1-widget".into(),
        from: "main".into(),
    };
    add(&s.git, &root, &s.slot("aaaa0001"), &new).unwrap();
    add(
        &s.git,
        &root,
        &s.slot("aaaa0002"),
        &Branch::Existing("feat".into()),
    )
    .unwrap();
    let oid = s.sh(&["rev-parse", "HEAD"]);
    add(
        &s.git,
        &root,
        &s.slot("aaaa0003"),
        &Branch::Detached(oid.clone()),
    )
    .unwrap();
    let got = list(&s.git, &root).unwrap();
    assert_eq!(got.len(), 4);
    assert_eq!(got[0].path, root);
    assert_eq!(got[1].branch.as_deref(), Some("ENG-1-widget"));
    assert_eq!(got[2].branch.as_deref(), Some("feat"));
    assert!(got[3].detached && got[3].head.as_deref() == Some(oid.as_str()));
}

#[test]
fn refusals_are_typed_not_strings() {
    let s = Scratch::new();
    let root = s.root();
    let on_main = add(
        &s.git,
        &root,
        &s.slot("b1"),
        &Branch::Existing("main".into()),
    );
    match on_main {
        Err(WorktreeError::CheckedOut { branch, at }) => {
            assert_eq!((branch.as_str(), at), ("main", root.clone()));
        }
        other => panic!("{other:?}"),
    }
    let taken = Branch::New {
        name: "main".into(),
        from: "main".into(),
    };
    assert!(matches!(
        add(&s.git, &root, &s.slot("b2"), &taken),
        Err(WorktreeError::BranchExists(b)) if b == "main"
    ));
    std::fs::create_dir_all(s.slot("b3")).unwrap();
    std::fs::write(s.slot("b3").join("x"), "x").unwrap();
    let detached = Branch::Detached("HEAD".into());
    assert!(matches!(
        add(&s.git, &root, &s.slot("b3"), &detached),
        Err(WorktreeError::PathExists(_))
    ));
    let nowhere = Branch::Detached("no-such-rev".into());
    assert!(matches!(
        add(&s.git, &root, &s.slot("b4"), &nowhere),
        Err(WorktreeError::BadRevision(_))
    ));
    assert!(matches!(
        remove(&s.git, &root, &s.slot("b5"), false),
        Err(WorktreeError::NotAWorktree(_))
    ));
    assert!(matches!(
        remove(&s.git, &root, &root, true),
        Err(WorktreeError::Main(_))
    ));
    let rel = add(&s.git, &root, Path::new("rel"), &detached);
    assert!(matches!(rel, Err(WorktreeError::Invalid { .. })));
    let dash = Branch::Detached("--orphan".into());
    let opt = add(&s.git, &root, &s.slot("b6"), &dash);
    assert!(matches!(opt, Err(WorktreeError::Invalid { .. })));
}

#[test]
fn remove_takes_a_clean_one_and_refuses_a_dirty_one_without_force() {
    let s = Scratch::new();
    let root = s.root();
    let head = Branch::Detached("HEAD".into());
    add(&s.git, &root, &s.slot("c1"), &head).unwrap();
    add(&s.git, &root, &s.slot("c2"), &head).unwrap();
    assert_eq!(changes(&s.git, &s.slot("c1")).unwrap(), 0);
    remove(&s.git, &root, &s.slot("c1"), false).unwrap();
    assert!(!s.slot("c1").exists());
    std::fs::write(s.slot("c2").join("a"), "edited\n").unwrap();
    std::fs::write(s.slot("c2").join("new"), "new\n").unwrap();
    assert_eq!(changes(&s.git, &s.slot("c2")).unwrap(), 2);
    assert!(matches!(
        remove(&s.git, &root, &s.slot("c2"), false),
        Err(WorktreeError::Dirty(_))
    ));
    assert!(s.slot("c2").join("new").exists(), "nothing was lost");
    remove(&s.git, &root, &s.slot("c2"), true).unwrap();
    assert_eq!(list(&s.git, &root).unwrap().len(), 1);
}

#[test]
fn a_locked_one_is_refused_even_with_force_and_names_the_reason() {
    let s = Scratch::new();
    let root = s.root();
    add(
        &s.git,
        &root,
        &s.slot("d1"),
        &Branch::Detached("HEAD".into()),
    )
    .unwrap();
    let at = s.slot("d1");
    s.sh(&[
        "worktree",
        "lock",
        "--reason",
        "on a disk",
        at.to_str().unwrap(),
    ]);
    match remove(&s.git, &root, &at, true) {
        Err(WorktreeError::Locked { reason, .. }) => assert_eq!(reason, "on a disk"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_vanished_directory_is_missing_until_removed_alone() {
    let s = Scratch::new();
    let root = s.root();
    s.sh(&["branch", "gone"]);
    let gone = Branch::Existing("gone".into());
    add(&s.git, &root, &s.slot("e1"), &gone).unwrap();
    let head = Branch::Detached("HEAD".into());
    add(&s.git, &root, &s.slot("e2"), &head).unwrap();
    std::fs::remove_dir_all(s.slot("e1")).unwrap();
    std::fs::remove_dir_all(s.slot("e2")).unwrap();
    let listed = list(&s.git, &root).unwrap();
    assert!(listed[1].prunable.is_some());
    assert!(matches!(
        add(&s.git, &root, &s.slot("e1"), &gone),
        Err(WorktreeError::Missing(_))
    ));
    remove(&s.git, &root, &s.slot("e1"), true).unwrap();
    let left: Vec<PathBuf> = list(&s.git, &root)
        .unwrap()
        .into_iter()
        .map(|w| w.path)
        .collect();
    assert_eq!(
        left,
        [root.clone(), s.slot("e2")],
        "the other stays registered"
    );
    add(&s.git, &root, &s.slot("e1"), &gone).unwrap();
}

fn hook(s: &Scratch, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let p = s.root().join(".git/hooks/post-checkout");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn branches(s: &Scratch) -> String {
    s.sh(&["for-each-ref", "--format=%(refname:short)", "refs/heads/"])
}

#[test]
fn a_failing_hook_leaves_no_worktree_and_no_new_branch() {
    let s = Scratch::new();
    let root = s.root();
    hook(&s, "exit 3");
    let new = Branch::New {
        name: "hb".into(),
        from: "main".into(),
    };
    let e = add(&s.git, &root, &s.slot("f1"), &new).unwrap_err();
    assert!(matches!(e, WorktreeError::Undone(_)), "{e}");
    assert!(e.to_string().ends_with("worktree removed again"), "{e}");
    assert_eq!(list(&s.git, &root).unwrap().len(), 1);
    assert!(!s.slot("f1").exists());
    assert_eq!(branches(&s), "main", "the new branch went too");
    s.sh(&["branch", "kept"]);
    let e = add(
        &s.git,
        &root,
        &s.slot("f2"),
        &Branch::Existing("kept".into()),
    )
    .unwrap_err();
    assert!(matches!(e, WorktreeError::Undone(_)), "{e}");
    assert!(branches(&s).contains("kept"), "an existing branch stays");
}

#[test]
fn a_hook_killed_by_the_timeout_leaves_nothing_behind() {
    let s = Scratch::new();
    let root = s.root();
    hook(&s, "sleep 30");
    let git = s.git.clone().with_timeout_cap(Duration::from_secs(1));
    let new = Branch::New {
        name: "kb".into(),
        from: "main".into(),
    };
    let e = add(&git, &root, &s.slot("g1"), &new).unwrap_err();
    let WorktreeError::Undone(cause) = &e else {
        panic!("{e}")
    };
    assert!(
        matches!(**cause, WorktreeError::Git(GitError::Timeout { .. })),
        "{e}"
    );
    assert_eq!(list(&s.git, &root).unwrap().len(), 1);
    assert_eq!(branches(&s), "main");
}

#[test]
fn a_cleanup_that_fails_says_where_it_left_the_worktree() {
    let s = Scratch::new();
    let root = s.root();
    hook(&s, "git worktree lock --reason held \"$PWD\"; exit 3");
    let e = add(
        &s.git,
        &root,
        &s.slot("h1"),
        &Branch::Detached("HEAD".into()),
    )
    .unwrap_err();
    assert!(matches!(e, WorktreeError::LeftBehind { .. }), "{e}");
    assert!(e.to_string().contains("left at"), "{e}");
}

#[test]
fn merged_and_reachable_answer_from_the_graph() {
    let s = Scratch::new();
    let root = s.root();
    s.sh(&["branch", "old"]);
    s.sh(&["commit", "-q", "--allow-empty", "-m", "more"]);
    assert!(merged(&s.git, &root, "old", "main").unwrap());
    s.sh(&["switch", "-q", "-c", "side"]);
    s.sh(&["commit", "-q", "--allow-empty", "-m", "side"]);
    let tip = s.sh(&["rev-parse", "HEAD"]);
    assert!(!merged(&s.git, &root, "side", "main").unwrap());
    assert!(on_a_branch(&s.git, &root, &tip).unwrap());
    s.sh(&["switch", "-q", "--detach", "HEAD"]);
    s.sh(&["commit", "-q", "--allow-empty", "-m", "loose"]);
    let loose = s.sh(&["rev-parse", "HEAD"]);
    assert!(!on_a_branch(&s.git, &root, &loose).unwrap());
    assert!(merged(&s.git, &root, "nope", "main").is_err());
}

#[test]
fn a_slow_git_times_out_as_a_git_error() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("git");
    std::fs::write(&fake, "#!/bin/sh\nsleep 5\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let git = Git::new(fake).with_timeout_cap(Duration::from_millis(100));
    let e = list(&git, dir.path()).unwrap_err();
    assert!(
        matches!(e, WorktreeError::Git(GitError::Timeout { .. })),
        "{e}"
    );
}

#[test]
fn unknown_wording_stays_a_git_error() {
    let e = GitError::Failed {
        argv: vec![],
        code: Some(128),
        stderr: "fatal: something new".into(),
    };
    let got = classify(e, Path::new("/srv/acme/x"), &Branch::Existing("b".into()));
    assert!(matches!(got, WorktreeError::Git(_)));
    assert_eq!(quoted_after("x at 'a b'", "at"), Some("a b"));
    assert_eq!(quoted_after("none", "at"), None);
}

#[test]
fn a_path_that_is_not_utf8_is_refused_as_invalid() {
    use std::os::unix::ffi::OsStrExt;
    let raw = std::ffi::OsStr::from_bytes(b"/srv/acme/\xff");
    let why = path_arg(Path::new(raw)).unwrap_err();
    assert!(matches!(why, WorktreeError::Invalid { .. }), "{why}");
}

#[test]
fn counting_changes_outside_a_repository_is_a_git_error() {
    let s = Scratch::new();
    let plain = tempfile::tempdir().unwrap();
    let got = changes(&s.git, plain.path());
    assert!(matches!(got, Err(WorktreeError::Git(_))), "{got:?}");
}
