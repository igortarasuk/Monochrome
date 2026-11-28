use super::*;
use crate::parse::diff::FileStatus;
use crate::read::{diff_path_within, show_commit_within};
use crate::sync::{diff_range_within, uncommitted_within};
use crate::worktree::tests::Scratch;

const CAPS: Caps = Caps {
    diff: 3000,
    file: 1000,
};

fn big() -> String {
    "0123456789abcdef\n".repeat(250)
}

fn medium() -> String {
    "fedcba9876543210\n".repeat(50)
}

fn put(s: &Scratch, name: &str, text: &str) {
    std::fs::write(s.root().join(name), text).unwrap();
}

fn commit(s: &Scratch, msg: &str) -> String {
    s.sh(&["add", "-A"]);
    s.sh(&["commit", "-q", "-m", msg]);
    s.sh(&["rev-parse", "HEAD"])
}

fn shown(files: &[FileDiff]) -> Vec<(&str, bool)> {
    files
        .iter()
        .map(|f| (f.path(), matches!(f.content, Content::TooLarge(_))))
        .collect()
}

fn marked(f: &FileDiff) -> TooLarge {
    match &f.content {
        Content::TooLarge(t) => t.clone(),
        other => panic!("{other:?}"),
    }
}

fn too_large<T: std::fmt::Debug>(r: Result<T, ReadError>) -> TooLarge {
    match r {
        Err(ReadError::TooLarge(t)) => t,
        other => panic!("{other:?}"),
    }
}

fn five(s: &Scratch) -> String {
    put(s, "b", "bee\n");
    put(s, "big", &big());
    put(s, "z", "zed\n");
    commit(s, "one huge among small")
}

#[test]
fn one_oversized_file_is_marked_and_the_rest_is_shown_in_git_order() {
    let s = Scratch::new();
    let oid = five(&s);
    let commit = show_commit_within(&s.git, &s.root(), &oid, CAPS).unwrap();
    assert_eq!(commit.commit.subject, "one huge among small");
    assert_eq!(
        shown(&commit.files),
        [("b", false), ("big", true), ("z", false)]
    );
    let big = &commit.files[1];
    assert_eq!(big.status, FileStatus::Added);
    assert!(big.hunks.is_empty() && big.hunk_patch(0).is_none());
    let t = marked(big);
    assert_eq!((t.what, t.limit), ("the file", 1000));
    assert_eq!(commit.files[0].hunks[0].lines[0].text(), "bee");
    let base = s.sh(&["rev-parse", "HEAD~1"]);
    let range = diff_range_within(&s.git, &s.root(), &base, &oid, CAPS).unwrap();
    assert_eq!(range, commit.files);
}

#[test]
fn under_the_caps_nothing_is_marked() {
    let s = Scratch::new();
    let oid = five(&s);
    let all = show_commit_within(&s.git, &s.root(), &oid, Caps::STANDARD).unwrap();
    assert!(all.files.iter().all(FileDiff::is_text));
    let roomy = Caps {
        diff: 100_000,
        ..CAPS
    };
    let range = diff_range_within(&s.git, &s.root(), "HEAD~1", "HEAD", roomy).unwrap();
    assert_eq!(range, all.files);
}

#[test]
fn an_oversized_rename_is_one_marked_entry_and_small_renames_stay_renames() {
    let s = Scratch::new();
    put(&s, "old-big", &big());
    put(&s, "old-small", &medium());
    commit(&s, "files");
    s.sh(&["mv", "old-big", "new-big"]);
    s.sh(&["mv", "old-small", "new-small"]);
    put(&s, "new-big", &format!("{}tail\n", big()));
    put(&s, "other", &"zyxwvutsrqponmlk\n".repeat(250));
    let oid = commit(&s, "renames");
    let got = show_commit_within(&s.git, &s.root(), &oid, CAPS)
        .unwrap()
        .files;
    assert_eq!(
        shown(&got),
        [("new-big", true), ("new-small", false), ("other", true)]
    );
    assert!(matches!(got[0].status, FileStatus::Renamed { .. }));
    assert_eq!(got[0].old_path.as_deref(), Some("old-big"));
    assert!(matches!(got[1].status, FileStatus::Renamed { .. }));
    assert_eq!(got[1].old_path.as_deref(), Some("old-small"));
    assert!(got[1].hunks.is_empty());
}

#[test]
fn the_staged_and_the_unstaged_side_each_leave_out_their_own_oversized_file() {
    let s = Scratch::new();
    put(&s, "grow", "small\n");
    put(&s, "keep", "keep\n");
    commit(&s, "files");
    put(&s, "fresh", &big());
    put(&s, "a", "changed\n");
    s.sh(&["add", "-A"]);
    put(&s, "grow", &big());
    put(&s, "keep", "edited\n");
    let staged = uncommitted_within(&s.git, &s.root(), true, CAPS).unwrap();
    assert_eq!(shown(&staged), [("a", false), ("fresh", true)]);
    let unstaged = uncommitted_within(&s.git, &s.root(), false, CAPS).unwrap();
    assert_eq!(shown(&unstaged), [("grow", true), ("keep", false)]);
    assert_eq!(unstaged[0].status, FileStatus::Modified);
    assert_eq!(unstaged[1].hunks[0].lines.len(), 2);
}

