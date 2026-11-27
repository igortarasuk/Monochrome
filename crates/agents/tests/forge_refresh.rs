#![allow(
    clippy::unwrap_used,
    clippy::await_holding_lock,
    clippy::disallowed_methods
)]

mod common;

use std::time::Duration;

use common::*;
use mono_agents::forge::refresh::{refresh_repo, spawn_refresher};
use mono_core::domain::{
    MergeRequest, MergeRequestState, Repo, RepoId, RepoMeta, Stage, Task, TaskId, TaskSource,
    Workstream, WorkstreamId,
};
use mono_core::events::{Bus, Event};
use mono_core::store::{Store, repos, tasks, workstreams};

const WAIT: Duration = Duration::from_secs(20);

struct Fixture {
    w: World,
    store: Store,
    repo: Repo,
    task: Task,
    ws: Workstream,
    glab: std::path::PathBuf,
}

fn setup() -> Fixture {
    let w = world(GITLAB_URL);
    let store = Store::open(&w.path("mono.db")).unwrap();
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
        title: "t".into(),
        purpose: String::new(),
        stage: Stage::Doing,
        tags: vec![],
        blocked_by: vec![],
    };
    tasks::insert(store.conn(), &task).unwrap();
    let ws = Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: repo.id,
        branch: "ada".into(),
        merge_request: None,
        stage: Stage::Doing,
    };
    workstreams::insert(store.conn(), &ws).unwrap();
    let list = w.path("list.json");
    std::fs::write(&list, fixture("glab_mr_list_branch_merged.json")).unwrap();
    let glab = fake_tool(w.root.path(), "glab", "mr", &list, &w.path("glab.log"));
    Fixture {
        w,
        store,
        repo,
        task,
        ws,
        glab,
    }
}

fn stored(f: &Fixture) -> Option<MergeRequest> {
    workstreams::get(f.store.conn(), f.ws.id)
        .unwrap()
        .unwrap()
        .merge_request
}

fn merged() -> MergeRequest {
    MergeRequest {
        url: "https://gitlab.example.com/acme/widget/-/merge_requests/2".into(),
        number: 2,
        state: MergeRequestState::Merged,
    }
}

#[test]
fn refresh_repo_stores_the_request_the_forge_reports() {
    let _turn = serial();
    let f = setup();
    let t = runners(Some(f.glab.clone()), None);
    let report = refresh_repo(&f.store, &t, &f.repo, GITLAB_URL).unwrap();
    assert_eq!(report.changed.len(), 1);
    assert_eq!(report.changed[0].task, f.task.id);
    assert!(report.failed.is_empty());
    assert_eq!(stored(&f), Some(merged()));
}

#[test]
fn a_missing_tool_is_reported_and_storage_is_kept() {
    let _turn = serial();
    let f = setup();
    let t = runners(None, None);
    let report = refresh_repo(&f.store, &t, &f.repo, GITLAB_URL).unwrap();
    assert!(report.changed.is_empty());
    assert_eq!(report.failed, vec!["ada: glab is not installed"]);
    assert_eq!(stored(&f), None);
}

async fn next_task_changed(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> TaskId {
    let wait = async {
        loop {
            if let Ok(Event::TaskChanged(t)) = rx.recv().await {
                return t;
            }
        }
    };
    tokio::time::timeout(WAIT, wait)
        .await
        .unwrap_or_else(|_| panic!("no TaskChanged within {WAIT:?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repo_changed_event_refreshes_that_repository() {
    let _turn = serial();
    let f = setup();
    let bus = Bus::new();
    let mut seen = bus.subscribe();
    let worker = Store::open(&f.w.path("mono.db")).unwrap();
    let t = runners(Some(f.glab.clone()), None);
    let task = spawn_refresher(
        bus.clone(),
        worker,
        f.w.git.clone(),
        t,
        vec![f.repo.id],
        Duration::from_secs(3600),
    );
    bus.publish(Event::RepoChanged {
        repo: f.repo.id,
        generation: 1,
    });
    assert_eq!(next_task_changed(&mut seen).await, f.task.id);
    assert_eq!(stored(&f), Some(merged()));
    task.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_interval_refreshes_every_repository_without_an_event() {
    let _turn = serial();
    let f = setup();
    let bus = Bus::new();
    let mut seen = bus.subscribe();
    let worker = Store::open(&f.w.path("mono.db")).unwrap();
    let t = runners(Some(f.glab.clone()), None);
    let task = spawn_refresher(
        bus.clone(),
        worker,
        f.w.git.clone(),
        t,
        vec![f.repo.id],
        Duration::from_millis(50),
    );
    assert_eq!(next_task_changed(&mut seen).await, f.task.id);
    assert_eq!(stored(&f), Some(merged()));
    task.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_for_an_unknown_repository_is_skipped() {
    let _turn = serial();
    let f = setup();
    let bus = Bus::new();
    let mut seen = bus.subscribe();
    let worker = Store::open(&f.w.path("mono.db")).unwrap();
    let t = runners(Some(f.glab.clone()), None);
    let task = spawn_refresher(
        bus.clone(),
        worker,
        f.w.git.clone(),
        t,
        vec![f.repo.id],
        Duration::from_secs(3600),
    );
    for (repo, generation) in [(RepoId::new(), 1), (f.repo.id, 2)] {
        bus.publish(Event::RepoChanged { repo, generation });
    }
    assert_eq!(next_task_changed(&mut seen).await, f.task.id);
    task.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_task_ends_it_at_once() {
    let _turn = serial();
    let f = setup();
    let bus = Bus::new();
    let worker = Store::open(&f.w.path("mono.db")).unwrap();
    let t = runners(Some(f.glab.clone()), None);
    let task = spawn_refresher(
        bus.clone(),
        worker,
        f.w.git.clone(),
        t,
        vec![f.repo.id],
        Duration::from_secs(3600),
    );
    task.stop();
    tokio::time::timeout(WAIT, task.join()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_lookup_does_not_stop_the_loop() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let _turn = serial();
    let f = setup();
    let bus = Bus::new();
    let mut seen = bus.subscribe();
    let worker = Store::open(&f.w.path("mono.db")).unwrap();
    let good = runners(Some(f.glab.clone()), None);
    let failed_once = std::sync::Arc::new(AtomicBool::new(false));
    let flag = failed_once.clone();
    let flaky: mono_agents::forge::RunnerFor = std::sync::Arc::new(move |forge| {
        if flag.swap(true, Ordering::SeqCst) {
            good(forge)
        } else {
            Err(mono_agents::forge::Error::MissingTool("glab"))
        }
    });
    let task = spawn_refresher(
        bus.clone(),
        worker,
        f.w.git.clone(),
        flaky,
        vec![f.repo.id],
        Duration::from_millis(50),
    );
    assert_eq!(next_task_changed(&mut seen).await, f.task.id);
    assert!(failed_once.load(Ordering::SeqCst));
    assert_eq!(stored(&f), Some(merged()));
    task.stop();
}
