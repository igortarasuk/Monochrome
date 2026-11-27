#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt as _, Full};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::{Request, Response, StatusCode};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo};
use mono_core::redact::{Action, Match, Rule, builtin_rules};
use zeroize::Zeroizing;

use super::record::tests::gzip;
use super::rewrite::tests::fixture;
use super::*;
use crate::audit::{Filters, Kind};

const SECRET: &str = "acme-token-s3cr3t";

#[derive(Clone, Debug, Default)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

#[derive(Clone)]
struct Answer {
    headers: Vec<(&'static str, &'static str)>,
    chunks: Vec<Vec<u8>>,
    hang: bool,
}

type Body = http_body_util::combinators::BoxBody<Bytes, std::io::Error>;

struct Chunks(std::collections::VecDeque<Vec<u8>>);

impl hyper::body::Body for Chunks {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        std::task::Poll::Ready(self.0.pop_front().map(|c| Ok(Frame::data(Bytes::from(c)))))
    }
}

async fn upstream(answer: Answer) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let url = format!(
        "http://{}",
        listener.local_addr().unwrap_or_else(|e| panic!("{e}"))
    );
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            let (log, answer) = (log.clone(), answer.clone());
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                    let (log, answer) = (log.clone(), answer.clone());
                    async move {
                        let (parts, body) = req.into_parts();
                        let body = body
                            .collect()
                            .await
                            .map(http_body_util::Collected::to_bytes)
                            .unwrap_or_default();
                        log.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push(Seen {
                                method: parts.method.to_string(),
                                path: parts.uri.to_string(),
                                headers: parts
                                    .headers
                                    .iter()
                                    .map(|(k, v)| {
                                        (
                                            k.to_string(),
                                            String::from_utf8_lossy(v.as_bytes()).into_owned(),
                                        )
                                    })
                                    .collect(),
                                body: body.to_vec(),
                            });
                        if answer.hang {
                            tokio::time::sleep(Duration::from_secs(3600)).await;
                        }
                        let mut r =
                            Response::new(Chunks(answer.chunks.into_iter().collect()).boxed());
                        for (k, v) in answer.headers {
                            r.headers_mut()
                                .insert(k, hyper::header::HeaderValue::from_static(v));
                        }
                        Ok::<Response<Body>, std::convert::Infallible>(r)
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(sock), svc)
                    .await;
            });
        }
    });
    (url, seen)
}

fn sse_answer(body: &[u8], gzipped: bool) -> Answer {
    let bytes = if gzipped { gzip(body) } else { body.to_vec() };
    let mut headers = vec![
        ("content-type", "text/event-stream"),
        ("request-id", "req_acme1"),
    ];
    if gzipped {
        headers.push(("content-encoding", "gzip"));
    }
    Answer {
        headers,
        chunks: bytes.chunks(97).map(<[u8]>::to_vec).collect(),
        hang: false,
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    archive: Arc<AuditStore>,
    db: std::path::PathBuf,
    running: Running,
    seen: Arc<Mutex<Vec<Seen>>>,
}

async fn rig(answer: Answer, rules: Vec<Rule>, timeouts: Timeouts) -> Rig {
    let (url, seen) = upstream(answer).await;
    rig_to(url, seen, &rules, timeouts)
}

fn rig_to(url: String, seen: Arc<Mutex<Vec<Seen>>>, rules: &[Rule], timeouts: Timeouts) -> Rig {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let db = dir.path().join("audit.db");
    let archive = Arc::new(AuditStore::open(&db, None).unwrap_or_else(|e| panic!("{e}")));
    let resolve: Arc<Resolve> = Arc::new(|_: &Path| Err("unused".into()));
    let hub = Hub::new(
        tokio::runtime::Handle::current(),
        Some(archive.clone()),
        resolve,
    )
    .with_timeouts(timeouts);
    let values = [("acme".to_owned(), Zeroizing::new(SECRET.to_owned()))];
    let compiled = Rules::compile(rules, &values).unwrap_or_else(|e| panic!("{e}"));
    let running = hub
        .start(Setup {
            session: "s-1".into(),
            repo: Some("r-1".into()),
            upstream: url,
            rules: Arc::new(Mutex::new(Arc::new(compiled))),
        })
        .unwrap_or_else(|e| panic!("{e}"));
    Rig {
        _dir: dir,
        archive,
        db,
        running,
        seen,
    }
}

async fn send(
    rig: &Rig,
    method: &str,
    path: &str,
    body: Vec<u8>,
) -> (StatusCode, Vec<(String, String)>, Vec<u8>) {
    let client: Client<HttpConnector, Full<Bytes>> =
        Client::builder(TokioExecutor::new()).build(HttpConnector::new());
    let req = Request::builder()
        .method(method)
        .uri(format!("{}{path}", rig.running.base_url()))
        .header("authorization", "Bearer acme-oauth-token-1")
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body)))
        .unwrap_or_else(|e| panic!("{e}"));
    let resp = client.request(req).await.unwrap_or_else(|e| panic!("{e}"));
    let status = resp.status();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect();
    let body = resp
        .into_body()
        .collect()
        .await
        .map(|c| c.to_bytes().to_vec())
        .unwrap_or_default();
    (status, headers, body)
}

