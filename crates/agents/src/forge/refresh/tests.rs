use std::cell::RefCell;
use std::path::PathBuf;

use mono_core::domain::{Repo, RepoMeta, Stage, Task, TaskSource, Workstream};
use mono_core::store::tasks;

use super::*;

struct Seed {
    store: Store,
    repo: Repo,
    task: Task,
}

fn seed() -> Seed {
    let store = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: PathBuf::from("/src/acme"),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let task = Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "t".into(),
        purpose: String::new(),
        stage: Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    tasks::insert(store.conn(), &task).unwrap();
    Seed { store, repo, task }
}

fn add(s: &Seed, branch: &str, mr: Option<MergeRequest>) -> Workstream {
    let ws = Workstream {
        id: WorkstreamId::new(),
        task: s.task.id,
        repo: s.repo.id,
        branch: branch.into(),
        merge_request: mr,
        stage: Stage::Doing,
    };
    workstreams::insert(s.store.conn(), &ws).unwrap();
    ws
}

fn mr(number: u64, state: MergeRequestState) -> MergeRequest {
    MergeRequest {
        url: format!("https://example.com/mr/{number}"),
        number,
        state,
    }
}

fn stored(s: &Seed, ws: &Workstream) -> Option<MergeRequest> {
    workstreams::get(s.store.conn(), ws.id)
        .unwrap()
        .unwrap()
        .merge_request
}

#[test]
fn a_new_request_is_stored_once() {
    let s = seed();
    let ws = add(&s, "eng-1-x", None);
    let found = mr(4, MergeRequestState::Open);
    let lookup = |_: &Path, _: &str| Ok(Some(found.clone()));
    let first = refresh_with(&s.store, s.repo.id, &lookup, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        first.changed,
        vec![Change {
            workstream: ws.id,
            task: s.task.id,
            merge_request: Some(found.clone()),
        }]
    );
    assert_eq!(stored(&s, &ws), Some(found.clone()));
    let again = refresh_with(&s.store, s.repo.id, &lookup, &AtomicBool::new(false)).unwrap();
    assert_eq!(again, RefreshReport::default());
}

#[test]
fn the_lookup_gets_the_repository_path_and_branch() {
    let s = seed();
    add(&s, "eng-1-x", None);
    let seen = RefCell::new(Vec::new());
    let lookup = |p: &Path, b: &str| {
        seen.borrow_mut().push((p.to_owned(), b.to_owned()));
        Ok(None)
    };
    refresh_with(&s.store, s.repo.id, &lookup, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        *seen.borrow(),
        vec![(PathBuf::from("/src/acme"), "eng-1-x".to_owned())]
    );
}

#[test]
fn a_state_change_replaces_the_stored_request() {
    let s = seed();
    let ws = add(&s, "b", Some(mr(4, MergeRequestState::Open)));
    let lookup = |_: &Path, _: &str| Ok(Some(mr(4, MergeRequestState::Approved)));
    let report = refresh_with(&s.store, s.repo.id, &lookup, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.changed.len(), 1);
    assert_eq!(stored(&s, &ws), Some(mr(4, MergeRequestState::Approved)));
}

