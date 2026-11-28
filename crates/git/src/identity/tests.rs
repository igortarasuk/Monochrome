use std::path::Path;
use std::time::Duration;

use mono_core::identity::normal_url;

use super::*;

const QUERY: Duration = Duration::from_secs(10);

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

fn init(dir: &Path) {
    git()
        .run(dir, &["init", "-q", "-b", "main"], QUERY)
        .unwrap();
}

#[test]
fn clones_share_an_identity_by_remote_and_a_bare_repo_falls_back_to_its_first_commit() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for d in [a.path(), b.path()] {
        init(d);
        git()
            .run(
                d,
                &["remote", "add", "origin", "git@git.example.org:g/w.git"],
                QUERY,
            )
            .unwrap();
    }
    assert_eq!(of(&git(), a.path()), of(&git(), b.path()));
    let c = tempfile::tempdir().unwrap();
    init(c.path());
    assert!(of(&git(), c.path()).starts_with("path:"));
    let g = git()
        .with_env("GIT_AUTHOR_NAME", "a")
        .with_env("GIT_AUTHOR_EMAIL", "a@b")
        .with_env("GIT_COMMITTER_NAME", "a")
        .with_env("GIT_COMMITTER_EMAIL", "a@b");
    g.run(
        c.path(),
        &["commit", "-q", "--allow-empty", "-m", "x"],
        QUERY,
    )
    .unwrap();
    assert!(of(&git(), c.path()).starts_with("commit:"));
}

#[test]
fn the_identity_is_origin_even_when_the_branch_tracks_another_remote() {
    let d = tempfile::tempdir().unwrap();
    init(d.path());
    let run = |argv: &[&str]| {
        git().run(d.path(), argv, QUERY).unwrap();
    };
    run(&["remote", "add", "origin", "git@git.example.org:g/w.git"]);
    let before = of(&git(), d.path());
    assert_eq!(before, normal_url("git@git.example.org:g/w.git"));
    run(&["remote", "add", "upstream", "git@git.example.org:up/w.git"]);
    run(&["config", "branch.main.remote", "upstream"]);
    run(&["symbolic-ref", "HEAD", "refs/heads/main"]);
    assert_eq!(
        of(&git(), d.path()),
        before,
        "the branch's remote is not it"
    );
    run(&["remote", "remove", "origin"]);
    assert!(of(&git(), d.path()).starts_with("path:"), "no commit yet");
    let g = git()
        .with_env("GIT_AUTHOR_NAME", "a")
        .with_env("GIT_AUTHOR_EMAIL", "a@b")
        .with_env("GIT_COMMITTER_NAME", "a")
        .with_env("GIT_COMMITTER_EMAIL", "a@b");
    g.run(
        d.path(),
        &["commit", "-q", "--allow-empty", "-m", "x"],
        QUERY,
    )
    .unwrap();
    let first = g
        .run(d.path(), &["rev-list", "--max-parents=0", "HEAD"], QUERY)
        .unwrap();
    let first = String::from_utf8_lossy(&first.stdout).trim().to_owned();
    assert_eq!(of(&git(), d.path()), format!("commit:{first}"));
}
