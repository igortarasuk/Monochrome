#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::path::Path;
use std::time::{Duration, Instant};

use mono_sync::client::{self, Client, Endpoint};
use mono_sync::daemon::{self, Started};
use mono_sync::proto::personal;
use mono_sync::proto::{Pull, Row};
use mono_sync::queue::Queue;
use mono_sync_server::server::{Config, State, start};
use time::OffsetDateTime;

async fn until(mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if ok() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_starts_a_separate_client_that_outlives_it_and_stops_on_request() {
    let data = tempfile::tempdir().unwrap();
    let r = start(Config {
        data: data.path().to_owned(),
        listen: "127.0.0.1:0".parse().unwrap(),
        hosts: vec!["localhost".into()],
    })
    .await
    .unwrap();
    let ep = Endpoint {
        addr: r.addr.to_string(),
        name: "localhost".into(),
        ca_pem: r.ca_pem.clone(),
    };
    let now = OffsetDateTime::now_utc();
    let code = mono_sync_server::cli::new_code();
    State::open(data.path(), now)
        .unwrap()
        .directory()
        .invite(&code, "alice/work", None, now + time::Duration::hours(1))
        .unwrap();
    let id = client::enroll(&ep, &code, ("actor-a", "work"))
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    daemon::save(dir.path(), &ep, &id, None).unwrap();
    let tenant = personal("alice/work");
    let row = Row {
        actor: "actor-a".into(),
        clock: 1,
        kind: "event".into(),
        body: "{}".into(),
        origin: None,
    };
    Queue::open(dir.path())
        .unwrap()
        .enqueue(&tenant, None, &[row])
        .unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_mono-sync"));
    let started = daemon::ensure_running(bin, dir.path(), None).unwrap();
    assert!(matches!(started, Started::Spawned(_)));
    let status = || Queue::open(dir.path()).unwrap().status().unwrap();
    assert!(until(|| status().queued == 0).await, "{:?}", status());
    assert!(status().running);
    assert_eq!(
        daemon::ensure_running(bin, dir.path(), None).unwrap(),
        Started::Already
    );
    let c = Client::new(ep, &id).unwrap();
    let got = c
        .pull(&Pull {
            tenant,
            ..Pull::default()
        })
        .await
        .unwrap();
    assert_eq!(got.rows.len(), 1);
    assert!(daemon::stop(dir.path()).unwrap());
    assert!(until(|| !status().running).await, "{:?}", status());
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_stops_the_running_client_after_it_sent_what_waited() {
    let data = tempfile::tempdir().unwrap();
    let r = start(Config {
        data: data.path().to_owned(),
        listen: "127.0.0.1:0".parse().unwrap(),
        hosts: vec!["localhost".into()],
    })
    .await
    .unwrap();
    let ep = Endpoint {
        addr: r.addr.to_string(),
        name: "localhost".into(),
        ca_pem: r.ca_pem.clone(),
    };
    let now = OffsetDateTime::now_utc();
    let enroll = async |actor: &str| {
        let code = mono_sync_server::cli::new_code();
        State::open(data.path(), now)
            .unwrap()
            .directory()
            .invite(&code, "alice/work", None, now + time::Duration::hours(1))
            .unwrap();
        client::enroll(&ep, &code, (actor, "work")).await.unwrap()
    };
    let (id, other) = (enroll("actor-a").await, enroll("actor-b").await);
    let dir = tempfile::tempdir().unwrap();
    daemon::save(dir.path(), &ep, &id, None).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_mono-sync"));
    daemon::ensure_running(bin, dir.path(), None).unwrap();
    let status = || Queue::open(dir.path()).unwrap().status().unwrap();
    assert!(until(|| status().running).await, "{:?}", status());
    let row = Row {
        actor: "actor-a".into(),
        clock: 1,
        kind: "event".into(),
        body: "{}".into(),
        origin: None,
    };
    let tenant = personal("alice/work");
    Queue::open(dir.path())
        .unwrap()
        .enqueue(&tenant, None, &[row])
        .unwrap();
    let left = mono_sync::leave::leave(dir.path(), None).await.unwrap();
    assert_eq!((left.unsent, left.kept_on_server), (0, None));
    assert!(!mono_sync::local::enrolled(dir.path()));
    assert!(daemon::hold(dir.path()).unwrap().is_some(), "it stopped");
    let got = Client::new(ep.clone(), &other)
        .unwrap()
        .pull(&Pull {
            tenant,
            ..Pull::default()
        })
        .await
        .unwrap();
    assert_eq!(got.rows.len(), 1, "sent before it left");
    r.stop().await;
}