#[test]
fn no_request_found_clears_a_stored_one() {
    let s = seed();
    let ws = add(&s, "b", Some(mr(4, MergeRequestState::Closed)));
    let report = refresh_with(
        &s.store,
        s.repo.id,
        &|_: &Path, _: &str| Ok(None),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(report.changed.len(), 1);
    assert_eq!(stored(&s, &ws), None);
}

#[test]
fn a_failed_lookup_keeps_the_stored_request_and_is_reported() {
    let s = seed();
    let old = mr(4, MergeRequestState::Open);
    let ws = add(&s, "eng-1-x", Some(old.clone()));
    let lookup = |_: &Path, _: &str| Err(Error::MissingTool("glab"));
    let report = refresh_with(&s.store, s.repo.id, &lookup, &AtomicBool::new(false)).unwrap();
    assert!(report.changed.is_empty());
    assert_eq!(report.failed, vec!["eng-1-x: glab is not installed"]);
    assert_eq!(stored(&s, &ws), Some(old));
}

#[test]
fn merged_requests_and_the_default_branch_are_not_asked_about() {
    let s = seed();
    add(&s, "done", Some(mr(1, MergeRequestState::Merged)));
    add(&s, "main", None);
    let asked = RefCell::new(Vec::new());
    let lookup = |_: &Path, b: &str| {
        asked.borrow_mut().push(b.to_owned());
        Ok(None)
    };
    let report = refresh_with(&s.store, s.repo.id, &lookup, &AtomicBool::new(false)).unwrap();
    assert_eq!(report, RefreshReport::default());
    assert!(
        asked.borrow().is_empty(),
        "asked about {:?}",
        asked.borrow()
    );
    let _ = lookup(Path::new("."), "x");
    assert_eq!(*asked.borrow(), ["x"], "the spy does record");
}

#[test]
fn an_unknown_repository_has_nothing_to_refresh() {
    let s = seed();
    let asked = RefCell::new(0);
    let lookup = |_: &Path, _: &str| {
        *asked.borrow_mut() += 1;
        Ok(None)
    };
    let report = refresh_with(&s.store, RepoId::new(), &lookup, &AtomicBool::new(false)).unwrap();
    assert_eq!(report, RefreshReport::default());
    assert_eq!(*asked.borrow(), 0);
    let _ = lookup(Path::new("."), "x");
    assert_eq!(*asked.borrow(), 1, "the spy does count");
}

#[test]
fn due_waits_for_the_gap_since_the_last_refresh() {
    let now = Instant::now();
    let gap = Duration::from_secs(10);
    assert!(due(None, now, gap));
    assert!(!due(Some(now), now, gap));
    assert!(due(Some(now), now + gap, gap));
    assert!(!due(Some(now + gap), now, gap));
}

fn fake_runners(body: &'static str) -> RunnerFor {
    Arc::new(move |_| {
        let fake = move |_: &Path, _: &[String], _: Duration| Ok(body.as_bytes().to_vec());
        Ok(Box::new(fake) as Box<dyn crate::forge::Runner>)
    })
}

const MERGED_LIST: &str =
    include_str!("../../../../../tests/fixtures/forge/glab_mr_list_branch_merged.json");
const APPROVED_LIST: &str = include_str!("../../../../../tests/fixtures/forge/gh_pr_approved.json");

#[test]
fn refresh_repo_stores_the_request_once() {
    let s = seed();
    let ws = add(&s, "ada", None);
    let runners = fake_runners(MERGED_LIST);
    let url = "https://gitlab.example.com/acme/widget.git";
    let report = refresh_repo(&s.store, &runners, &s.repo, url).unwrap();
    assert_eq!(report.changed.len(), 1);
    assert_eq!(report.changed[0].task, s.task.id);
    assert_eq!(stored(&s, &ws).unwrap().state, MergeRequestState::Merged);
    let again = refresh_repo(&s.store, &runners, &s.repo, url).unwrap();
    assert_eq!(again, RefreshReport::default());
}

#[test]
fn refresh_repo_with_an_unknown_origin_reports_it_and_changes_nothing() {
    let s = seed();
    let ws = add(&s, "ada", None);
    let runners = fake_runners("[]");
    let report = refresh_repo(&s.store, &runners, &s.repo, "/srv/git/widget.git").unwrap();
    assert!(report.changed.is_empty());
    assert_eq!(report.failed.len(), 1);
    assert!(
        report.failed[0].starts_with("origin: "),
        "{:?}",
        report.failed
    );
    assert_eq!(stored(&s, &ws), None);
}

#[test]
fn refresh_repo_asks_the_tool_of_the_forge() {
    let s = seed();
    let ws = add(&s, "eng-2-rename-expiring-flag", None);
    let url = "git@github.com:acme/widget.git";
    refresh_repo(&s.store, &fake_runners(APPROVED_LIST), &s.repo, url).unwrap();
    assert_eq!(stored(&s, &ws).unwrap().state, MergeRequestState::Approved);
}

#[test]
fn a_stage_changed_during_the_lookup_survives_the_write() {
    let s = seed();
    let ws = add(&s, "ada", None);
    let found = mr(4, MergeRequestState::Open);
    let lookup = |_: &Path, _: &str| {
        let mut moved = ws.clone();
        moved.stage = Stage::Review;
        workstreams::update(s.store.conn(), &moved).unwrap();
        Ok(Some(found.clone()))
    };
    refresh_with(&s.store, s.repo.id, &lookup, &AtomicBool::new(false)).unwrap();
    let got = workstreams::get(s.store.conn(), ws.id).unwrap().unwrap();
    assert_eq!(got.stage, Stage::Review);
    assert_eq!(got.merge_request, Some(found));
}

#[test]
fn a_cancelled_refresh_looks_up_and_writes_nothing_more() {
    let s = seed();
    let first = add(&s, "a-one", None);
    let second = add(&s, "b-two", None);
    let cancel = AtomicBool::new(false);
    let asked = RefCell::new(Vec::new());
    let lookup = |_: &Path, b: &str| {
        asked.borrow_mut().push(b.to_owned());
        cancel.store(true, Ordering::SeqCst);
        Ok(Some(mr(4, MergeRequestState::Open)))
    };
    let report = refresh_with(&s.store, s.repo.id, &lookup, &cancel).unwrap();
    assert_eq!(*asked.borrow(), ["a-one"]);
    assert_eq!(report, RefreshReport::default());
    assert_eq!(stored(&s, &first), None);
    assert_eq!(stored(&s, &second), None);
}

#[test]
fn next_wait_is_the_shortest_time_to_a_dirty_repository_being_due() {
    let (a, b) = (RepoId::new(), RepoId::new());
    let now = Instant::now();
    let gap = Duration::from_secs(5);
    let mut dirty = HashSet::new();
    let mut last = HashMap::new();
    assert_eq!(next_wait(&dirty, &last, now, gap), None);
    dirty.insert(a);
    last.insert(a, now);
    assert_eq!(next_wait(&dirty, &last, now, gap), Some(gap));
    dirty.insert(b);
    assert_eq!(next_wait(&dirty, &last, now, gap), Some(Duration::ZERO));
    last.insert(b, now);
    last.insert(a, now.checked_sub(Duration::from_secs(2)).unwrap());
    let wait = next_wait(&dirty, &last, now, gap).unwrap();
    assert_eq!(wait, Duration::from_secs(3));
}

#[test]
fn tip_key_keeps_only_the_workstream_branches() {
    let tips = ["main 111", "ada 222", "bob 333", "ada-2 444"].map(|l| {
        l.split_once(' ')
            .map(|(n, o)| (n.to_owned(), o.to_owned()))
            .unwrap()
    });
    let branches = vec!["ada".to_owned(), "bob".to_owned()];
    assert_eq!(tip_key(&tips, &branches), "ada 222\nbob 333");
    assert_eq!(tip_key(&tips, &[]), "");
    assert_eq!(tip_key(&[], &branches), "");
}

#[test]
fn an_event_run_needs_moved_or_unknown_tips() {
    assert!(should_run(None, Some("a 1")));
    assert!(should_run(Some("a 1"), Some("a 2")));
    assert!(should_run(Some("a 1"), None));
    assert!(!should_run(Some("a 1"), Some("a 1")));
}

#[test]
fn health_reports_a_failure_once_and_a_recovery_once() {
    let id = RepoId::new();
    let mut failing = HashSet::new();
    assert_eq!(health(&mut failing, id, false), Health::Same);
    assert_eq!(health(&mut failing, id, true), Health::Started);
    assert_eq!(health(&mut failing, id, true), Health::Same);
    assert_eq!(health(&mut failing, id, false), Health::Recovered);
    assert_eq!(health(&mut failing, id, false), Health::Same);
}

#[test]
fn a_repository_without_a_remote_refreshes_quietly() {
    let git = Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
    let dir = tempfile::tempdir().unwrap();
    git.raw(dir.path(), &["init", "-q"], Duration::from_secs(10))
        .unwrap();
    let s = seed();
    let repo = Repo {
        path: dir.path().to_owned(),
        ..s.repo.clone()
    };
    repos::update(s.store.conn(), &repo).unwrap();
    add(&s, "feat/x", None);
    let runner_for: RunnerFor = Arc::new(|forge| Err(Error::MissingTool(forge.tool())));
    let ctx = Ctx {
        bus: Bus::new(),
        git,
        runner_for,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let mut worker = Worker::new(s.store);
    run_repo(&mut worker, &ctx, repo.id, true);
    assert!(
        worker.failing.is_empty(),
        "no remote is no forge: nothing to warn about"
    );
}

#[test]
fn a_missing_remote_is_absent_but_other_git_failures_are_not() {
    let missing = Error::Git(mono_git::run::GitError::Failed {
        argv: vec!["remote".into(), "get-url".into(), "origin".into()],
        code: Some(2),
        stderr: "error: No such remote 'origin'".into(),
    });
    assert!(missing.absent());
    let other = Error::Git(mono_git::run::GitError::NotFound);
    assert!(!other.absent());
}

#[test]
fn the_refresh_reads_the_mode_and_stores_a_flip_to_merge_requests() {
    let fixture = |name: &str| {
        let path = format!(
            "{}/../../tests/fixtures/forge/github/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(path).unwrap()
    };
    let answering = |repo: &'static str| -> RunnerFor {
        Arc::new(move |_| {
            let repo_body = fixture(repo);
            let said = String::from_utf8(fixture("protection_unprotected.err")).unwrap();
            let run = move |_: &Path, argv: &[String], _: Duration| {
                if argv[1] == "repos/acme-dev/widget" {
                    Ok(repo_body.clone())
                } else {
                    Err(Error::Tool {
                        tool: "gh",
                        message: format!("exited with 1: {}", said.trim()),
                    })
                }
            };
            Ok(Box::new(run) as Box<dyn super::super::Runner>)
        })
    };
    let git = Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null");
    let work = tempfile::tempdir().unwrap();
    let wait = Duration::from_secs(10);
    git.raw(work.path(), &["init", "-q", "-b", "main"], wait)
        .unwrap();
    git.raw(
        work.path(),
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:acme-dev/widget.git",
        ],
        wait,
    )
    .unwrap();
    let mut own = seed();
    own.repo.path = work.path().to_owned();
    read_mode(
        &own.store,
        &git,
        &answering("repo_admin.json"),
        &own.repo,
        Forge::GitHub,
    );
    assert!(mode::shared().direct_allowed(own.repo.id, false), "read");
    assert_eq!(mode::shared().mode(own.repo.id, false), Mode::Direct);
    assert_eq!(repo_mode::get(own.store.conn(), own.repo.id).unwrap(), None);
    let mut public = seed();
    public.repo.path = work.path().to_owned();
    read_mode(
        &public.store,
        &git,
        &answering("repo_noadmin.json"),
        &public.repo,
        Forge::GitHub,
    );
    assert_eq!(mode::shared().mode(public.repo.id, false), Mode::Mr);
    assert_eq!(
        repo_mode::get(public.store.conn(), public.repo.id).unwrap(),
        Some(true)
    );
}
