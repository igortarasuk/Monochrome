#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::path::{Path, PathBuf};

use mono_sync::client::{self, Client, ClientError, Endpoint};
use mono_sync::daemon;
use mono_sync::proto::{Row, Target, personal};
use mono_sync::queue::Queue;
use mono_sync::tenant::*;
use time::OffsetDateTime;

use crate::server::{Config, Running, State, start};

const TEAM: &str = "team:acme";

async fn up(data: &Path) -> Running {
    let r = start(Config {
        data: data.to_owned(),
        listen: "127.0.0.1:0".parse().unwrap(),
        hosts: vec!["localhost".into()],
    })
    .await
    .unwrap();
    State::open(data, OffsetDateTime::now_utc())
        .unwrap()
        .directory()
        .create_team(TEAM, "Acme", "carol/work")
        .unwrap();
    r
}

fn ep(r: &Running) -> Endpoint {
    Endpoint {
        addr: r.addr.to_string(),
        name: "localhost".into(),
        ca_pem: r.ca_pem.clone(),
    }
}

fn server_code(data: &Path, user: &str) -> String {
    let now = OffsetDateTime::now_utc();
    let code = crate::cli::new_code();
    State::open(data, now)
        .unwrap()
        .directory()
        .invite(&code, user, None, now + time::Duration::hours(1))
        .unwrap();
    code
}

struct Dev {
    _root: tempfile::TempDir,
    dir: PathBuf,
    device: String,
}

async fn enroll(r: &Running, code: &str, actor: &str) -> Result<Dev, ClientError> {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("sync");
    let id = client::enroll(&ep(r), code, (actor, "work")).await?;
    daemon::save(&dir, &ep(r), &id, None).unwrap();
    Ok(Dev {
        _root: root,
        dir,
        device: id.device,
    })
}

fn status(e: TenantError) -> (u16, String) {
    match e {
        TenantError::Client(ClientError::Refused { status, why, .. }) => (status, why),
        other => panic!("not a refusal: {other}"),
    }
}

fn tenants(d: &Dev) -> Vec<String> {
    daemon::load(&d.dir).unwrap().1.tenants
}

