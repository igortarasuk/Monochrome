#![allow(clippy::disallowed_methods)]

use std::sync::atomic::AtomicUsize;
use std::sync::{Mutex, mpsc};

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use mono_core::events::Event;

use super::*;

const GET: &str = include_str!("../../../../../tests/fixtures/ci/glab_ci_get_branch.json");
const WAIT: Duration = Duration::from_secs(20);
const URL: &str = "https://gitlab.example.com/acme/widget.git";

pub(super) fn test_git() -> Git {
    Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_AUTHOR_NAME", "Acme Dev")
        .with_env("GIT_AUTHOR_EMAIL", "dev@example.com")
        .with_env("GIT_COMMITTER_NAME", "Acme Dev")
        .with_env("GIT_COMMITTER_EMAIL", "dev@example.com")
}

struct Rig {
    dir: tempfile::TempDir,
    git: Git,
    id: RepoId,
}

fn g(r: &Rig, argv: &[&str]) {
    r.git.run(r.dir.path(), argv, WAIT).unwrap();
}

fn rig() -> Rig {
    let r = Rig {
        dir: tempfile::tempdir().unwrap(),
        git: test_git(),
        id: RepoId::new(),
    };
    g(&r, &["init", "-q", "-b", "main"]);
    g(&r, &["commit", "-q", "--allow-empty", "-m", "base"]);
    g(&r, &["branch", "ada"]);
    r
}

fn move_tip(r: &Rig) {
    g(r, &["switch", "-q", "ada"]);
    g(r, &["commit", "-q", "--allow-empty", "-m", "more"]);
}

fn target_of(r: &Rig, branch: &str) -> Target {
    Target {
        path: r.dir.path().to_owned(),
        origin_url: URL.to_owned(),
        branch: branch.to_owned(),
    }
}

fn target(r: &Rig) -> Lookup {
    let (id, t) = (r.id, target_of(r, "ada"));
    Arc::new(move |asked| (asked == id).then(|| t.clone()))
}

fn switching(r: &Rig, branch: &Arc<Mutex<String>>) -> Lookup {
    let (id, path, branch) = (r.id, r.dir.path().to_owned(), branch.clone());
    Arc::new(move |asked| {
        (asked == id).then(|| Target {
            path: path.clone(),
            origin_url: URL.to_owned(),
            branch: branch.lock().unwrap().clone(),
        })
    })
}

fn runners(tx: tokio::sync::mpsc::UnboundedSender<()>, fail_after: usize) -> RunnerFor {
    let count = Arc::new(AtomicUsize::new(0));
    Arc::new(move |_| {
        let tx = tx.clone();
        let count = count.clone();
        let run = move |_: &Path, _: &[String], _: Duration| {
            let n = count.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(());
            if n >= fail_after {
                return Err(Error::Tool {
                    tool: "glab",
                    message: "exited with 1: boom".into(),
                });
            }
            Ok(GET.as_bytes().to_vec())
        };
        Ok(Box::new(run) as Box<dyn Runner>)
    })
}

struct Started {
    bus: Bus,
    cache: Arc<PipelineCache>,
    handle: Handle,
    calls: UnboundedReceiver<()>,
}

fn start(r: &Rig, lookup: Lookup, fail_after: usize, interval: Duration) -> Started {
    let bus = Bus::new();
    let cache = Arc::new(PipelineCache::new());
    let (tx, calls) = unbounded_channel();
    let handle = spawn_with_gap(
        &bus,
        cache.clone(),
        r.git.clone(),
        runners(tx, fail_after),
        vec![r.id],
        lookup,
        interval,
        Duration::from_millis(50),
    );
    Started {
        bus,
        cache,
        handle,
        calls,
    }
}

async fn call(rx: &mut UnboundedReceiver<()>) {
    tokio::time::timeout(WAIT, rx.recv())
        .await
        .unwrap()
        .unwrap();
}

async fn quiet(rx: &mut UnboundedReceiver<()>) -> bool {
    let got = tokio::time::timeout(Duration::from_millis(400), rx.recv()).await;
    matches!(got, Err(_) | Ok(None))
}

