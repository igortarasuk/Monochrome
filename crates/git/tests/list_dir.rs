#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::path::Path;

use common::*;
use mono_git::read::{DirEntry, ReadError, ignore_rules, list_dir, repo_above};

fn entry(name: &str, dir: bool, ignored: bool) -> DirEntry {
    DirEntry {
        name: name.into(),
        dir,
        ignored,
        lossy: false,
    }
}

#[test]
fn lists_a_directory_with_ignored_and_nested_entries() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(&git, root);
    std::fs::write(root.join(".gitignore"), "/target/\n*.log\n").unwrap();
    std::fs::create_dir_all(root.join("src/nested")).unwrap();
    std::fs::create_dir_all(root.join("target/debug")).unwrap();
    std::fs::write(root.join("src/nested/deep.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "\n").unwrap();
    std::fs::write(root.join("README.md"), "# r\n").unwrap();
    std::fs::write(root.join("kept.log"), "tracked\n").unwrap();
    std::fs::write(root.join("target/debug/out"), "x").unwrap();
    commit_all(&git, root, "init");
    git.run(
        root,
        &["add", "-f", "kept.log"],
        std::time::Duration::from_secs(10),
    )
    .unwrap();
    std::fs::write(root.join("run.log"), "untracked\n").unwrap();

    let top = list_dir(&git, root, "").unwrap();
    assert_eq!(
        top,
        [
            entry("src", true, false),
            entry("target", true, true),
            entry(".gitignore", false, false),
            entry("README.md", false, false),
            entry("kept.log", false, false),
            entry("run.log", false, true),
        ]
    );
    assert_eq!(
        list_dir(&git, root, "src").unwrap(),
        [entry("nested", true, false), entry("lib.rs", false, false)]
    );
    assert_eq!(
        list_dir(&git, root, "src/nested").unwrap(),
        [entry("deep.rs", false, false)]
    );
    assert_eq!(
        list_dir(&git, root, "target").unwrap(),
        [entry("debug", true, true)]
    );
    assert_eq!(
        list_dir(&git, root, "target/debug").unwrap(),
        [entry("out", false, true)]
    );
}

#[test]
fn an_empty_directory_runs_nothing_and_bad_paths_are_refused() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(&git, root);
    std::fs::create_dir(root.join("empty")).unwrap();
    assert!(list_dir(&git, root, "empty").unwrap().is_empty());
    for bad in ["..", "/etc", "a/../../b"] {
        assert!(
            matches!(list_dir(&git, root, bad), Err(ReadError::Parse(_))),
            "{bad}"
        );
    }
    assert!(matches!(
        list_dir(&git, root, "missing"),
        Err(ReadError::Io { .. })
    ));
}

#[test]
fn names_that_look_like_pathspec_magic_are_plain_names() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(&git, root);
    std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    for name in [":!x", ":(icase)x.log", ":^top", "a.log"] {
        std::fs::write(root.join(name), "").unwrap();
    }
    let got = list_dir(&git, root, "").unwrap();
    let flags: Vec<(&str, bool)> = got.iter().map(|e| (e.name.as_str(), e.ignored)).collect();
    assert_eq!(
        flags,
        [
            (".gitignore", false),
            (":!x", false),
            (":(icase)x.log", true),
            (":^top", false),
            ("a.log", true),
        ]
    );
}

#[test]
fn a_submodule_directory_lists_with_its_own_ignore_rules() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let up = tmp.path().join("up");
    let root = tmp.path().join("main");
    std::fs::create_dir_all(&up).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    init(&git, &up);
    std::fs::write(up.join(".gitignore"), "*.tmp\n").unwrap();
    std::fs::write(up.join("f"), "x\n").unwrap();
    commit_all(&git, &up, "up");
    init(&git, &root);
    let up_s = up.to_str().unwrap();
    g(
        &git,
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            up_s,
            "mod",
        ],
    );
    std::fs::create_dir(root.join("mod/deep")).unwrap();
    std::fs::write(root.join("mod/x.tmp"), "").unwrap();
    std::fs::write(root.join("mod/deep/y.tmp"), "").unwrap();
    let top = list_dir(&git, &root, "mod").unwrap();
    let flags: Vec<(&str, bool)> = top.iter().map(|e| (e.name.as_str(), e.ignored)).collect();
    assert_eq!(
        flags,
        [
            ("deep", false),
            (".gitignore", false),
            ("f", false),
            ("x.tmp", true)
        ]
    );
    let deep = list_dir(&git, &root, "mod/deep").unwrap();
    assert_eq!(deep, [entry("y.tmp", false, true)]);
}

