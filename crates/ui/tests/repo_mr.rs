#![allow(clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use mono_agents::forge::{Error, Forge, Runner, RunnerFor, ToolRunner};
use mono_core::domain::{
    MergeRequestState, Repo, RepoId, RepoMeta, Stage, Task, TaskId, TaskSource, Workstream,
    WorkstreamId,
};
use mono_core::events::{Bus, Event};
use mono_core::store::{Store, repos, tasks, workstreams};
use mono_git::ops::Policy;
use mono_git::run::Git;
use mono_ui::repo::jobs::{Session, attach, push_mr, start};
use mono_ui::repo::model::{MrJob, OpEnd};

const GITHUB_URL: &str = "git@github.com:acme/widget.git";
const BRANCH: &str = "docs/gh-skill-gh-api-field-passing";

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn fixture(name: &str) -> String {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/forge/");
    std::fs::read_to_string(format!("{dir}{name}")).unwrap()
}

fn isolated_git(home: &Path) -> Git {
    let mut git = Git::locate()
        .unwrap()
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

struct World {
    _home: tempfile::TempDir,
    root: tempfile::TempDir,
    git: Git,
    work: PathBuf,
    bare: PathBuf,
    log: PathBuf,
}

fn g(w: &World, argv: &[&str]) -> String {
    let out = w.git.run(&w.work, argv, Duration::from_secs(60)).unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn world() -> World {
    let home = tempfile::tempdir().unwrap();
    let git = isolated_git(home.path());
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("origin.git");
    let work = root.path().join("work");
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let w = World {
        _home: home,
        log: root.path().join("gh.log"),
        root,
        git,
        work,
        bare,
    };
    let run = |dir: &Path, argv: &[&str]| {
        w.git.run(dir, argv, Duration::from_secs(60)).unwrap();
    };
    run(&w.bare, &["init", "-q", "--bare", "-b", "main"]);
    run(&w.work, &["init", "-q", "-b", "main"]);
    std::fs::write(w.work.join("a.txt"), "base\n").unwrap();
    run(&w.work, &["add", "-A"]);
    run(&w.work, &["commit", "-q", "-m", "base"]);
    run(&w.work, &["remote", "add", "origin", GITHUB_URL]);
    let key = format!("url.{}.pushInsteadOf", w.bare.display());
    run(&w.work, &["config", &key, GITHUB_URL]);
    run(&w.work, &["push", "-q", "origin", "main"]);
    run(&w.work, &["switch", "-q", "-c", BRANCH]);
    let work = w.work.canonicalize().unwrap();
    World { work, ..w }
}

fn gh(w: &World) -> PathBuf {
    let none = w.root.path().join("none.json");
    let live = w.root.path().join("live.json");
    std::fs::write(&none, fixture("gh_pr_list_branch_none.json")).unwrap();
    std::fs::write(&live, fixture("gh_pr_list_branch.json")).unwrap();
    let made = w.root.path().join("gh.made");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\n\
         case \"$1 $2\" in\n\
         'pr list') if [ -f '{made}' ]; then cat '{live}'; else cat '{none}'; fi ;;\n\
         'pr create') touch '{made}'; echo 'https://example.com/created' ;;\n\
         *) echo \"unexpected $*\" >&2; exit 2 ;;\nesac\n",
        log = w.log.display(),
        made = made.display(),
        live = live.display(),
        none = none.display(),
    );
    let path = w.root.path().join("gh");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn runners(gh: PathBuf) -> RunnerFor {
    Arc::new(move |forge| match forge {
        Forge::GitHub => Ok(Box::new(ToolRunner::new("gh", gh.clone())) as Box<dyn Runner>),
        Forge::GitLab => Err(Error::MissingTool("glab")),
    })
}

struct Rig {
    w: World,
    db: PathBuf,
    s: Arc<Session>,
    repo: RepoId,
    task: TaskId,
    rx: tokio::sync::broadcast::Receiver<Event>,
    runners: RunnerFor,
}

fn rig(bound: bool) -> Rig {
    let w = world();
    let db = w.root.path().join("m.db");
    let store = Store::open(&db).unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: w.work.clone(),
        name: "widget".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    let task = Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "Rename the flag".into(),
        purpose: String::new(),
        stage: Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    tasks::insert(store.conn(), &task).unwrap();
    if bound {
        let ws = Workstream {
            id: WorkstreamId::new(),
            task: task.id,
            repo: repo.id,
            branch: BRANCH.into(),
            merge_request: None,
            stage: Stage::Doing,
        };
        workstreams::insert(store.conn(), &ws).unwrap();
    }
    let bus = Bus::new();
    let rx = bus.subscribe();
    let s = start(&w.work, bus, Some(store), None, w.git.clone(), None)
        .unwrap()
        .0;
    let runners = runners(gh(&w));
    Rig {
        w,
        db,
        s,
        repo: repo.id,
        task: task.id,
        rx,
        runners,
    }
}

fn job() -> MrJob {
    MrJob {
        generation: 1,
        branch: BRANCH.into(),
        policy: Policy {
            default_branch: "main".into(),
            direct_commits_allowed: false,
            remote: None,
        },
        base: "main".into(),
        title: "Rename the expiring flag".into(),
        linear_ids: vec!["ENG-1".into()],
        body: "Rename the expiring flag\n\nWhy it matters.".into(),
    }
}

fn dirty(w: &World) {
    std::fs::write(w.work.join("a.txt"), "changed\n").unwrap();
    std::fs::write(w.work.join("new.txt"), "new\n").unwrap();
}

fn stored(r: &Rig) -> Option<mono_core::domain::MergeRequest> {
    let store = Store::open(&r.db).unwrap();
    workstreams::by_repo_branch(store.conn(), r.repo, BRANCH)
        .unwrap()
        .and_then(|w| w.merge_request)
}

fn task_changed(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Option<TaskId> {
    std::iter::from_fn(|| rx.try_recv().ok()).find_map(|e| match e {
        Event::TaskChanged(t) => Some(t),
        _ => None,
    })
}

fn ahead(w: &World) {
    std::fs::write(w.work.join("a.txt"), "renamed\n").unwrap();
    g(w, &["commit", "-q", "-am", "Rename the expiring flag"]);
}

#[test]
fn committed_work_is_pushed_opened_and_recorded() {
    let _turn = serial();
    let mut r = rig(true);
    ahead(&r.w);
    let done = push_mr(&r.s, &r.runners, &job());
    assert_eq!(done.end, OpEnd::Done);
    let link = done.created.unwrap();
    assert_eq!((link.branch.as_str(), link.number), (BRANCH, 14700));
    assert_eq!(link.url, "https://github.com/acme/widget/pull/14700");
    let mr = stored(&r).unwrap();
    assert_eq!((mr.number, mr.state), (14700, MergeRequestState::Open));
    assert_eq!(task_changed(&mut r.rx), Some(r.task));
    assert_eq!(g(&r.w, &["status", "--porcelain"]), "");
    let subject = g(&r.w, &["log", "-1", "--format=%s"]);
    assert_eq!(subject, "Rename the expiring flag");
    let log = std::fs::read_to_string(&r.w.log).unwrap();
    assert!(
        log.contains("--title=[ENG-1] Rename the expiring flag "),
        "{log}"
    );
    assert!(log.contains("\n\nRefs: ENG-1"), "{log}");
    let pushed = r.w.git.run(
        &r.w.bare,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{BRANCH}"),
        ],
        Duration::from_secs(30),
    );
    assert!(pushed.is_ok(), "the branch reached the remote");
    assert!(r.s.handle.latest().staged.is_empty());
}

#[test]
fn a_branch_without_a_workstream_still_gets_its_link() {
    let _turn = serial();
    let mut r = rig(false);
    ahead(&r.w);
    let done = push_mr(&r.s, &r.runners, &job());
    assert_eq!(done.end, OpEnd::Done);
    assert_eq!(done.created.unwrap().number, 14700);
    assert_eq!(stored(&r), None);
    assert_eq!(task_changed(&mut r.rx), None, "no task changed");
}

#[test]
fn a_refusal_is_a_card_and_stores_nothing() {
    let _turn = serial();
    let mut r = rig(true);
    let mut refused = job();
    refused.policy.default_branch = BRANCH.into();
    dirty(&r.w);
    let done = push_mr(&r.s, &r.runners, &refused);
    let OpEnd::Failed(card) = done.end else {
        panic!("{:?}", done.end);
    };
    assert_eq!(card.title, "Create MR failed");
    assert!(
        card.detail
            .contains("direct commits to docs/gh-skill-gh-api-field-passing"),
        "{}",
        card.detail
    );
    assert_eq!(done.created, None);
    assert_eq!(stored(&r), None);
    assert_eq!(task_changed(&mut r.rx), None);
    assert!(g(&r.w, &["status", "--porcelain"]).contains("new.txt"));
}

#[test]
fn a_missing_tool_is_said_by_name() {
    let _turn = serial();
    let r = rig(true);
    dirty(&r.w);
    let none: RunnerFor = Arc::new(|_| Err(Error::MissingTool("gh")));
    let done = push_mr(&r.s, &none, &job());
    let OpEnd::Failed(card) = done.end else {
        panic!("{:?}", done.end);
    };
    assert!(
        card.detail.contains("gh is not installed"),
        "{}",
        card.detail
    );
}

#[test]
fn an_orphan_branch_becomes_a_doing_workstream_of_the_chosen_task() {
    let mut r = rig(false);
    g(&r.w, &["branch", "old"]);
    attach(&r.s, "old", r.task).unwrap();
    let store = Store::open(&r.db).unwrap();
    let ws = workstreams::by_repo_branch(store.conn(), r.repo, "old")
        .unwrap()
        .unwrap();
    assert_eq!(
        (ws.task, ws.stage, ws.merge_request),
        (r.task, Stage::Doing, None)
    );
    assert_eq!(task_changed(&mut r.rx), Some(r.task));
    let again = attach(&r.s, "old", r.task).unwrap_err();
    assert_eq!(again.title, "Cannot attach the branch");
    assert!(again.detail.contains("already belongs"), "{}", again.detail);
}

#[test]
fn attaching_needs_a_store_and_a_registered_project() {
    let r = rig(false);
    let bare = start(&r.w.work, Bus::new(), None, None, r.w.git.clone(), None)
        .unwrap()
        .0;
    let card = attach(&bare, "old", r.task).unwrap_err();
    assert!(card.detail.contains("no task store"), "{}", card.detail);
    let empty = Store::open_in_memory().unwrap();
    let unregistered = start(
        &r.w.work,
        Bus::new(),
        Some(empty),
        None,
        r.w.git.clone(),
        None,
    )
    .unwrap()
    .0;
    assert!(attach(&unregistered, "old", r.task).is_err());
}

#[test]
fn a_checkout_between_the_confirm_and_the_job_stops_the_job() {
    let _turn = serial();
    let mut r = rig(true);
    g(&r.w, &["switch", "-q", "-c", "other"]);
    dirty(&r.w);
    let done = push_mr(&r.s, &r.runners, &job());
    let OpEnd::Failed(card) = done.end else {
        panic!("{:?}", done.end);
    };
    assert_eq!(card.title, "Create MR failed");
    assert!(
        card.detail.contains("HEAD is other, not"),
        "{}",
        card.detail
    );
    assert_eq!(done.created, None);
    assert_eq!(stored(&r), None, "the workstream of the other branch");
    assert_eq!(task_changed(&mut r.rx), None);
    assert!(g(&r.w, &["status", "--porcelain"]).contains("new.txt"));
    let gh_ran = std::fs::read_to_string(&r.w.log).unwrap_or_default();
    assert!(gh_ran.is_empty(), "no tool ran: {gh_ran}");
    g(&r.w, &["switch", "-q", "--detach"]);
    let done = push_mr(&r.s, &r.runners, &job());
    let OpEnd::Failed(card) = done.end else {
        panic!("{:?}", done.end);
    };
    assert!(card.detail.contains("HEAD is detached"), "{}", card.detail);
}

#[test]
fn push_mr_opens_what_is_committed_and_leaves_the_work_tree_as_it_was() {
    let _turn = serial();
    let r = rig(true);
    std::fs::write(r.w.work.join("a.txt"), "ahead\n").unwrap();
    g(&r.w, &["commit", "-q", "-am", "ahead"]);
    dirty(&r.w);
    let before = g(&r.w, &["status", "--porcelain"]);
    let done = push_mr(&r.s, &r.runners, &job());
    assert_eq!(done.end, OpEnd::Done);
    assert_eq!(done.created.unwrap().number, 14700);
    assert_eq!(stored(&r).unwrap().number, 14700);
    assert_eq!(g(&r.w, &["status", "--porcelain"]), before);
    assert_eq!(g(&r.w, &["log", "-1", "--format=%s"]), "ahead");
}
