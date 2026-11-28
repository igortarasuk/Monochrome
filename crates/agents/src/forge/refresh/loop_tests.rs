#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;
use std::sync::{Mutex, mpsc};

use mono_core::domain::{Repo, RepoMeta, Stage, Task, TaskSource, Workstream};
use mono_core::store::tasks;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::super::Runner;
use super::*;

const NONE: &str =
    include_str!("../../../../../tests/fixtures/forge/glab_mr_list_branch_none.json");
const MERGED: &str =
    include_str!("../../../../../tests/fixtures/forge/glab_mr_list_branch_merged.json");
const WAIT: Duration = Duration::from_secs(20);

struct Rig {
    dir: tempfile::TempDir,
    git: Git,
    repo: Repo,
    ws: Vec<Workstream>,
}

fn test_git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_AUTHOR_NAME", "Acme Dev")
        .with_env("GIT_AUTHOR_EMAIL", "dev@example.com")
        .with_env("GIT_COMMITTER_NAME", "Acme Dev")
        .with_env("GIT_COMMITTER_EMAIL", "dev@example.com")
}

fn g(rig_git: &Git, dir: &Path, argv: &[&str]) {
    rig_git.raw(dir, argv, WAIT).unwrap();
}

fn db(dir: &Path) -> PathBuf {
    dir.join("mono.db")
}

fn rig(branches: &[&str]) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let git = test_git();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    g(&git, &work, &["init", "-q", "-b", "main"]);
    g(
        &git,
        &work,
        &["commit", "-q", "--allow-empty", "-m", "base"],
    );
    let url = "https://gitlab.example.com/acme/widget.git";
    g(&git, &work, &["remote", "add", "origin", url]);
    for b in branches {
        g(&git, &work, &["branch", b]);
    }
    let store = Store::open(&db(dir.path())).unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: work,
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
        title: "t".into(),
        purpose: String::new(),
        stage: Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    tasks::insert(store.conn(), &task).unwrap();
    let ws = branches
        .iter()
        .map(|b| {
            let w = Workstream {
                id: WorkstreamId::new(),
                task: task.id,
                repo: repo.id,
                branch: (*b).to_owned(),
                merge_request: None,
                stage: Stage::Doing,
            };
            workstreams::insert(store.conn(), &w).unwrap();
            w
        })
        .collect();
    Rig { dir, git, repo, ws }
}

fn move_tip(r: &Rig, branch: &str) {
    g(&r.git, &r.repo.path, &["switch", "-q", branch]);
    g(
        &r.git,
        &r.repo.path,
        &["commit", "-q", "--allow-empty", "-m", "more"],
    );
}

fn counting(tx: UnboundedSender<String>, body: &'static str) -> RunnerFor {
    Arc::new(move |_| {
        let tx = tx.clone();
        let run = move |_: &Path, argv: &[String], _: Duration| {
            if argv.first().map(String::as_str) == Some("api") {
                return Ok(b"{}".to_vec());
            }
            let _ = tx.send(argv[2].clone());
            Ok(body.as_bytes().to_vec())
        };
        Ok(Box::new(run) as Box<dyn Runner>)
    })
}

async fn next(rx: &mut UnboundedReceiver<String>) -> String {
    tokio::time::timeout(WAIT, rx.recv())
        .await
        .unwrap()
        .unwrap()
}

fn start(r: &Rig, runners: RunnerFor, gap: Duration) -> (Bus, Handle) {
    let bus = Bus::new();
    let store = Store::open(&db(r.dir.path())).unwrap();
    let h = spawn_with_gap(
        bus.clone(),
        store,
        r.git.clone(),
        runners,
        vec![r.repo.id],
        Duration::from_secs(3600),
        gap,
    );
    (bus, h)
}

fn changed(r: &Rig) -> Event {
    Event::RepoChanged {
        repo: r.repo.id,
        generation: 1,
    }
}

#[tokio::test]
async fn events_inside_the_gap_are_deferred_not_dropped() {
    let r = rig(&["ada"]);
    let (tx, mut rx) = unbounded_channel();
    let gap = Duration::from_millis(400);
    let (bus, handle) = start(&r, counting(tx, NONE), gap);
    next(&mut rx).await;
    for _ in 0..2 {
        let before = Instant::now();
        move_tip(&r, "ada");
        bus.publish(changed(&r));
        next(&mut rx).await;
        assert!(
            before.elapsed() >= Duration::from_millis(250),
            "{:?}",
            before.elapsed()
        );
    }
    handle.stop();
    handle.join().await;
}

#[tokio::test]
async fn an_event_that_moved_no_branch_tip_makes_no_forge_call() {
    let r = rig(&["ada"]);
    let (tx, mut rx) = unbounded_channel();
    let (bus, handle) = start(&r, counting(tx, NONE), Duration::from_millis(50));
    next(&mut rx).await;
    bus.publish(changed(&r));
    let quiet = tokio::time::timeout(Duration::from_millis(400), rx.recv()).await;
    assert!(quiet.is_err(), "unexpected forge call");
    handle.stop();
    handle.join().await;
}

#[tokio::test]
async fn a_lagged_receiver_marks_every_repository_dirty() {
    let r = rig(&["ada"]);
    let (tx, mut rx) = unbounded_channel();
    let (bus, handle) = start(&r, counting(tx, NONE), Duration::from_millis(50));
    next(&mut rx).await;
    move_tip(&r, "ada");
    for generation in 0..2000 {
        bus.publish(Event::RepoChanged {
            repo: RepoId::new(),
            generation,
        });
    }
    next(&mut rx).await;
    handle.stop();
    handle.join().await;
}

struct Signal(mpsc::Sender<()>);

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

#[tokio::test]
async fn stopping_mid_run_writes_nothing_and_asks_no_further() {
    let r = rig(&["ada", "bob"]);
    let (entered_tx, mut entered_rx) = unbounded_channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let (done_tx, done_rx) = mpsc::channel();
    let guard = Arc::new(Signal(done_tx));
    let runners: RunnerFor = Arc::new(move |_| {
        let _keep = guard.clone();
        let entered = entered_tx.clone();
        let release = release_rx.clone();
        let run = move |_: &Path, argv: &[String], _: Duration| {
            if argv.first().map(String::as_str) == Some("api") {
                return Ok(b"{}".to_vec());
            }
            let _ = entered.send(argv[2].clone());
            let _ = release.lock().unwrap().recv();
            Ok(MERGED.as_bytes().to_vec())
        };
        Ok(Box::new(run) as Box<dyn Runner>)
    });
    let (_bus, handle) = start(&r, runners, Duration::from_millis(50));
    assert_eq!(next(&mut entered_rx).await, "--source-branch=ada");
    handle.stop();
    release_tx.send(()).unwrap();
    let ended = tokio::task::spawn_blocking(move || done_rx.recv_timeout(WAIT)).await;
    assert!(ended.unwrap().is_ok(), "run did not end");
    assert!(entered_rx.try_recv().is_err(), "a second lookup started");
    let store = Store::open(&db(r.dir.path())).unwrap();
    for w in &r.ws {
        let got = workstreams::get(store.conn(), w.id).unwrap().unwrap();
        assert_eq!(got.merge_request, None, "{}", w.branch);
    }
}