#[test]
fn names_with_spaces_unicode_and_pathspec_magic_are_excluded_literally() {
    let s = Scratch::new();
    for name in ["sp ace é.txt", ":(glob)*", "plain"] {
        put(&s, name, &big());
    }
    put(&s, "small", "small\n");
    let oid = commit(&s, "odd names");
    let got = show_commit_within(&s.git, &s.root(), &oid, CAPS)
        .unwrap()
        .files;
    assert_eq!(
        shown(&got),
        [
            (":(glob)*", true),
            ("plain", true),
            ("small", false),
            ("sp ace é.txt", true)
        ]
    );
}

#[test]
fn many_medium_files_stay_the_whole_output_outcome() {
    let s = Scratch::new();
    for i in 0..10 {
        put(&s, &format!("m{i}"), &medium());
    }
    let oid = commit(&s, "medium");
    let e = too_large(show_commit_within(&s.git, &s.root(), &oid, CAPS));
    assert_eq!((e.what, e.limit), ("the commit", 3000));
    let e = too_large(diff_range_within(&s.git, &s.root(), "HEAD~1", "HEAD", CAPS));
    assert_eq!((e.what, e.limit), ("the diff", 3000));
}

#[test]
fn still_too_large_without_the_oversized_files_is_the_whole_output_outcome() {
    let s = Scratch::new();
    put(&s, "big", &big());
    for i in 0..10 {
        put(&s, &format!("m{i}"), &medium());
    }
    let oid = commit(&s, "both");
    let e = too_large(show_commit_within(&s.git, &s.root(), &oid, CAPS));
    assert_eq!((e.what, e.limit), ("the commit", 3000));
}

#[test]
fn a_one_path_diff_over_the_cap_is_that_file_marked() {
    let s = Scratch::new();
    put(&s, "grow", "small\n");
    put(&s, "gone", &big());
    commit(&s, "files");
    put(&s, "grow", &big());
    let got = diff_path_within(&s.git, &s.root(), "grow", false, CAPS).unwrap();
    assert_eq!(shown(&got), [("grow", true)]);
    assert_eq!(got[0].status, FileStatus::Modified);
    s.sh(&["add", "grow"]);
    assert_eq!(
        shown(&diff_path_within(&s.git, &s.root(), "grow", true, CAPS).unwrap()),
        [("grow", true)]
    );
    std::fs::remove_file(s.root().join("gone")).unwrap();
    let got = diff_path_within(&s.git, &s.root(), "gone", false, CAPS).unwrap();
    assert_eq!(got[0].status, FileStatus::Deleted);
    assert_eq!(marked(&got[0]).limit, 1000);
    let small = diff_path_within(&s.git, &s.root(), "a", false, CAPS).unwrap();
    assert!(small.is_empty());
}

#[test]
fn a_type_change_next_to_an_oversized_file_falls_back_to_the_whole_output() {
    let s = Scratch::new();
    put(&s, "t", "regular\n");
    commit(&s, "regular");
    std::fs::remove_file(s.root().join("t")).unwrap();
    std::os::unix::fs::symlink("a", s.root().join("t")).unwrap();
    put(&s, "big", &big());
    let oid = commit(&s, "type change");
    too_large(show_commit_within(&s.git, &s.root(), &oid, CAPS));
}

#[test]
fn a_merge_commit_is_listed_against_its_first_parent() {
    let s = Scratch::new();
    s.sh(&["checkout", "-q", "-b", "side"]);
    put(&s, "big", &big());
    put(&s, "small", "small\n");
    commit(&s, "side work");
    s.sh(&["checkout", "-q", "main"]);
    put(&s, "main-only", "main\n");
    commit(&s, "main work");
    s.sh(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    let oid = s.sh(&["rev-parse", "HEAD"]);
    let got = show_commit_within(&s.git, &s.root(), &oid, CAPS)
        .unwrap()
        .files;
    assert_eq!(shown(&got), [("big", true), ("small", false)]);
}

#[test]
fn a_file_the_git_listing_cannot_pair_with_the_diff_is_the_whole_output_outcome() {
    let kept = Change {
        status: FileStatus::Added,
        old: crate::parse::raw::Side {
            mode: "000000".into(),
            id: "0".into(),
        },
        new: crate::parse::raw::Side {
            mode: "100644".into(),
            id: "2".into(),
        },
        old_path: None,
        new_path: Some("x".into()),
    };
    let whole = TooLarge {
        what: "the diff",
        limit: 3,
    };
    let order = || {
        Order(Some(Trimmed {
            slots: vec![Slot::Kept(kept.clone())],
            whole: whole.clone(),
        }))
    };
    assert!(matches!(
        order().apply(Vec::new()),
        Err(ReadError::TooLarge(_))
    ));
    let git = Scratch::new();
    put(&git, "x", "x\n");
    let oid = commit(&git, "x");
    let files_of_x = || {
        show_commit_within(&git.git, &git.root(), &oid, Caps::STANDARD)
            .unwrap()
            .files
    };
    let files = files_of_x();
    assert!(order().apply(files.clone()).is_ok());
    let extra = [files.clone(), files].concat();
    assert!(matches!(order().apply(extra), Err(ReadError::TooLarge(_))));
    let mut renamed = files_of_x();
    renamed[0].new_path = Some("y".into());
    assert!(matches!(
        order().apply(renamed),
        Err(ReadError::TooLarge(_))
    ));
}
