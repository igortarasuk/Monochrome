#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::path::Path;

use time::OffsetDateTime;

use super::*;
use crate::client;
use crate::server::{Config, Running, State, start};
use crate::store::personal;

async fn up(dir: &Path) -> Running {
    start(Config {
        data: dir.to_owned(),
        listen: "127.0.0.1:0".parse().unwrap(),
        hosts: vec!["localhost".into()],
    })
    .await
    .unwrap()
}

fn ep(r: &Running) -> Endpoint {
    Endpoint {
        addr: r.addr.to_string(),
        name: "localhost".into(),
        ca_pem: r.ca_pem.clone(),
    }
}

struct Dev {
    dir: tempfile::TempDir,
    client: Client,
    actor: String,
}

async fn dev(r: &Running, data: &Path, actor: &str) -> Dev {
    let now = OffsetDateTime::now_utc();
    let code = crate::cli::new_code();
    State::open(data, now)
        .unwrap()
        .directory()
        .invite(&code, "alice/work", None, now + time::Duration::hours(1))
        .unwrap();
    let id = client::enroll(&ep(r), &code, (actor, "work"))
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), &ep(r), &id, None).unwrap();
    let (ep2, id2) = load(dir.path()).unwrap();
    Dev {
        client: Client::new(ep2, &id2).unwrap(),
        dir,
        actor: actor.into(),
    }
}

fn rows(actor: &str, clocks: std::ops::RangeInclusive<u64>) -> Vec<Row> {
    clocks
        .map(|clock| Row {
            actor: actor.into(),
            clock,
            kind: "event".into(),
            body: "{}".into(),
            origin: None,
        })
        .collect()
}

fn quick(ttl: u64) -> Options {
    Options {
        tick: Duration::from_millis(50),
        ttl_secs: ttl,
        ..Options::default()
    }
}

fn me() -> i64 {
    i64::from(std::process::id())
}

fn tenant() -> String {
    personal("alice/work")
}

