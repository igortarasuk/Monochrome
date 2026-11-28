use std::path::Path;
use std::time::Duration;

use super::*;
use crate::ops;
use crate::parse::diff::Content;
use crate::read::{self, ReadError};
use crate::sync;

fn printing(dir: &Path, bytes: usize) -> Git {
    fake(dir, &format!("head -c {bytes} /dev/zero"))
}

fn fake(dir: &Path, body: &str) -> Git {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("fake-git");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Git::new(path)
}

fn over(cap: usize) -> usize {
    cap + 1
}

fn too_large<T: std::fmt::Debug>(r: Result<T, ReadError>, what: &str, limit: usize) {
    match r {
        Err(ReadError::TooLarge(t)) => assert_eq!((t.what, t.limit), (what, limit), "{t}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_reader_of_diff_sized_output_stops_at_its_cap() {
    let d = tempfile::tempdir().unwrap();
    let git = printing(d.path(), over(DIFF));
    let repo = d.path();
    too_large(read::diff_path(&git, repo, "a", false), "the diff", DIFF);
    too_large(read::diff_path(&git, repo, "a", true), "the diff", DIFF);
    too_large(
        read::show_commit(&git, repo, &"a".repeat(40)),
        "the commit",
        DIFF,
    );
    too_large(
        read::commit_detail(&git, repo, &"a".repeat(40)),
        "the commit",
        DIFF,
    );
    too_large(sync::diff_range(&git, repo, "a", "b"), "the diff", DIFF);
    too_large(sync::uncommitted(&git, repo, true), "the diff", DIFF);
    too_large(sync::uncommitted(&git, repo, false), "the diff", DIFF);
}

#[test]
fn blame_over_its_cap_is_the_same_outcome() {
    let d = tempfile::tempdir().unwrap();
    let git = printing(d.path(), over(BLAME));
    let e = ops::blame(&git, d.path(), "a", Duration::from_secs(30)).unwrap_err();
    assert!(
        matches!(&e, ops::Error::TooLarge(t) if (t.what, t.limit) == ("the blame", BLAME)),
        "{e}"
    );
}

#[test]
fn output_at_the_cap_is_still_read() {
    let d = tempfile::tempdir().unwrap();
    let git = printing(d.path(), DIFF);
    let out = run::<ReadError>(&git, d.path(), &[], Duration::from_secs(30), ("x", DIFF)).unwrap();
    assert_eq!(out.stdout.len(), DIFF);
}

#[test]
fn a_patch_for_a_prompt_is_read_to_the_diff_cap_then_replaced_by_a_note() {
    let d = tempfile::tempdir().unwrap();
    let git = fake(d.path(), "yes 0123456789abcdef | head -c 2097152");
    let staged = read::staged_text(&git, d.path());
    assert_eq!(staged.patch.len(), 2 << 20);
    let want = "0123456789abcdef\n".repeat(2500);
    assert_eq!(staged.patch.as_bytes()[..40_000], want.as_bytes()[..40_000]);
    let git = printing(d.path(), over(DIFF));
    assert_eq!(
        read::staged_text(&git, d.path()).patch,
        "[patch left out: over 32 MiB]"
    );
    let range = read::range_text(&git, d.path(), "base");
    assert_eq!(range.patch, "[patch left out: over 32 MiB]");
}

#[test]
fn a_patch_that_could_not_be_read_says_so() {
    let d = tempfile::tempdir().unwrap();
    let body = r#"case "$*" in *--stat*) echo " a | 1 +";; *) echo fatal >&2; exit 3;; esac"#;
    let git = fake(d.path(), body);
    let patch = read::staged_text(&git, d.path()).patch;
    assert!(patch.starts_with("[patch unavailable: "), "{patch}");
}

#[test]
fn a_failing_git_is_not_mistaken_for_a_large_one() {
    let d = tempfile::tempdir().unwrap();
    let git = fake(d.path(), "echo fatal >&2; exit 3");
    let e = read::diff_path(&git, d.path(), "a", false).unwrap_err();
    assert!(matches!(e, ReadError::Git(GitError::Failed { .. })), "{e}");
}

#[test]
fn the_outcome_names_what_was_left_out_and_the_cap() {
    let t = TooLarge {
        what: "the diff",
        limit: DIFF,
    };
    assert_eq!(
        t.to_string(),
        "the diff is too large to display (over 32 MiB)"
    );
    assert_eq!(t.limit_text(), "32 MiB");
    assert_eq!(size(1000), "1000 bytes");
}

#[test]
fn a_file_from_disk_over_its_cap_is_marked_too_large_not_binary() {
    let d = tempfile::tempdir().unwrap();
    let big = vec![b'x'; usize::try_from(FILE).unwrap() + 1];
    std::fs::write(d.path().join("big"), big).unwrap();
    let got = read::untracked_file(d.path(), "big").unwrap();
    let want = Content::TooLarge(TooLarge {
        what: "the file",
        limit: usize::try_from(FILE).unwrap(),
    });
    assert_eq!(got.content, want);
    assert!(got.hunks.is_empty());
    std::fs::write(d.path().join("nul"), b"a\0b").unwrap();
    assert_eq!(
        read::untracked_file(d.path(), "nul").unwrap().content,
        Content::Binary
    );
}
