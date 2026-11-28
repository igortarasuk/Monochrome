#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]
mod common;

use std::os::unix::ffi::OsStrExt;

use common::*;
use mono_git::ops::{Error, OpRequest, Policy, apply};
use mono_git::snapshot::snapshot;

#[test]
#[cfg_attr(target_os = "macos", ignore = "APFS refuses non-UTF-8 file names")]
fn a_temp_dir_that_is_not_utf8_is_refused_before_git_runs() {
    let root = tempfile::tempdir().unwrap();
    let git = isolated_git(root.path());
    let repo = root.path().join("r");
    std::fs::create_dir(&repo).unwrap();
    init(&git, &repo);
    std::fs::write(repo.join("a"), "1\n").unwrap();
    commit_all(&git, &repo, "base");
    std::fs::write(repo.join("a"), "2\n").unwrap();
    g(&git, &repo, &["add", "a"]);
    let odd = root.path().join(std::ffi::OsStr::from_bytes(b"tmp-\xff"));
    std::fs::create_dir(&odd).unwrap();
    tempfile::env::override_temp_dir(&odd).unwrap();
    let policy = Policy {
        default_branch: "trunk".into(),
        direct_commits_allowed: false,
        remote: None,
    };
    let s = snapshot(&git, &repo, 1).unwrap();
    let commit = apply(
        &git,
        &repo,
        &s,
        &policy,
        &OpRequest::Commit {
            message: "m".into(),
        },
    );
    assert!(
        matches!(
            commit,
            Err(Error::Invalid {
                what: "commit message file",
                ..
            })
        ),
        "{commit:?}"
    );
    let patch = b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-1\n+2\n".to_vec();
    let staged = apply(&git, &repo, &s, &policy, &OpRequest::UnstagePatch { patch });
    assert!(
        matches!(
            staged,
            Err(Error::Invalid {
                what: "patch file",
                ..
            })
        ),
        "{staged:?}"
    );
}
