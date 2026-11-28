#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::collections::BTreeMap;
use std::path::Path;

use time::Duration;

use super::*;
use mono_sync::client::{self, Client, ClientError, Endpoint, Identity};
use mono_sync::proto::Row;
use mono_sync::proto::personal;

async fn up(dir: &Path) -> Running {
    start(Config {
        data: dir.to_owned(),
        listen: "127.0.0.1:0".parse().unwrap(),
        hosts: vec!["localhost".into(), "127.0.0.1".into()],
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

fn code(dir: &Path, user: &str, tenant: Option<&str>, hours: i64) -> String {
    let now = OffsetDateTime::now_utc();
    let c = crate::cli::new_code();
    State::open(dir, now)
        .unwrap()
        .directory()
        .invite(&c, user, tenant, now + Duration::hours(hours))
        .unwrap();
    c
}

async fn device(r: &Running, dir: &Path, user: &str, actor: &str) -> (Identity, Client) {
    let id = client::enroll(&ep(r), &code(dir, user, None, 1), (actor, "work"))
        .await
        .unwrap();
    let c = Client::new(ep(r), &id).unwrap();
    (id, c)
}

fn rows(actor: &str, clocks: std::ops::RangeInclusive<u64>) -> Vec<Row> {
    clocks
        .map(|clock| Row {
            actor: actor.into(),
            clock,
            kind: "event".into(),
            body: format!("{{\"n\":{clock}}}"),
            origin: None,
        })
        .collect()
}

fn refused(e: Result<impl std::fmt::Debug, ClientError>) -> (u16, String) {
    match e {
        Err(ClientError::Refused { status, why, .. }) => (status, why),
        other => panic!("not a refusal: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_enrolls_by_code_and_pushes_and_pulls_over_mutual_tls() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let (id, a) = device(&r, data.path(), "alice/work", "actor-a").await;
    assert_eq!(id.user, "alice/work");
    assert_eq!(id.tenants, [personal("alice/work")]);
    assert!(id.key_pem.contains("PRIVATE KEY") && id.cert_pem.contains("CERTIFICATE"));
    let me = a.whoami().await.unwrap();
    assert_eq!(
        (me.device.as_str(), me.user.as_str()),
        (id.device.as_str(), "alice/work")
    );
    let tenant = personal("alice/work");
    let first = a.push(&tenant, rows("actor-a", 1..=3)).await.unwrap();
    assert_eq!((first.stored, first.known), (3, 0));
    let again = a.push(&tenant, rows("actor-a", 2..=4)).await.unwrap();
    assert_eq!(
        (again.stored, again.known),
        (1, 2),
        "the same row twice changes nothing"
    );
    let all = a
        .pull(&Pull {
            tenant: tenant.clone(),
            ..Pull::default()
        })
        .await
        .unwrap();
    assert_eq!(
        all.rows.iter().map(|r| r.clock).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert!(!all.more);
    let after = BTreeMap::from([("actor-a".to_owned(), 2)]);
    let later = a
        .pull(&Pull {
            tenant: tenant.clone(),
            after,
            limit: Some(1),
        })
        .await
        .unwrap();
    assert_eq!(later.rows.iter().map(|r| r.clock).collect::<Vec<_>>(), [3]);
    assert!(later.more);
    let (_, b) = device(&r, data.path(), "alice/work", "actor-b").await;
    b.push(&tenant, rows("actor-b", 1..=1)).await.unwrap();
    let seen = BTreeMap::from([("actor-a".to_owned(), 4)]);
    let news = a
        .pull(&Pull {
            tenant,
            after: seen,
            limit: None,
        })
        .await
        .unwrap();
    assert_eq!(news.rows.len(), 1);
    assert_eq!(news.rows[0].actor, "actor-b", "the other device's row");
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_join_code_is_one_time_and_expires_and_a_bad_request_spends_nothing() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let c = code(data.path(), "alice/work", None, 1);
    let (status, why) = refused(call_enroll(&r, &c, "not a certificate request").await);
    assert_eq!(status, 400, "{why}");
    client::enroll(&ep(&r), &c, ("actor-a", "work"))
        .await
        .unwrap();
    let (status, why) = refused(client::enroll(&ep(&r), &c, ("actor-b", "work")).await);
    assert_eq!(
        (status, why.as_str()),
        (403, "the join code was used already")
    );
    let old = code(data.path(), "alice/work", None, -1);
    let (_, why) = refused(client::enroll(&ep(&r), &old, ("actor-c", "work")).await);
    assert_eq!(why, "the join code expired");
    let (_, why) = refused(client::enroll(&ep(&r), "guess", ("actor-d", "work")).await);
    assert_eq!(why, "the join code is not known");
    r.stop().await;
}

async fn call_enroll(
    r: &Running,
    code: &str,
    csr: &str,
) -> Result<mono_sync::proto::Enrolled, ClientError> {
    use http_body_util::BodyExt as _;
    let ask = mono_sync::proto::Enroll {
        code: code.into(),
        actor: "x".into(),
        csr_pem: csr.into(),
        profile: "work".into(),
    };
    let config = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates({
            let mut roots = RootCertStore::empty();
            roots.add(pki::certs(&r.ca_pem).unwrap().remove(0)).unwrap();
            roots
        })
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(r.addr).await?;
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await?;
    let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await?;
    tokio::spawn(conn);
    let req = Request::post(proto::ENROLL)
        .header(hyper::header::HOST, "localhost")
        .body(Full::new(Bytes::from(serde_json::to_vec(&ask).unwrap())))
        .unwrap();
    let resp = send.send_request(req).await?;
    let status = resp.status().as_u16();
    let got = resp.into_body().collect().await?.to_bytes();
    if status == 200 {
        return Ok(serde_json::from_slice(&got).unwrap());
    }
    let why: Refusal = serde_json::from_slice(&got).unwrap();
    Err(ClientError::Refused {
        status,
        why: why.error,
        reason: why.reason,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_certificate_or_with_a_revoked_one_nothing_is_read_or_written() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let (id, a) = device(&r, data.path(), "alice/work", "actor-a").await;
    let tenant = personal("alice/work");
    let nobody = Client::anonymous(ep(&r)).unwrap();
    let (status, _) = refused(nobody.push(&tenant, rows("actor-a", 1..=1)).await);
    assert_eq!(status, 401);
    let (status, _) = refused(
        nobody
            .pull(&Pull {
                tenant: tenant.clone(),
                ..Pull::default()
            })
            .await,
    );
    assert_eq!(status, 401);
    a.push(&tenant, rows("actor-a", 1..=1)).await.unwrap();
    let now = OffsetDateTime::now_utc();
    assert!(
        State::open(data.path(), now)
            .unwrap()
            .directory()
            .revoke(&id.device, now)
            .unwrap()
    );
    let (status, why) = refused(
        a.pull(&Pull {
            tenant,
            ..Pull::default()
        })
        .await,
    );
    assert_eq!((status, why.as_str()), (403, "the device is revoked"));
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_certificate_from_another_authority_fails_the_handshake() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let now = OffsetDateTime::now_utc();
    let stranger = Ca::generate("stranger", now).unwrap();
    let request = pki::device_request().unwrap();
    let forged = Identity {
        device: "forged".into(),
        user: "alice/work".into(),
        actor: "actor-x".into(),
        key_pem: request.key_pem,
        cert_pem: stranger
            .sign_device(&request.csr_pem, "forged", now)
            .unwrap(),
        tenants: vec![],
    };
    let c = Client::new(ep(&r), &forged).unwrap();
    let got = c.whoami().await;
    assert!(
        !matches!(got, Ok(_) | Err(ClientError::Refused { .. })),
        "{got:?}"
    );
    let wrong_server = Endpoint {
        ca_pem: stranger.pem().to_owned(),
        ..ep(&r)
    };
    let got = Client::anonymous(wrong_server).unwrap().whoami().await;
    assert!(matches!(got, Err(ClientError::Io(_))), "{got:?}");
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tenants_are_kept_apart_and_a_team_is_joined_by_invite() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let (_, alice) = device(&r, data.path(), "alice/work", "actor-a").await;
    let (_, bob) = device(&r, data.path(), "bob/work", "actor-b").await;
    alice
        .push(&personal("alice/work"), rows("actor-a", 1..=2))
        .await
        .unwrap();
    let (status, _) = refused(
        bob.pull(&Pull {
            tenant: personal("alice/work"),
            ..Pull::default()
        })
        .await,
    );
    assert_eq!(status, 403);
    let (status, why) = refused(
        bob.push(&personal("bob/work"), rows("actor-a", 9..=9))
            .await,
    );
    assert_eq!(
        (status, why.as_str()),
        (403, "a device pushes only its own actor's rows")
    );
    let now = OffsetDateTime::now_utc();
    State::open(data.path(), now)
        .unwrap()
        .directory()
        .create_team("team:acme", "Acme", "alice/work")
        .unwrap();
    let joined = client::enroll(
        &ep(&r),
        &code(data.path(), "bob/work", Some("team:acme"), 1),
        ("actor-c", "work"),
    )
    .await
    .unwrap();
    assert_eq!(
        joined.tenants,
        [personal("bob/work"), "team:acme".to_owned()]
    );
    let bob2 = Client::new(ep(&r), &joined).unwrap();
    bob2.push("team:acme", rows("actor-c", 1..=1))
        .await
        .unwrap();
    let seen = alice
        .pull(&Pull {
            tenant: "team:acme".into(),
            ..Pull::default()
        })
        .await
        .unwrap();
    assert_eq!(seen.rows.len(), 1);
    let mine = alice
        .pull(&Pull {
            tenant: personal("alice/work"),
            ..Pull::default()
        })
        .await
        .unwrap();
    assert!(
        mine.rows.iter().all(|r| r.actor == "actor-a"),
        "the team row stays in the team"
    );
    let (status, _) = refused(bob.push("team:other", rows("actor-b", 1..=1)).await);
    assert_eq!(status, 403);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_server_keeps_its_authority_and_its_devices() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let ca = r.ca_pem.clone();
    let (id, a) = device(&r, data.path(), "alice/work", "actor-a").await;
    a.push(&personal("alice/work"), rows("actor-a", 1..=2))
        .await
        .unwrap();
    r.stop().await;
    let again = up(data.path()).await;
    assert_eq!(again.ca_pem, ca);
    let a = Client::new(ep(&again), &id).unwrap();
    let all = a
        .pull(&Pull {
            tenant: personal("alice/work"),
            ..Pull::default()
        })
        .await
        .unwrap();
    assert_eq!(all.rows.len(), 2);
    again.stop().await;
}

async fn handshake_from(source: &str, r: &Running) -> std::io::Result<()> {
    let sock = tokio::net::TcpSocket::new_v4()?;
    sock.bind(format!("{source}:0").parse().unwrap())?;
    let tcp = sock.connect(r.addr).await?;
    let config = std::sync::Arc::new(client::anonymous(&ep(r)).unwrap());
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    tokio_rustls::TlsConnector::from(config)
        .connect(name, tcp)
        .await
        .map(drop)
}

#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(target_os = "macos", ignore = "lo0 has no 127.0.0.2")]
async fn an_address_outside_the_allow_list_is_closed_before_the_handshake() {
    let data = tempfile::tempdir().unwrap();
    let r = up(data.path()).await;
    let now = OffsetDateTime::now_utc();
    handshake_from("127.0.0.1", &r).await.unwrap();
    handshake_from("127.0.0.2", &r).await.unwrap();
    let s = State::open(data.path(), now).unwrap();
    let only = crate::allow::Net::parse("127.0.0.1/32").unwrap();
    assert!(s.directory().allow_add(&only, now).unwrap());
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    handshake_from("127.0.0.1", &r).await.unwrap();
    let refused = handshake_from("127.0.0.2", &r).await;
    assert!(refused.is_err(), "closed without a TLS answer");
    assert!(s.directory().allow_remove(&only).unwrap());
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    handshake_from("127.0.0.2", &r).await.unwrap();
    r.stop().await;
}

async fn start_with_ca(data: &Path, ca_hosts: &[&str], hosts: &[&str]) -> Running {
    let now = OffsetDateTime::now_utc();
    if !ca_hosts.is_empty() {
        let own: Vec<String> = ca_hosts.iter().map(|h| (*h).to_owned()).collect();
        crate::ca::Ca::open_or_create_for(data, ("Monochrome sync CA", &own), now).unwrap();
    }
    start(Config {
        data: data.to_owned(),
        listen: "127.0.0.1:0".parse().unwrap(),
        hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
    })
    .await
    .unwrap()
}

async fn handshake_named(r: &Running, name: &str) -> std::io::Result<()> {
    let tcp = tokio::net::TcpStream::connect(r.addr).await?;
    let config = std::sync::Arc::new(client::anonymous(&ep(r)).unwrap());
    let server = rustls::pki_types::ServerName::try_from(name.to_owned()).unwrap();
    tokio_rustls::TlsConnector::from(config)
        .connect(server, tcp)
        .await
        .map(drop)
}

#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
#[tokio::test(flavor = "multi_thread")]
async fn a_new_ca_is_limited_to_the_servers_hosts_and_a_name_outside_fails_the_client_check() {
    let own = tempfile::tempdir().unwrap();
    let r = start_with_ca(own.path(), &[], &["localhost", "127.0.0.1"]).await;
    let info = mono_sync::cert::inspect(&r.ca_pem, OffsetDateTime::now_utc());
    assert!(info.constrained && info.usable(), "{:?}", info.problems);
    assert_eq!(info.permitted_dns, ["localhost"]);
    assert_eq!(info.permitted_ips, ["127.0.0.1/32"]);
    handshake_named(&r, "localhost").await.unwrap();
    handshake_named(&r, "127.0.0.1").await.unwrap();
    r.stop().await;
    let other = tempfile::tempdir().unwrap();
    let r = start_with_ca(
        other.path(),
        &["sync.home.lan", "10.0.0.5"],
        &["localhost", "127.0.0.1"],
    )
    .await;
    let by_name = handshake_named(&r, "localhost")
        .await
        .unwrap_err()
        .to_string();
    assert!(by_name.contains("NameConstraintViolation"), "{by_name}");
    let by_ip = handshake_named(&r, "127.0.0.1")
        .await
        .unwrap_err()
        .to_string();
    assert!(by_ip.contains("NameConstraintViolation"), "{by_ip}");
    r.stop().await;
}