async fn server_rows(d: &Dev) -> Vec<Row> {
    d.client
        .pull(&Pull {
            tenant: tenant(),
            ..Pull::default()
        })
        .await
        .unwrap()
        .rows
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_device_cannot_write_a_session_the_first_holds() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path(), "actor-a").await;
    let b = dev(&r, data.path(), "actor-b").await;
    let (qa, qb) = (
        Queue::open(a.dir.path()).unwrap(),
        Queue::open(b.dir.path()).unwrap(),
    );
    qa.live(&tenant(), "s-1", me()).unwrap();
    qa.enqueue(&tenant(), Some("s-1"), &rows(&a.actor, 1..=2))
        .unwrap();
    let t = tick(&a.client, &qa, &quick(60)).await.unwrap();
    assert_eq!(t.pushed, 2);
    let held = &qa.status().unwrap().leases[0];
    assert_eq!(held.fencing, Some(1));
    qb.live(&tenant(), "s-1", me()).unwrap();
    qb.enqueue(&tenant(), Some("s-1"), &rows(&b.actor, 1..=1))
        .unwrap();
    let t = tick(&b.client, &qb, &quick(60)).await.unwrap();
    assert_eq!(t.pushed, 0);
    let st = qb.status().unwrap();
    assert_eq!(st.queued, 1, "kept, not lost");
    assert_eq!(st.leases[0].fencing, None);
    assert!(
        st.leases[0]
            .problem
            .as_deref()
            .unwrap()
            .contains("live on device")
    );
    let ask = LeaseAsk {
        tenant: tenant(),
        session: "s-1".into(),
        fencing: None,
        ttl_secs: 60,
    };
    let state = b.client.lease(proto::LEASE_STATE, &ask).await.unwrap();
    assert!(
        state.live,
        "AS1: continue here stays off while it is live elsewhere"
    );
    let forged = b
        .client
        .push_fenced(
            &tenant(),
            rows(&b.actor, 2..=2),
            Some(Fence {
                session: "s-1".into(),
                fencing: 1,
            }),
        )
        .await;
    assert!(matches!(
        forged,
        Err(ClientError::Refused { status: 409, .. })
    ));
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_lease_lets_another_device_continue_and_the_old_number_is_refused() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path(), "actor-a").await;
    let b = dev(&r, data.path(), "actor-b").await;
    let (qa, qb) = (
        Queue::open(a.dir.path()).unwrap(),
        Queue::open(b.dir.path()).unwrap(),
    );
    qa.live(&tenant(), "s-1", me()).unwrap();
    tick(&a.client, &qa, &quick(1)).await.unwrap();
    assert_eq!(qa.status().unwrap().leases[0].fencing, Some(1));
    tokio::time::sleep(Duration::from_millis(1300)).await;
    qb.live(&tenant(), "s-1", me()).unwrap();
    qb.enqueue(&tenant(), Some("s-1"), &rows(&b.actor, 1..=1))
        .unwrap();
    let t = tick(&b.client, &qb, &quick(60)).await.unwrap();
    assert_eq!(t.pushed, 1, "continued here");
    assert_eq!(qb.status().unwrap().leases[0].fencing, Some(2));
    qa.enqueue(&tenant(), Some("s-1"), &rows(&a.actor, 1..=1))
        .unwrap();
    let t = tick(&a.client, &qa, &quick(60)).await.unwrap();
    assert_eq!(t.pushed, 0, "a stale writer writes nothing");
    let st = qa.status().unwrap();
    assert_eq!((st.queued, st.leases[0].fencing), (1, None));
    let stale = a
        .client
        .push_fenced(
            &tenant(),
            rows(&a.actor, 1..=1),
            Some(Fence {
                session: "s-1".into(),
                fencing: 1,
            }),
        )
        .await;
    assert!(matches!(
        stale,
        Err(ClientError::Refused { status: 409, .. })
    ));
    assert!(server_rows(&a).await.iter().all(|r| r.actor == "actor-b"));
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lease_that_expired_while_offline_is_taken_again_and_its_rows_pushed() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path(), "actor-a").await;
    let qa = Queue::open(a.dir.path()).unwrap();
    qa.live(&tenant(), "s-1", me()).unwrap();
    tick(&a.client, &qa, &quick(1)).await.unwrap();
    assert_eq!(qa.status().unwrap().leases[0].fencing, Some(1));
    tokio::time::sleep(Duration::from_millis(1300)).await;
    qa.enqueue(&tenant(), Some("s-1"), &rows(&a.actor, 1..=1))
        .unwrap();
    let t = tick(&a.client, &qa, &quick(60)).await.unwrap();
    assert_eq!(t.pushed, 1, "nobody took the session: it continues here");
    let st = qa.status().unwrap();
    assert_eq!(
        (
            st.queued,
            st.leases[0].fencing,
            st.leases[0].problem.clone()
        ),
        (0, Some(2), None)
    );
    assert!(!qa.lost(&tenant(), "s-1").unwrap());
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lease_another_device_held_meanwhile_stays_lost() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path(), "actor-a").await;
    let b = dev(&r, data.path(), "actor-b").await;
    let (qa, qb) = (
        Queue::open(a.dir.path()).unwrap(),
        Queue::open(b.dir.path()).unwrap(),
    );
    qa.live(&tenant(), "s-1", me()).unwrap();
    tick(&a.client, &qa, &quick(1)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1300)).await;
    qb.live(&tenant(), "s-1", me()).unwrap();
    tick(&b.client, &qb, &quick(1)).await.unwrap();
    assert_eq!(qb.status().unwrap().leases[0].fencing, Some(2));
    tokio::time::sleep(Duration::from_millis(1300)).await;
    qa.enqueue(&tenant(), Some("s-1"), &rows(&a.actor, 1..=1))
        .unwrap();
    let t = tick(&a.client, &qa, &quick(60)).await.unwrap();
    assert_eq!(t.pushed, 0, "another device wrote in between");
    assert!(qa.lost(&tenant(), "s-1").unwrap());
    let ask = LeaseAsk {
        tenant: tenant(),
        session: "s-1".into(),
        fencing: None,
        ttl_secs: 60,
    };
    let state = a.client.lease(proto::LEASE_STATE, &ask).await.unwrap();
    assert!(!state.live, "the lease taken by mistake is given back");
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_session_is_pushed_then_released_and_a_gone_owner_ends_it() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path(), "actor-a").await;
    let b = dev(&r, data.path(), "actor-b").await;
    let qa = Queue::open(a.dir.path()).unwrap();
    qa.live(&tenant(), "s-1", me()).unwrap();
    tick(&a.client, &qa, &quick(60)).await.unwrap();
    qa.enqueue(&tenant(), Some("s-1"), &rows(&a.actor, 1..=3))
        .unwrap();
    assert!(qa.end(&tenant(), "s-1").unwrap());
    let t = tick(&a.client, &qa, &quick(60)).await.unwrap();
    assert_eq!((t.pushed, t.released), (3, 1));
    assert!(qa.status().unwrap().leases.is_empty());
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let gone = i64::from(child.id());
    child.wait().unwrap();
    let qb = Queue::open(b.dir.path()).unwrap();
    qb.live(&tenant(), "s-1", gone).unwrap();
    let t = tick(&b.client, &qb, &quick(60)).await.unwrap();
    assert_eq!(
        (t.ended, t.released),
        (1, 1),
        "the owner is gone: ended and released"
    );
    let ask = LeaseAsk {
        tenant: tenant(),
        session: "s-1".into(),
        fencing: None,
        ttl_secs: 60,
    };
    let state = a.client.lease(proto::LEASE_STATE, &ask).await.unwrap();
    assert!(!state.live);
    assert_eq!(state.fencing, 2);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_queued_before_the_app_exits_are_pushed_by_the_client_later() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path(), "actor-a").await;
    {
        let app = Queue::open(a.dir.path()).unwrap();
        app.enqueue(&tenant(), None, &rows(&a.actor, 1..=4))
            .unwrap();
    }
    let st = Queue::open(a.dir.path()).unwrap().status().unwrap();
    assert_eq!((st.queued, st.running), (4, false));
    let opts = quick(60);
    run(
        a.dir.path(),
        &opts,
        tokio::time::sleep(Duration::from_millis(200)),
    )
    .await
    .unwrap();
    assert_eq!(server_rows(&a).await.len(), 4);
    let st = Queue::open(a.dir.path()).unwrap().status().unwrap();
    assert_eq!(st.queued, 0);
    assert!(st.last_push_at.is_some() && st.heartbeat_at.is_some());
    assert!(!st.running, "stopped after the run");
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_client_runs_per_profile_folder_and_pulls_other_devices_rows() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = dev(&r, data.path(), "actor-a").await;
    let b = dev(&r, data.path(), "actor-b").await;
    let held = hold(a.dir.path()).unwrap();
    assert!(held.is_some());
    assert!(hold(a.dir.path()).unwrap().is_none());
    let blocked = run(a.dir.path(), &quick(60), async {}).await;
    assert!(matches!(blocked, Err(DaemonError::Running)));
    assert_eq!(
        ensure_running(Path::new("/nonexistent/mono-sync"), a.dir.path(), None).unwrap(),
        Started::Already
    );
    drop(held);
    b.client
        .push(&tenant(), rows(&b.actor, 1..=2))
        .await
        .unwrap();
    let qa = Queue::open(a.dir.path()).unwrap();
    let t = tick(&a.client, &qa, &quick(60)).await.unwrap();
    assert_eq!(t.pulled, 2);
    assert_eq!(qa.inbox(0, 10).unwrap().len(), 2);
    let t = tick(&a.client, &qa, &quick(60)).await.unwrap();
    assert_eq!(t.pulled, 0, "the marks move");
    r.stop().await;
}