async fn push(d: &Dev, tenant: &str, clock: u64) -> Result<(), ClientError> {
    let (ep, id) = daemon::load(&d.dir).unwrap();
    let row = Row {
        actor: id.actor.clone(),
        clock,
        kind: "event".into(),
        body: "{}".into(),
        origin: None,
    };
    Client::new(ep, &id)?.push(tenant, vec![row]).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_team_admin_invites_an_existing_user_who_joins_and_can_be_revoked() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let carol = enroll(&r, &server_code(data.path(), "carol/work"), "actor-c")
        .await
        .unwrap();
    let bob = enroll(&r, &server_code(data.path(), "bob/work"), "actor-b")
        .await
        .unwrap();
    let (code, why) = status(invite(&bob.dir, TEAM, "bob/work", 0).await.unwrap_err());
    assert_eq!((code, why.contains("not in this tenant")), (403, true));
    let inv = invite(&carol.dir, TEAM, "bob/work", 0).await.unwrap();
    assert_eq!((inv.user.as_str(), inv.tenant.as_str()), ("bob/work", TEAM));
    let stolen = enroll(&r, &inv.code, "actor-x").await;
    assert!(
        matches!(&stolen, Err(ClientError::Refused { status: 403, why, .. }) if why.contains("from that user's device")),
        "a team code never enrolls a new device as an existing user: {:?}",
        stolen.as_ref().err()
    );
    let (code, why) = status(join(&carol.dir, &inv.code).await.unwrap_err());
    assert_eq!((code, why.contains("another user")), (403, true));
    assert_eq!(tenants(&bob), [personal("bob/work")]);
    let said = mono_sync::cli::tenant(&mono_sync::cli::Command::TenantJoin {
        dir: bob.dir.clone(),
        code: inv.code.clone(),
    })
    .await
    .unwrap();
    assert_eq!(said, format!("joined {TEAM}"));
    assert_eq!(tenants(&bob), [personal("bob/work"), TEAM.to_owned()]);
    let (code, _) = status(join(&bob.dir, &inv.code).await.unwrap_err());
    assert_eq!(code, 403, "a code is spent once");
    push(&bob, TEAM, 1).await.unwrap();
    let listed = mono_sync::cli::tenant(&mono_sync::cli::Command::Members {
        dir: bob.dir.clone(),
        tenant: TEAM.into(),
    })
    .await
    .unwrap();
    let seen: mono_sync::proto::Members = serde_json::from_str(&listed).unwrap();
    assert_eq!(seen.kind, "team");
    let who: Vec<(&str, bool, usize)> = seen
        .members
        .iter()
        .map(|m| (m.user.as_str(), m.admin, m.devices.len()))
        .collect();
    assert_eq!(who, [("bob/work", false, 1), ("carol/work", true, 1)]);
    let (code, why) = status(
        revoke(&bob.dir, TEAM, Target::Device(carol.device.clone()))
            .await
            .unwrap_err(),
    );
    assert_eq!((code, why.contains("only an admin")), (403, true));
    let (code, _) = status(invite(&bob.dir, TEAM, "eve/work", 0).await.unwrap_err());
    assert_eq!(code, 403, "a member does not invite");
    let cut = revoke(&carol.dir, TEAM, Target::Device(bob.device.clone()))
        .await
        .unwrap();
    assert!(cut.changed);
    let after = members(&carol.dir, TEAM).await.unwrap();
    assert!(after.members[0].devices[0].banned);
    assert!(matches!(
        push(&bob, TEAM, 2).await,
        Err(ClientError::Refused { status: 403, .. })
    ));
    push(&bob, &personal("bob/work"), 3).await.unwrap();
    let (ep, id) = daemon::load(&bob.dir).unwrap();
    let q = Queue::open(&bob.dir).unwrap();
    daemon::tick(
        &Client::new(ep, &id).unwrap(),
        &q,
        &daemon::Options::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        tenants(&bob),
        [personal("bob/work")],
        "a tick refreshes tenants"
    );
    let (code, why) = status(
        revoke(&carol.dir, TEAM, Target::User("carol/work".into()))
            .await
            .unwrap_err(),
    );
    assert_eq!((code, why.contains("at least one admin")), (403, true));
    assert!(
        revoke(&carol.dir, TEAM, Target::User("bob/work".into()))
            .await
            .unwrap()
            .changed
    );
    let left = members(&carol.dir, TEAM).await.unwrap();
    assert_eq!(left.members.len(), 1);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_user_enrolls_with_a_team_code_and_a_user_adds_and_revokes_own_devices() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let carol = enroll(&r, &server_code(data.path(), "carol/work"), "actor-c")
        .await
        .unwrap();
    let inv = invite(&carol.dir, TEAM, "dave/work", 2).await.unwrap();
    let dave = enroll(&r, &inv.code, "actor-d").await.unwrap();
    assert_eq!(tenants(&dave), [personal("dave/work"), TEAM.to_owned()]);
    let (code, _) = status(
        invite(&carol.dir, TEAM, "dave/work", 169)
            .await
            .unwrap_err(),
    );
    assert_eq!(code, 400, "an invite lives at most a week");
    let mine = personal("dave/work");
    let (code, _) = status(invite(&dave.dir, &mine, "eve/work", 0).await.unwrap_err());
    assert_eq!(code, 403, "own tenant takes own devices only");
    let (code, _) = status(
        invite(&dave.dir, &personal("carol/work"), "dave/work", 0)
            .await
            .unwrap_err(),
    );
    assert_eq!(code, 403);
    let said = mono_sync::cli::tenant(&mono_sync::cli::Command::TenantInvite {
        dir: dave.dir.clone(),
        tenant: mine.clone(),
        user: "dave/work".into(),
        hours: 0,
    })
    .await
    .unwrap();
    let own = said.lines().next().unwrap().to_owned();
    assert!(said.contains("code for dave/work to join personal:dave/work"));
    let laptop = enroll(&r, &own, "actor-d2").await.unwrap();
    assert_eq!(tenants(&laptop), [personal("dave/work"), TEAM.to_owned()]);
    let listed = members(&dave.dir, &mine).await.unwrap();
    assert_eq!(
        (listed.kind.as_str(), listed.members[0].devices.len()),
        ("personal", 2)
    );
    let (code, _) = status(members(&carol.dir, &mine).await.unwrap_err());
    assert_eq!(code, 403, "nobody else lists my devices");
    let (code, _) = status(
        revoke(&dave.dir, &mine, Target::Device(carol.device.clone()))
            .await
            .unwrap_err(),
    );
    assert_eq!(code, 403, "not my device");
    let (code, _) = status(
        revoke(&dave.dir, &mine, Target::User("dave/work".into()))
            .await
            .unwrap_err(),
    );
    assert_eq!(code, 400);
    let revoke_laptop = mono_sync::cli::Command::TenantRevoke {
        dir: dave.dir.clone(),
        tenant: mine.clone(),
        target: Target::Device(laptop.device.clone()),
    };
    let said = mono_sync::cli::tenant(&revoke_laptop).await.unwrap();
    assert_eq!(said, "revoked in personal:dave/work");
    let again = mono_sync::cli::tenant(&revoke_laptop).await.unwrap();
    assert_eq!(again, "nothing to revoke in personal:dave/work");
    let (code, why) = status(members(&laptop.dir, &mine).await.unwrap_err());
    assert_eq!((code, why.contains("revoked")), (403, true));
    let fresh = tempfile::tempdir().unwrap();
    assert!(matches!(
        members(fresh.path(), &mine).await,
        Err(TenantError::NotJoined(_))
    ));
    r.stop().await;
}