async fn settled(rig: &Rig, kind: Kind) -> Vec<crate::audit::Hit> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let archive = rig.archive.clone();
        let filters = Filters {
            kind: Some(kind.as_str().into()),
            limit: Some(200),
            ..Filters::default()
        };
        let hits = tokio::task::spawn_blocking(move || {
            archive.flush().unwrap_or_else(|e| panic!("{e}"));
            archive.search("", &filters).unwrap_or_default()
        })
        .await
        .unwrap_or_default();
        if !hits.is_empty() || Instant::now() > deadline {
            return hits;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn quick() -> Timeouts {
    Timeouts {
        connect: Duration::from_millis(500),
        idle: Duration::from_millis(500),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_captured_stream_comes_back_byte_for_byte_and_is_archived() {
    let sse = fixture("sse-tools.bin");
    for gzipped in [false, true] {
        let answer = sse_answer(&sse, gzipped);
        let wire: Vec<u8> = answer.chunks.concat();
        let r = rig(answer, builtin_rules(), Timeouts::default()).await;
        let body = fixture("messages-first.json");
        let (status, headers, got) = send(&r, "POST", "/v1/messages?beta=true", body.clone()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(got, wire, "gzipped {gzipped}");
        assert!(
            headers
                .iter()
                .any(|(k, v)| k == "request-id" && v == "req_acme1")
        );
        let seen = r
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            (seen[0].method.as_str(), seen[0].path.as_str()),
            ("POST", "/v1/messages?beta=true")
        );
        assert_eq!(seen[0].body, body);
        assert!(
            seen[0]
                .headers
                .contains(&("authorization".into(), "Bearer acme-oauth-token-1".into()))
        );
        let responses = settled(&r, Kind::Response).await;
        assert_eq!(responses.len(), 1);
        assert_eq!(responses[0].outcome, "status:200");
        let requests = settled(&r, Kind::Request).await;
        assert_eq!(responses[0].parent, Some(requests[0].id));
        let ex = r
            .archive
            .exchange(responses[0].id)
            .unwrap_or_default()
            .unwrap_or_else(|| panic!("no exchange"));
        assert_eq!(ex.request.hit.id, requests[0].id);
        let stored = ex.request.payload.unwrap_or_default();
        assert!(!stored.contains("acme-oauth-token-1") && stored.contains("authorization"));
        let t = r.archive.traffic("s-1").unwrap_or_default();
        assert_eq!(
            (t.requests, t.bytes_out),
            (1, u64::try_from(body.len()).unwrap_or(0))
        );
        assert_eq!(t.bytes_in, u64::try_from(wire.len()).unwrap_or(0));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_planted_secret_never_reaches_the_upstream_or_the_archive() {
    let r = rig(
        sse_answer(&fixture("sse-text.bin"), false),
        builtin_rules(),
        Timeouts::default(),
    )
    .await;
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let planted = text.replacen("hello from acme", &format!("hello from {SECRET}"), 1);
    let (status, _, _) = send(&r, "POST", "/v1/messages", planted.into_bytes()).await;
    assert_eq!(status, StatusCode::OK);
    let seen = r
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let sent = String::from_utf8(seen[0].body.clone()).unwrap_or_default();
    assert!(!sent.contains(SECRET) && sent.contains("hello from ********"));
    assert_eq!(
        seen[0]
            .headers
            .iter()
            .find(|(k, _)| k == "content-length")
            .map(|h| h.1.clone()),
        Some(sent.len().to_string())
    );
    let redactions = settled(&r, Kind::Redaction).await;
    assert_eq!(redactions.len(), 1);
    assert_eq!(redactions[0].policy_rule.as_deref(), Some("vault"));
    assert_eq!(redactions[0].outcome, "masked");
    settled(&r, Kind::Response).await;
    assert!(r.archive.close());
    let mut raw = Vec::new();
    for ext in ["", "-wal"] {
        raw.extend(std::fs::read(format!("{}{ext}", r.db.display())).unwrap_or_default());
    }
    assert!(!String::from_utf8_lossy(&raw).contains(SECRET));
    let conn = rusqlite::Connection::open(&r.db).unwrap_or_else(|e| panic!("{e}"));
    let mut stmt = conn
        .prepare("SELECT bytes FROM audit_payload")
        .unwrap_or_else(|e| panic!("{e}"));
    let payloads: Vec<Vec<u8>> = stmt
        .query_map([], |row| row.get(0))
        .unwrap_or_else(|e| panic!("{e}"))
        .filter_map(Result::ok)
        .collect();
    assert!(payloads.len() >= 3);
    for p in payloads {
        let plain = zstd::stream::decode_all(&p[..]).unwrap_or_default();
        assert!(!String::from_utf8_lossy(&plain).contains(SECRET));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deny_rule_answers_400_and_the_upstream_sees_nothing() {
    let mut deny = Rule::new("no-acme", Match::Literal(SECRET.into()));
    deny.action = Action::Deny;
    let mut rules = builtin_rules();
    rules.insert(0, deny);
    let r = rig(sse_answer(b"", false), rules, Timeouts::default()).await;
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let planted = text.replacen("\"echo hello\"", &format!("\"echo {SECRET}\""), 1);
    let (status, _, body) = send(&r, "POST", "/v1/messages", planted.into_bytes()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    assert_eq!(v["error"]["type"], "invalid_request_error");
    let msg = v["error"]["message"].as_str().unwrap_or_default();
    assert!(
        msg.contains("no-acme") && msg.contains("****") && !msg.contains(SECRET),
        "{msg}"
    );
    assert!(
        r.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
    let requests = settled(&r, Kind::Request).await;
    assert_eq!(requests[0].outcome, "denied");
    let red = settled(&r, Kind::Redaction).await;
    assert_eq!(red[0].outcome, "denied");
    assert_eq!(red[0].policy_rule.as_deref(), Some("no-acme"));
    assert_eq!(r.archive.traffic("s-1").unwrap_or_default().denials, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upstream_that_is_down_or_silent_is_a_502_within_the_timeout() {
    let (_held, url) = dead_upstream();
    let down = rig_to(url, Arc::default(), &builtin_rules(), quick());
    let started = Instant::now();
    let (status, _, body) = send(
        &down,
        "POST",
        "/v1/messages",
        fixture("messages-first.json"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(String::from_utf8_lossy(&body).contains("cannot connect"));
    assert!(started.elapsed() < Duration::from_secs(3));
    let rows = settled(&down, Kind::Response).await;
    assert_eq!(rows[0].outcome, "error");
    let silent = Answer {
        headers: Vec::new(),
        chunks: Vec::new(),
        hang: true,
    };
    let hung = rig(silent, builtin_rules(), quick()).await;
    let started = Instant::now();
    let (status, _, _) = send(&hung, "GET", "/v1/models", Vec::new()).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test(flavor = "multi_thread")]
async fn four_mebibytes_go_through_in_time_and_unchanged() {
    let r = rig(
        sse_answer(&fixture("sse-text.bin"), false),
        builtin_rules(),
        Timeouts::default(),
    )
    .await;
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let big = "lorem ipsum dolor sit amet ".repeat(4 * 1024 * 1024 / 27);
    let body = text.replacen("hello from acme", &big, 1).into_bytes();
    assert!(body.len() > 4 * 1024 * 1024);
    let started = Instant::now();
    let (status, _, _) = send(&r, "POST", "/v1/messages", body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    let seen = r
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(seen[0].body, body);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_request_stores_only_its_new_messages() {
    let r = rig(
        sse_answer(&fixture("sse-text.bin"), false),
        builtin_rules(),
        Timeouts::default(),
    )
    .await;
    let first = fixture("messages-first.json");
    let second = fixture("messages-tools.json");
    send(&r, "POST", "/v1/messages", first).await;
    settled(&r, Kind::Response).await;
    send(&r, "POST", "/v1/messages", second).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut rows = Vec::new();
    while rows.len() < 2 && Instant::now() < deadline {
        rows = settled(&r, Kind::Request).await;
    }
    let newest = r
        .archive
        .detail(rows[0].id)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("no row"));
    let v: serde_json::Value =
        serde_json::from_str(&newest.payload.unwrap_or_default()).unwrap_or_default();
    assert_eq!(v["omitted"]["messages"], 1, "{}", v["omitted"]);
    assert_eq!(v["omitted"]["previous"], rows[1].id);
    let body: serde_json::Value =
        serde_json::from_str(v["body"].as_str().unwrap_or_default()).unwrap_or_default();
    assert_eq!(body["messages"].as_array().map(Vec::len), Some(4));
}

#[tokio::test(flavor = "multi_thread")]
async fn other_paths_pass_as_bytes_and_a_dropped_proxy_stops_listening() {
    let answer = Answer {
        headers: vec![("content-type", "application/json")],
        chunks: vec![br#"{"data":[]}"#.to_vec()],
        hang: false,
    };
    let r = rig(answer, builtin_rules(), Timeouts::default()).await;
    let body = format!("{{\"x\":\"{SECRET}\"}}").into_bytes();
    let (status, _, got) = send(&r, "POST", "/v1/files", body.clone()).await;
    assert_eq!(
        (status, got.as_slice()),
        (StatusCode::OK, &br#"{"data":[]}"#[..])
    );
    let seen = r
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(seen[0].body, body);
    let url = r.running.base_url();
    let Rig { running, .. } = r;
    let addr: std::net::SocketAddr = url
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .parse()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(super::listener_alive(addr), Some(true));
    drop(running);
    assert!(stopped(addr).await, "the dropped proxy stops listening");
}

fn dead_upstream() -> (tokio::net::TcpSocket, String) {
    let socket = tokio::net::TcpSocket::new_v4().unwrap_or_else(|e| panic!("{e}"));
    socket
        .bind(([127, 0, 0, 1], 0).into())
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = socket.local_addr().unwrap_or_else(|e| panic!("{e}"));
    (socket, format!("http://{addr}"))
}

async fn stopped(addr: std::net::SocketAddr) -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    while super::listener_alive(addr) == Some(true) && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    super::listener_alive(addr) == Some(false)
}

#[test]
fn hub_settings_and_values_go_through_their_sources() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap_or_else(|e| panic!("{e}"));
    let resolve: Arc<Resolve> = Arc::new(|p: &Path| {
        Ok((
            Some(p.display().to_string()),
            mono_core::settings::SessionAudit {
                proxy: true,
                upstream: "https://api.example.com".into(),
                rules: builtin_rules(),
                sensitive_files: mono_core::redact::SENSITIVE_FILES
                    .iter()
                    .map(|g| (*g).to_owned())
                    .collect(),
                env: Ok(mono_core::settings::EnvLoad::default()),
                default_branch: None,
                allow_bypass: false,
            },
        ))
    });
    let hub = Hub::new(rt.handle().clone(), None, resolve)
        .with_vault(crate::broker::VaultSlot::default());
    let (repo, audit) = hub
        .settings(Path::new("/srv/acme"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(repo.as_deref(), Some("/srv/acme"));
    assert!(audit.proxy);
    assert_eq!(hub.values().0.len(), 0);
    assert_eq!(hub.values().1.as_deref(), Some(VAULT_CLOSED));
    assert!(format!("{hub:?}").starts_with("Hub"));
    let bad = Setup {
        session: "s".into(),
        repo: None,
        upstream: "not a url".into(),
        rules: Arc::new(Mutex::new(Arc::new(
            Rules::compile(&[], &[]).unwrap_or_else(|e| panic!("{e}")),
        ))),
    };
    assert!(hub.start(bad).is_err());
}

#[test]
fn an_open_vault_that_cannot_be_read_is_reported_closed() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap_or_else(|e| panic!("{e}"));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let db = dir.path().join("m.db");
    let vault = Arc::new(crate::vault::Vault::open(&db, &crate::vault::mock()).unwrap());
    let approval = mono_core::domain::SecretApproval::Allow;
    vault
        .set("ACME_KEY", "fake-value-1", Vec::new(), approval)
        .unwrap();
    let slot = crate::broker::VaultSlot::default();
    slot.set(vault)
        .unwrap_or_else(|_| panic!("the slot was empty"));
    let resolve: Arc<Resolve> = Arc::new(|_: &Path| Err("unused".into()));
    let hub = Hub::new(rt.handle().clone(), None, resolve).with_vault(slot);
    let (names, notice) = hub.values();
    assert_eq!(names.len(), 1, "an intact vault reads");
    assert!(notice.is_none());
    let other = rusqlite::Connection::open(&db).unwrap();
    other.execute_batch("DROP TABLE vault_audit").unwrap();
    let (names, notice) = hub.values();
    assert!(names.is_empty(), "nothing is read once the audit fails");
    assert_eq!(notice.as_deref(), Some(VAULT_CLOSED));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_body_above_the_cap_is_refused_with_a_row() {
    let r = rig(sse_answer(b"", false), builtin_rules(), Timeouts::default()).await;
    let (status, _, body) = send(&r, "POST", "/v1/messages", vec![b' '; BODY_MAX + 1]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(String::from_utf8_lossy(&body).contains("request_too_large"));
    assert!(
        r.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
    let rows = settled(&r, Kind::Request).await;
    assert_eq!(
        (rows[0].outcome.as_str(), rows[0].policy_rule.as_deref()),
        ("denied", Some("body-limit"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lone_surrogate_body_never_carries_a_secret_upstream_or_into_the_store() {
    let r = rig(
        sse_answer(&fixture("sse-text.bin"), false),
        builtin_rules(),
        Timeouts::default(),
    )
    .await;
    let bs = char::from(92);
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let planted = text.replacen("hello from acme", &format!("cut {bs}ud83d {SECRET}"), 1);
    assert!(serde_json::from_str::<serde_json::Value>(&planted).is_err());
    let (status, _, _) = send(&r, "POST", "/v1/messages", planted.into_bytes()).await;
    assert_eq!(status, StatusCode::OK);
    let seen = r
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let sent = String::from_utf8_lossy(&seen[0].body).into_owned();
    assert!(!sent.contains(SECRET) && sent.contains(&format!("{bs}ud83d")));
    settled(&r, Kind::Response).await;
    let archive = r.archive.clone();
    let rows = tokio::task::spawn_blocking(move || {
        archive.flush().unwrap_or_default();
        archive
            .search(
                "",
                &Filters {
                    limit: Some(200),
                    ..Filters::default()
                },
            )
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    for row in rows {
        let d = r
            .archive
            .detail(row.id)
            .unwrap_or_default()
            .unwrap_or_else(|| panic!("row"));
        assert!(!d.payload.unwrap_or_default().contains(SECRET));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_body_is_refused_and_never_forwarded_or_stored() {
    let r = rig(sse_answer(b"", false), builtin_rules(), Timeouts::default()).await;
    let body = format!("{{\"messages\":[{{\"content\":\"{SECRET}\"").into_bytes();
    let (status, _, got) = send(&r, "POST", "/v1/messages", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&got).contains("could not read"));
    assert!(
        r.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
    let rows = settled(&r, Kind::Request).await;
    assert_eq!(
        (rows[0].outcome.as_str(), rows[0].policy_rule.as_deref()),
        ("denied", Some("unparsed"))
    );
    let d = r
        .archive
        .detail(rows[0].id)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("row"));
    assert!(!d.payload.unwrap_or_default().contains(SECRET));
}

#[tokio::test(flavor = "multi_thread")]
async fn count_tokens_is_masked_and_a_request_without_the_prefix_is_turned_away() {
    let answer = Answer {
        headers: vec![("content-type", "application/json")],
        chunks: vec![br#"{"input_tokens":3}"#.to_vec()],
        hang: false,
    };
    let r = rig(answer, builtin_rules(), Timeouts::default()).await;
    let body =
        format!("{{\"messages\":[{{\"role\":\"user\",\"content\":\"{SECRET}\"}}]}}").into_bytes();
    let (status, _, _) = send(&r, "POST", "/v1/messages/count_tokens?beta=true", body).await;
    assert_eq!(status, StatusCode::OK);
    let seen = r
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(seen[0].path, "/v1/messages/count_tokens?beta=true");
    assert!(!String::from_utf8_lossy(&seen[0].body).contains(SECRET));
    assert_eq!(settled(&r, Kind::Redaction).await.len(), 1);
    let client: Client<HttpConnector, Full<Bytes>> =
        Client::builder(TokioExecutor::new()).build(HttpConnector::new());
    let root = r.running.base_url();
    let bare = root
        .rsplit_once('/')
        .map_or(root.as_str(), |(a, _)| a)
        .to_owned();
    let req = Request::builder()
        .method("POST")
        .uri(format!("{bare}/v1/messages"))
        .body(Full::new(Bytes::from_static(b"{}")))
        .unwrap_or_else(|e| panic!("{e}"));
    let resp = client.request(req).await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        r.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );
    assert_eq!(
        settled(&r, Kind::Request).await.len(),
        1,
        "no row for a stranger"
    );
    assert_eq!(
        r.running
            .requests()
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
}

#[test]
fn a_plain_upstream_must_be_this_machine() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap_or_else(|e| panic!("{e}"));
    let resolve: Arc<Resolve> = Arc::new(|_: &Path| Err("unused".into()));
    let hub = Hub::new(rt.handle().clone(), None, resolve);
    let setup = |upstream: &str| Setup {
        session: "s".into(),
        repo: None,
        upstream: upstream.into(),
        rules: Arc::new(Mutex::new(Arc::new(
            Rules::compile(&[], &[]).unwrap_or_else(|e| panic!("{e}")),
        ))),
    };
    let err = hub
        .start(setup("http://api.example.com"))
        .err()
        .unwrap_or_default();
    assert!(err.contains("plain http"), "{err}");
    assert!(hub.start(setup("http://127.0.0.1:9")).is_ok());
    assert!(hub.start(setup("https://api.example.com")).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thinking_block_goes_upstream_unchanged_and_is_counted_on_the_row() {
    let r = rig(
        sse_answer(&fixture("sse-text.bin"), false),
        builtin_rules(),
        Timeouts::default(),
    )
    .await;
    let thinking =
        format!(r#"{{"type":"thinking","thinking":"I saw {SECRET}","signature":"sig1"}},"#);
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let anchor = r#""content":[{"type":"text","text":"Running"#;
    assert!(text.contains(anchor));
    let planted = text.replacen(
        anchor,
        &format!("\"content\":[{thinking}{{\"type\":\"text\",\"text\":\"Running"),
        1,
    );
    let (status, _, _) = send(&r, "POST", "/v1/messages", planted.clone().into_bytes()).await;
    assert_eq!(status, StatusCode::OK);
    let seen = r
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(seen[0].body, planted.into_bytes(), "byte for byte");
    let rows = settled(&r, Kind::Request).await;
    let d = r
        .archive
        .detail(rows[0].id)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("row"));
    let payload = d.payload.unwrap_or_default();
    assert!(!payload.contains(SECRET));
    let v: serde_json::Value = serde_json::from_str(&payload).unwrap_or_default();
    assert_eq!(v["thinking_unmasked"], 1);
    assert!(
        v["body"]
            .as_str()
            .unwrap_or_default()
            .contains("I saw ****")
    );
}

async fn stored_payloads(rig: &Rig) -> Vec<String> {
    let archive = rig.archive.clone();
    let rows = tokio::task::spawn_blocking(move || {
        archive.flush().unwrap_or_default();
        archive
            .search(
                "",
                &Filters {
                    limit: Some(200),
                    ..Filters::default()
                },
            )
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    rows.into_iter()
        .filter_map(|row| rig.archive.detail(row.id).ok().flatten())
        .filter_map(|d| d.payload)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_printed_env_file_reaches_the_upstream_and_the_archive_only_masked() {
    let r = rig(
        sse_answer(&fixture("sse-text.bin"), false),
        builtin_rules(),
        Timeouts::default(),
    )
    .await;
    let env = "DB_PASSWORD=hunter\nAPI_TOKEN=abcdefghij\nSMTP_PASS=letmein\n\
               SECRET_KEY=topsecretvalue\nPRIVATE_KEY_PATH=/srv/acme/key.pem\n";
    let armour = |end: &str| format!("-----{end} OPENSSH PRIVATE KEY-----");
    let read = format!(
        "1\tDATABASE_URL=postgres://app:qwertyuiop@db.example.com/widget\n\
         2\t> Authorization: Bearer zyxwvutsrq\n3\t{}\n4\tbm90LWEtcmVhbC1rZXktYm9keQ\n5\t{}\n",
        armour("BEGIN"),
        armour("END")
    );
    let json = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap_or_default();
    let planted = text
        .replacen(
            r#""content":"hello""#,
            &format!(r#""content":{}"#, json(env)),
            1,
        )
        .replacen(
            r#""content":"1\thello from acme\n2\t""#,
            &format!(r#""content":{}"#, json(&read)),
            1,
        );
    assert!(planted.contains("letmein") && planted.contains("zyxwvutsrq"));
    let (status, _, _) = send(&r, "POST", "/v1/messages", planted.into_bytes()).await;
    assert_eq!(status, StatusCode::OK);
    let seen = r
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let sent = String::from_utf8_lossy(&seen[0].body).into_owned();
    let values = [
        "hunter",
        "abcdefghij",
        "letmein",
        "topsecretvalue",
        "qwertyuiop",
        "zyxwvutsrq",
        "bm90LWEtcmVhbC1rZXktYm9keQ",
    ];
    for v in values {
        assert!(!sent.contains(v), "{v} went upstream");
    }
    let m16 = "*".repeat(16);
    for kept in [
        "DB_PASSWORD=********".to_owned(),
        format!("SECRET_KEY={m16}"),
        "PRIVATE_KEY_PATH=/srv/acme/key.pem".to_owned(),
        format!("postgres://app:{m16}@db.example.com"),
        format!("Authorization: Bearer {m16}"),
        "BEGIN OPENSSH PRIVATE KEY".to_owned(),
    ] {
        assert!(sent.contains(&kept), "{kept} missing upstream");
    }
    settled(&r, Kind::Response).await;
    let rows = settled(&r, Kind::Redaction).await;
    let rules: Vec<&str> = rows
        .iter()
        .filter_map(|h| h.policy_rule.as_deref())
        .collect();
    for id in ["assign", "url-userinfo", "auth-header", "pk-block"] {
        assert!(rules.contains(&id), "{id} not in {rules:?}");
    }
    assert_eq!(
        rules.iter().filter(|id| **id == "assign").count(),
        4,
        "{rules:?}"
    );
    let payloads = stored_payloads(&r).await;
    assert!(
        payloads
            .iter()
            .any(|p| p.contains("PRIVATE_KEY_PATH=/srv/acme/key.pem"))
    );
    for p in payloads {
        for v in values {
            assert!(!p.contains(v), "{v} stored");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_cached_exchange_gives_the_ttl_its_expiry_and_the_tokens_to_rewrite() {
    let r = rig(
        sse_answer(&fixture("sse-text.bin"), true),
        builtin_rules(),
        Timeouts::default(),
    )
    .await;
    let body = fixture("messages-tools.json");
    let (status, _, _) = send(&r, "POST", "/v1/messages?beta=true", body).await;
    assert_eq!(status, StatusCode::OK);
    settled(&r, Kind::Response).await;
    let archive = r.archive.clone();
    let state = tokio::task::spawn_blocking(move || {
        archive.flush().unwrap();
        archive.cache("s-1").unwrap()
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(state.ttl, Some(crate::audit::Ttl::OneHour));
    assert_eq!(
        (state.input, state.cache_read, state.cache_write),
        (32, 12454, 300)
    );
    assert_eq!(state.rewrite_tokens, 32 + 12454 + 300);
    assert_eq!(state.model.as_deref(), Some("claude-fable-5-1"));
    assert_eq!(
        state.expires_at,
        Some(state.last_response_at + time::Duration::hours(1))
    );
    assert_eq!(state.expired(state.last_response_at), Some(false));
    let late = state.last_response_at + time::Duration::minutes(61);
    assert_eq!(state.expired(late), Some(true));
    assert!(r.archive.cache("s-2").unwrap().is_none(), "another session");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_without_cache_marks_has_no_countdown() {
    let r = rig(
        sse_answer(&fixture("sse-text.bin"), false),
        builtin_rules(),
        Timeouts::default(),
    )
    .await;
    let text = String::from_utf8(fixture("messages-tools.json")).unwrap();
    let plain = text.replace(
        ",\"cache_control\":{\"type\":\"ephemeral\",\"ttl\":\"1h\"}",
        "",
    );
    assert!(!plain.contains("cache_control"));
    let (status, _, _) = send(&r, "POST", "/v1/messages?beta=true", plain.into_bytes()).await;
    assert_eq!(status, StatusCode::OK);
    settled(&r, Kind::Response).await;
    let archive = r.archive.clone();
    let state = tokio::task::spawn_blocking(move || {
        archive.flush().unwrap();
        archive.cache("s-1").unwrap()
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!((state.ttl, state.expires_at), (None, None));
    assert_eq!(state.expired(state.last_response_at), None);
    assert_eq!(state.rewrite_tokens, 32 + 12454 + 300);
}