#[test]
fn a_huge_directory_is_checked_in_batches() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(&git, root);
    std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    std::fs::create_dir(root.join("many")).unwrap();
    let long = "n".repeat(200);
    for i in 0..1500 {
        let ext = if i % 2 == 0 { "log" } else { "txt" };
        std::fs::write(root.join(format!("many/{long}{i}.{ext}")), "").unwrap();
    }
    let got = list_dir(&git, root, "many").unwrap();
    assert_eq!(got.len(), 1500);
    assert!(got.iter().all(|e| {
        e.ignored
            == Path::new(&e.name)
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("log"))
    }));
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS refuses non-UTF-8 file names")]
fn a_name_that_is_not_utf8_is_flagged() {
    use std::os::unix::ffi::OsStrExt;
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(&git, root);
    let bad = std::ffi::OsStr::from_bytes(b"bad\xff.txt");
    std::fs::write(root.join(bad), "").unwrap();
    std::fs::write(root.join("ok.txt"), "").unwrap();
    let got = list_dir(&git, root, "").unwrap();
    assert_eq!(got.len(), 2);
    let odd = got.iter().find(|e| e.name.starts_with("bad")).unwrap();
    assert!(odd.lossy && odd.name.contains('\u{fffd}'));
    assert!(!got.iter().find(|e| e.name == "ok.txt").unwrap().lossy);
}

#[test]
fn ignore_rules_name_the_rule_of_each_ignored_entry() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(&git, root);
    std::fs::write(root.join(".git/info/exclude"), "notes.txt\n").unwrap();
    std::fs::write(
        root.join(".gitignore"),
        "# c\n/build/\n*.log\n!keep.log\nmy dir/\n",
    )
    .unwrap();
    for d in ["build", "my dir", "src"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    for f in ["app.log", "keep.log", "notes.txt", "plain.txt", "src/x.log"] {
        std::fs::write(root.join(f), "x").unwrap();
    }
    let ask = |rel: &str, names: &[(&str, bool)]| {
        let names: Vec<(String, bool)> = names.iter().map(|(n, d)| ((*n).into(), *d)).collect();
        let got = ignore_rules(&git, root, rel, &names).unwrap();
        got.into_iter()
            .map(|(n, r)| (n, r.describe()))
            .collect::<Vec<_>>()
    };
    let got = ask(
        "",
        &[
            ("build", true),
            ("my dir", true),
            ("app.log", false),
            ("keep.log", false),
            ("notes.txt", false),
            ("plain.txt", false),
        ],
    );
    assert_eq!(
        got,
        [
            ("build".to_owned(), ".gitignore:2 · /build/".to_owned()),
            ("my dir".into(), ".gitignore:5 · my dir/".into()),
            ("app.log".into(), ".gitignore:3 · *.log".into()),
            ("notes.txt".into(), ".git/info/exclude:1 · notes.txt".into()),
        ],
        "keep.log (negated) and plain.txt are not ignored"
    );
    assert_eq!(
        ask("src", &[("x.log", false)]),
        [("x.log".to_owned(), ".gitignore:3 · *.log".to_owned())]
    );
    assert!(ask("", &[]).is_empty());
    assert!(
        ask("", &[("tab\tname", false)]).is_empty(),
        "quoted names are not asked"
    );
    assert!(matches!(
        ignore_rules(&git, root, "../x", &[]),
        Err(ReadError::Parse(_))
    ));
}

#[test]
fn a_folder_without_a_repository_lists_its_files_and_ignores_nothing() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir(root.join("notes")).unwrap();
    std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    std::fs::write(root.join("run.log"), "x\n").unwrap();
    assert_eq!(
        list_dir(&git, root, "").unwrap(),
        [
            entry("notes", true, false),
            entry(".gitignore", false, false),
            entry("run.log", false, false),
        ]
    );
    assert!(
        ignore_rules(&git, root, "", &[("run.log".into(), false)])
            .unwrap()
            .is_empty()
    );
    assert!(!repo_above(root), "nothing above it is a repository");
}

#[test]
fn a_repository_is_seen_from_any_directory_under_it() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(&git, root);
    std::fs::create_dir_all(root.join("src/deep")).unwrap();
    assert!(repo_above(root));
    assert!(repo_above(&root.join("src/deep")));
    let outside = tempfile::tempdir().unwrap();
    assert!(!repo_above(outside.path()));
}

#[test]
fn the_session_worktrees_dir_is_hidden_like_dot_git() {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    init(&git, root);
    std::fs::write(root.join("README.md"), "# r\n").unwrap();
    commit_all(&git, root, "init");
    std::fs::write(root.join(".git/info/exclude"), "/.monochrome-worktrees/\n").unwrap();
    let wt = root.join(".monochrome-worktrees/0a0b0c0d");
    g(
        &git,
        root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "mono/s1",
            wt.to_str().unwrap(),
        ],
    );
    let top = list_dir(&git, root, "").unwrap();
    assert_eq!(top, [entry("README.md", false, false)]);
}
