#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::path::Path;

use mono_core::memory::Kind;
use mono_core::store::{memory, shares};
use mono_sync::client;
use mono_sync::daemon;
use mono_sync::leave::{LeaveError, Left, leave};
use mono_sync::local::enrolled;
use mono_sync::proto::{Row, Target, personal};
use mono_sync::queue::Queue;
use mono_sync::share::{Dest, Item, preview, share};
use time::OffsetDateTime;

use crate::server::Running;

use super::share::{Device, USER, WORK, device, git, invite, record, rules, tick, up};

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    all.sort();
    all
}

async fn send(d: &Device, text: &str) {
    let (rules, g) = (rules(), git());
    let item = Item::Record(record(d, None, Kind::Convention, text, &["Makefile"]));
    let scope = d.scope(&rules, &g);
    let p = preview(&scope, &item).unwrap();
    let now = OffsetDateTime::now_utc();
    share(
        &scope,
        &d.sync,
        (&item, &Dest::MyDevices, &p.bytes),
        None,
        now,
    )
    .unwrap();
    tick(d).await;
}

fn texts(d: &Device) -> Vec<String> {
    let mut all: Vec<String> = memory::list(d.store.conn(), d.repo.id)
        .unwrap()
        .into_iter()
        .map(|m| m.text)
        .collect();
    all.sort();
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_revokes_the_device_and_removes_its_key_but_keeps_what_was_learned() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, None).await;
    let b = device(&r, data.path(), USER, None).await;
    send(&a, "use rg").await;
    tick(&b).await;
    let ca = b.sync.join(mono_sync::cert::CA_FILE);
    std::fs::write(&ca, "pem").unwrap();
    let me = daemon::load(&b.sync).unwrap().1.device;
    let left = leave(&b.sync, Some(&b.db())).await.unwrap();
    assert_eq!(
        left,
        Left {
            device: me.clone(),
            unsent: 0,
            kept_on_server: None
        }
    );
    assert!(!enrolled(&b.sync));
    assert_eq!(names(&b.sync), [daemon::LOCK, mono_sync::cert::CA_FILE]);
    assert_eq!(texts(&b), ["use rg"], "memory stays here");
    let seen = mono_sync::tenant::members(&a.sync, &personal(USER))
        .await
        .unwrap();
    let there = seen.members[0].devices.iter().find(|d| d.id == me).unwrap();
    assert!(there.revoked);
    assert!(
        b.client.whoami().await.is_err(),
        "the old certificate is dead"
    );
    assert!(a.client.whoami().await.is_ok(), "the other device goes on");
    assert!(matches!(
        leave(&b.sync, None).await,
        Err(LeaveError::NotJoined(_))
    ));
    r.stop().await;
}

async fn link(d: Device, r: &Running, data: &Path) -> Device {
    let ep = client::Endpoint {
        addr: r.addr.to_string(),
        name: "localhost".into(),
        ca_pem: r.ca_pem.clone(),
    };
    let actor = shares::actor(d.store.conn()).unwrap();
    let id = client::enroll(&ep, &invite(data, USER, None), (&actor, "work"))
        .await
        .unwrap();
    daemon::save(&d.sync, &ep, &id, Some(WORK)).unwrap();
    Device {
        client: client::Client::new(ep, &id).unwrap(),
        ..d
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_linked_again_receives_what_was_sent_while_it_was_away_and_nothing_twice() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, None).await;
    let b = device(&r, data.path(), USER, None).await;
    send(&a, "before").await;
    tick(&b).await;
    leave(&b.sync, Some(&b.db())).await.unwrap();
    send(&a, "while away").await;
    let b = link(b, &r, data.path()).await;
    tick(&b).await;
    assert_eq!(texts(&b), ["before", "while away"]);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_linked_to_another_server_receives_from_its_first_record() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (r1, r2) = (up(one.path()).await, up(two.path()).await);
    let a = device(&r1, one.path(), USER, None).await;
    let b = device(&r1, one.path(), USER, None).await;
    for text in ["one", "three", "two"] {
        send(&a, text).await;
    }
    tick(&b).await;
    leave(&b.sync, Some(&b.db())).await.unwrap();
    let c = device(&r2, two.path(), USER, None).await;
    let b = link(b, &r2, two.path()).await;
    send(&c, "zero").await;
    tick(&b).await;
    assert_eq!(texts(&b), ["one", "three", "two", "zero"]);
    r1.stop().await;
    r2.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_server_does_not_hold_the_device_and_the_answer_says_what_was_lost() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let b = device(&r, data.path(), USER, None).await;
    r.stop().await;
    let row = Row {
        actor: shares::actor(b.store.conn()).unwrap(),
        clock: 1,
        kind: "event".into(),
        body: "{}".into(),
        origin: None,
    };
    Queue::open(&b.sync)
        .unwrap()
        .enqueue(&personal(USER), None, &[row])
        .unwrap();
    let left = leave(&b.sync, Some(&b.db())).await.unwrap();
    assert_eq!(left.unsent, 1);
    assert!(left.kept_on_server.is_some());
    assert!(!enrolled(&b.sync));
    assert_eq!(names(&b.sync), [daemon::LOCK]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_revoked_elsewhere_can_still_leave() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let a = device(&r, data.path(), USER, None).await;
    let b = device(&r, data.path(), USER, None).await;
    let me = daemon::load(&b.sync).unwrap().1.device;
    mono_sync::tenant::revoke(&a.sync, &personal(USER), Target::Device(me))
        .await
        .unwrap();
    let left = leave(&b.sync, None).await.unwrap();
    assert_eq!(left.kept_on_server, None);
    assert!(!enrolled(&b.sync));
    r.stop().await;
}