fn changed(r: &Rig) -> Event {
    Event::RepoChanged {
        repo: r.id,
        generation: 1,
    }
}

async fn wait_until(cache: &PipelineCache, ready: impl Fn(&Snapshot) -> bool) {
    let mut rx = cache.subscribe();
    tokio::time::timeout(WAIT, rx.wait_for(|s| ready(s)))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn the_first_tick_fills_the_cache() {
    let r = rig();
    let mut s = start(&r, target(&r), usize::MAX, Duration::from_secs(3600));
    call(&mut s.calls).await;
    wait_until(&s.cache, |m| m.len() == 1).await;
    let (generation, p) = s.cache.latest(r.id).unwrap();
    assert!(generation > 0);
    assert_eq!((p.number, p.branch.as_str()), (604, "ada"));
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn an_event_that_moved_no_tip_makes_no_call() {
    let r = rig();
    let mut s = start(&r, target(&r), usize::MAX, Duration::from_secs(3600));
    call(&mut s.calls).await;
    s.bus.publish(changed(&r));
    s.bus
        .publish(Event::TaskChanged(mono_core::domain::TaskId::new()));
    assert!(quiet(&mut s.calls).await, "unexpected forge call");
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn an_event_that_moved_the_tip_makes_a_call() {
    let r = rig();
    let mut s = start(&r, target(&r), usize::MAX, Duration::from_secs(3600));
    call(&mut s.calls).await;
    move_tip(&r);
    s.bus.publish(changed(&r));
    call(&mut s.calls).await;
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn events_for_other_repositories_are_ignored() {
    let r = rig();
    let mut s = start(&r, target(&r), usize::MAX, Duration::from_secs(3600));
    call(&mut s.calls).await;
    move_tip(&r);
    s.bus.publish(Event::RepoChanged {
        repo: RepoId::new(),
        generation: 1,
    });
    assert!(quiet(&mut s.calls).await, "unexpected forge call");
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn a_lagged_receiver_marks_every_repository_dirty() {
    let r = rig();
    let mut s = start(&r, target(&r), usize::MAX, Duration::from_secs(3600));
    call(&mut s.calls).await;
    move_tip(&r);
    for generation in 0..2000 {
        s.bus.publish(Event::RepoChanged {
            repo: RepoId::new(),
            generation,
        });
    }
    call(&mut s.calls).await;
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn a_failing_forge_keeps_the_cache_and_the_loop() {
    let r = rig();
    let mut s = start(&r, target(&r), 1, Duration::from_millis(100));
    call(&mut s.calls).await;
    wait_until(&s.cache, |m| m.len() == 1).await;
    call(&mut s.calls).await;
    call(&mut s.calls).await;
    assert_eq!(s.cache.latest(r.id).unwrap().1.number, 604);
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn a_repository_without_a_target_is_dropped_from_the_cache() {
    let r = rig();
    let present = Arc::new(AtomicBool::new(true));
    let inner = target(&r);
    let flag = present.clone();
    let lookup: Lookup =
        Arc::new(move |id| flag.load(Ordering::SeqCst).then(|| inner(id)).flatten());
    let mut s = start(&r, lookup, usize::MAX, Duration::from_secs(3600));
    call(&mut s.calls).await;
    wait_until(&s.cache, |m| m.len() == 1).await;
    present.store(false, Ordering::SeqCst);
    s.bus.publish(changed(&r));
    wait_until(&s.cache, HashMap::is_empty).await;
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn stopping_ends_the_task_and_asks_nothing_more() {
    let r = rig();
    let mut s = start(&r, target(&r), usize::MAX, Duration::from_millis(100));
    call(&mut s.calls).await;
    s.handle.stop();
    s.handle.join().await;
    while s.calls.try_recv().is_ok() {}
    assert!(quiet(&mut s.calls).await, "call after stop");
}

#[tokio::test]
async fn the_public_spawn_runs_with_the_default_gap() {
    let r = rig();
    let bus = Bus::new();
    let cache = Arc::new(PipelineCache::new());
    let (tx, mut calls) = unbounded_channel();
    let (id, t) = (r.id, target_of(&r, "ada"));
    let handle = spawn_pipeline_refresher(
        &bus,
        cache.clone(),
        r.git.clone(),
        runners(tx, usize::MAX),
        vec![id],
        move |_| Some(t.clone()),
        Duration::from_secs(3600),
    );
    call(&mut calls).await;
    wait_until(&cache, |m| m.len() == 1).await;
    handle.stop();
    handle.join().await;
}

fn switched(r: &Rig, fail_after: usize) -> (Started, Arc<Mutex<String>>) {
    g(r, &["branch", "bob"]);
    let branch = Arc::new(Mutex::new("ada".to_owned()));
    let lookup = switching(r, &branch);
    (
        start(r, lookup, fail_after, Duration::from_secs(3600)),
        branch,
    )
}

#[tokio::test]
async fn switching_to_a_branch_at_the_same_commit_refreshes_the_cache() {
    let r = rig();
    let (mut s, branch) = switched(&r, usize::MAX);
    call(&mut s.calls).await;
    wait_until(&s.cache, |m| m.len() == 1).await;
    let (before, first) = s.cache.latest(r.id).unwrap();
    assert_eq!(first.branch, "ada");
    "bob".clone_into(&mut branch.lock().unwrap());
    s.bus.publish(changed(&r));
    call(&mut s.calls).await;
    wait_until(&s.cache, |m| m[&r.id].1.branch == "bob").await;
    assert!(s.cache.latest(r.id).unwrap().0 > before);
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn a_failed_lookup_after_a_switch_drops_the_other_branchs_entry() {
    let r = rig();
    let (mut s, branch) = switched(&r, 1);
    call(&mut s.calls).await;
    wait_until(&s.cache, |m| m.len() == 1).await;
    "bob".clone_into(&mut branch.lock().unwrap());
    s.bus.publish(changed(&r));
    call(&mut s.calls).await;
    wait_until(&s.cache, HashMap::is_empty).await;
    s.handle.stop();
    s.handle.join().await;
}

#[tokio::test]
async fn a_failed_lookup_on_the_same_branch_keeps_its_entry() {
    let r = rig();
    let mut s = start(&r, target(&r), 1, Duration::from_millis(100));
    call(&mut s.calls).await;
    wait_until(&s.cache, |m| m.len() == 1).await;
    call(&mut s.calls).await;
    call(&mut s.calls).await;
    assert_eq!(s.cache.latest(r.id).unwrap().1.branch, "ada");
    s.handle.stop();
    s.handle.join().await;
}

struct Signal(mpsc::Sender<()>);

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

#[tokio::test]
async fn stopping_mid_run_writes_nothing_to_the_cache() {
    let r = rig();
    let (entered_tx, mut entered_rx) = unbounded_channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let (done_tx, done_rx) = mpsc::channel();
    let guard = Arc::new(Signal(done_tx));
    let runner_for: RunnerFor = Arc::new(move |_| {
        let _keep = guard.clone();
        let entered = entered_tx.clone();
        let release = release_rx.clone();
        let run = move |_: &Path, _: &[String], _: Duration| {
            let _ = entered.send(());
            let _ = release.lock().unwrap().recv();
            Ok(GET.as_bytes().to_vec())
        };
        Ok(Box::new(run) as Box<dyn Runner>)
    });
    let cache = Arc::new(PipelineCache::new());
    let bus = Bus::new();
    let handle = spawn_with_gap(
        &bus,
        cache.clone(),
        r.git.clone(),
        runner_for,
        vec![r.id],
        target(&r),
        Duration::from_secs(3600),
        Duration::from_millis(50),
    );
    call(&mut entered_rx).await;
    handle.stop();
    release_tx.send(()).unwrap();
    let ended = tokio::task::spawn_blocking(move || done_rx.recv_timeout(WAIT)).await;
    assert!(ended.unwrap().is_ok(), "run did not end");
    assert_eq!(cache.latest(r.id), None);
}
