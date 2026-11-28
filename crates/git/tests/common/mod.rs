#![allow(dead_code)]

use std::path::Path;
use std::time::Duration;

use mono_git::run::Git;

pub(crate) fn isolated_git(home: &Path) -> Git {
    let mut git = Git::locate()
        .expect("git on PATH")
        .with_env("HOME", home)
        .with_env("XDG_CONFIG_HOME", home)
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_EDITOR", "true")
        .with_env("GIT_CONFIG_COUNT", "1")
        .with_env("GIT_CONFIG_KEY_0", "commit.gpgsign")
        .with_env("GIT_CONFIG_VALUE_0", "false");
    for (k, v) in [
        ("GIT_AUTHOR_NAME", "Acme Dev"),
        ("GIT_AUTHOR_EMAIL", "dev@example.com"),
        ("GIT_COMMITTER_NAME", "Acme Dev"),
        ("GIT_COMMITTER_EMAIL", "dev@example.com"),
    ] {
        git = git.with_env(k, v);
    }
    git
}

pub(crate) fn g(git: &Git, dir: &Path, argv: &[&str]) {
    git.raw(dir, argv, Duration::from_secs(60))
        .unwrap_or_else(|e| panic!("{e}"));
}

pub(crate) fn init(git: &Git, dir: &Path) {
    g(git, dir, &["init", "-q", "-b", "main"]);
}

pub(crate) fn commit_all(git: &Git, dir: &Path, msg: &str) {
    g(git, dir, &["add", "-A"]);
    g(git, dir, &["commit", "-q", "-m", msg]);
}
