use std::fs;
use std::time::Duration;

use mono_core::domain::{RepoId, RepoMeta};
use mono_core::memory::Kind;
use mono_core::store::repos;
use time::OffsetDateTime;
use time::macros::datetime;

use super::*;
use crate::harness::Recorder;

const LOCAL: Duration = Duration::from_secs(30);
const T0: OffsetDateTime = datetime!(2026-11-01 09:00:00 UTC);
const X_BLOB: &str = "587be6b4c3f93f93c489c0111bba5596147a26cb";

fn git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

fn repo_at(dir: &Path) -> Repo {
    git()
        .run(dir, &["init", "-q", "-b", "main"], LOCAL)
        .unwrap();
    Repo {
        id: RepoId::new(),
        path: dir.to_path_buf(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    }
}

#[test]
fn files_hash_as_git_does_and_missing_ones_are_none() {
    let dir = tempfile::tempdir().unwrap();
    repo_at(dir.path());
    fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    let paths = ["a.txt", "gone.txt", "sub", "bad\nname"].map(String::from);
    let got = worktree_blobs(&git(), dir.path(), &paths).unwrap();
    assert_eq!(got.get("a.txt"), Some(&Some(X_BLOB.to_owned())));
    assert_eq!(got.get("gone.txt"), Some(&None));
    assert_eq!(got.get("sub"), Some(&None), "a directory is no file");
    assert!(!got.contains_key("bad\nname"), "unsendable is unknown");
    assert!(worktree_blobs(&git(), dir.path(), &[]).unwrap().is_empty());
}

#[test]
fn a_failed_hash_run_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let missing = Git::new("/nonexistent/git".into());
    let err = worktree_blobs(&missing, dir.path(), &["a.txt".into()]).unwrap_err();
    assert!(matches!(err, Error::Git(_)), "{err}");
}

fn project() -> (tempfile::TempDir, tempfile::TempDir, Store, Repo) {
    let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let repo = repo_at(dir.path());
    fs::write(
        dir.path().join("calc.py"),
        "def add(a, b):\n    return a + b\n",
    )
    .unwrap();
    fs::write(dir.path().join("fmt.py"), "x\n").unwrap();
    let store = Store::open_in_memory().unwrap();
    repos::insert(store.conn(), &repo).unwrap();
    let rec = Recorder::begin(&store, data.path(), None, "claude", "m", T0).unwrap();
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/claude/memory-fix.jsonl"
    );
    fs::copy(fixture, rec.path()).unwrap();
    let origin = sessions::Origin {
        repo: repo.id,
        branch: Some("main".into()),
        title: "fix".into(),
        profile: None,
    };
    sessions::set_origin(store.conn(), rec.id(), &origin).unwrap();
    let gone = Path::new("/home/acme/project");
    sessions::set_worktree(store.conn(), rec.id(), gone, None).unwrap();
    (dir, data, store, repo)
}

#[test]
fn restructure_rewrites_each_sessions_co_changes_and_leaves_records() {
    let (_dir, data, store, repo) = project();
    let sum = restructure(&git(), &store, data.path(), &repo).unwrap();
    assert_eq!((sum.sessions, sum.pairs, sum.restaled), (1, 1, 0));
    assert!(memory::list(store.conn(), repo.id).unwrap().is_empty());
    let again = restructure(&git(), &store, data.path(), &repo).unwrap();
    assert_eq!(again, sum);
    assert_eq!(
        memory::cochanges(store.conn(), repo.id, "calc.py").unwrap(),
        [("fmt.py".to_owned(), 1)]
    );
}

#[test]
fn an_edited_linked_file_makes_its_records_stale() {
    let (dir, _data, store, repo) = project();
    let mut clock = memory::clock(store.conn()).unwrap();
    let d = mono_core::memory::Draft {
        id: clock.tick(),
        parent: None,
        session: None,
        kind: Kind::Convention,
        source: mono_core::memory::Source::Reducer,
        text: "fmt.py holds the formatter".into(),
        links: vec![mono_core::memory::Link {
            path: "fmt.py".into(),
            blob: Some(X_BLOB.into()),
        }],
        evidence: vec![],
    };
    memory::insert(store.conn(), repo.id, T0, &[d]).unwrap();
    assert_eq!(refresh_stale(&git(), &store, &repo).unwrap(), 0);
    fs::write(dir.path().join("fmt.py"), "y\n").unwrap();
    assert_eq!(refresh_stale(&git(), &store, &repo).unwrap(), 1);
    let all = memory::list(store.conn(), repo.id).unwrap();
    assert!(all.iter().all(|r| r.stale));
}

#[test]
fn a_session_without_a_readable_transcript_is_skipped() {
    let (_dir, data, store, repo) = project();
    let other = tempfile::tempdir().unwrap();
    let sum = restructure(&git(), &store, other.path(), &repo).unwrap();
    assert_eq!(sum, Summary::default(), "the transcript lies elsewhere");
    drop(data);
}
