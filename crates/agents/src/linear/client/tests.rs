use super::*;
use crate::linear::testserver::{fixture, serve};
use serde::Deserialize;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const KEY: &str = "lin_api_test_key_0123456789";

fn client(endpoint: &str) -> Client {
    Client::new(endpoint.to_owned(), Secret::new(KEY))
        .unwrap()
        .with_sleep(|_| {})
}

#[derive(Debug, Deserialize)]
struct Update {
    #[serde(rename = "issueUpdate")]
    update: UpdateBody,
}

#[derive(Debug, Deserialize)]
struct UpdateBody {
    success: bool,
}

#[test]
fn a_reply_is_decoded_and_the_key_goes_in_the_header_only() {
    let server = serve(vec![(200, fixture("update_state.json"))]);
    let got: Update = client(&server.endpoint)
        .query("mutation { issueUpdate }", json!({"id": "x"}))
        .unwrap();
    assert!(got.update.success);
    let request = server.finish().remove(0);
    let lower = request.to_ascii_lowercase();
    assert!(lower.contains(&format!("authorization: {KEY}")));
    let body = request.split_once("\r\n\r\n").unwrap().1;
    assert!(!body.contains(KEY));
    let sent: Value = serde_json::from_str(body).unwrap();
    assert_eq!(sent["query"], "mutation { issueUpdate }");
    assert_eq!(sent["variables"]["id"], "x");
}

#[test]
fn a_429_is_retried_after_a_wait() {
    static WAITS: AtomicUsize = AtomicUsize::new(0);
    let server = serve(vec![
        (429, b"{}".to_vec()),
        (200, fixture("update_state.json")),
    ]);
    let c = Client::new(server.endpoint.clone(), Secret::new(KEY))
        .unwrap()
        .with_sleep(|d| {
            assert_eq!(d, BACKOFF);
            WAITS.fetch_add(1, Ordering::SeqCst);
        });
    let got: Update = c.query("q", json!({})).unwrap();
    assert!(got.update.success);
    assert_eq!(WAITS.load(Ordering::SeqCst), 1);
    assert_eq!(server.finish().len(), 2);
}

#[test]
fn server_errors_stop_after_three_attempts_with_doubling_waits() {
    static LOG: std::sync::Mutex<Vec<Duration>> = std::sync::Mutex::new(Vec::new());
    let server = serve(vec![
        (503, b"x".to_vec()),
        (500, b"x".to_vec()),
        (502, b"x".to_vec()),
    ]);
    let c = Client::new(server.endpoint.clone(), Secret::new(KEY))
        .unwrap()
        .with_sleep(|d| LOG.lock().unwrap().push(d));
    let err = c.query::<Value>("q", json!({})).unwrap_err();
    assert!(matches!(err, Error::Http(502)), "{err:?}");
    assert_eq!(server.finish().len(), 3);
    assert_eq!(*LOG.lock().unwrap(), vec![BACKOFF, BACKOFF * 2]);
}

#[test]
fn a_401_is_unauthorized_and_does_not_retry_or_leak_the_key() {
    let server = serve(vec![(401, fixture("unauthorized.json"))]);
    let err = client(&server.endpoint)
        .query::<Value>("q", json!({}))
        .unwrap_err();
    assert!(matches!(err, Error::Unauthorized));
    assert!(!format!("{err} {err:?}").contains(KEY));
    assert_eq!(server.finish().len(), 1);
}

#[test]
fn graphql_errors_in_a_200_become_messages() {
    let server = serve(vec![(200, fixture("error_not_found.json"))]);
    let err = client(&server.endpoint)
        .query::<Value>("q", json!({}))
        .unwrap_err();
    match err {
        Error::Graphql(m) => assert_eq!(m, vec!["Entity not found: Issue".to_owned()]),
        other => panic!("{other:?}"),
    }
    server.finish();
}

#[test]
fn a_graphql_message_echoing_the_key_is_scrubbed() {
    let body = json!({"errors": [{"message": format!("bad key {KEY}")}]}).to_string();
    let server = serve(vec![(400, body.into_bytes())]);
    let err = client(&server.endpoint)
        .query::<Value>("q", json!({}))
        .unwrap_err();
    assert!(!format!("{err:?}").contains(KEY));
    assert!(format!("{err}").contains("[redacted]"));
    server.finish();
}

#[test]
fn a_connection_failure_is_transport_without_the_key() {
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/graphql", listener.local_addr().unwrap())
    };
    let err = client(&closed).query::<Value>("q", json!({})).unwrap_err();
    assert!(matches!(err, Error::Transport(_)), "{err:?}");
    assert!(!format!("{err:?}").contains(KEY));
}

#[test]
fn a_mutation_is_not_sent_again_after_a_server_error() {
    let server = serve(vec![(502, b"x".to_vec())]);
    let err = client(&server.endpoint)
        .mutate::<Value>("mutation { x }", json!({}))
        .unwrap_err();
    assert!(matches!(err, Error::Http(502)), "{err:?}");
    assert_eq!(server.finish().len(), 1);
}

#[test]
fn a_mutation_is_retried_on_429_and_on_a_ratelimited_error() {
    let limited = json!({"errors": [{"message": "slow", "extensions": {"code": "RATELIMITED"}}]});
    let server = serve(vec![
        (429, b"{}".to_vec()),
        (400, limited.to_string().into_bytes()),
        (200, fixture("update_state.json")),
    ]);
    let got: Update = client(&server.endpoint)
        .mutate("mutation { issueUpdate }", json!({}))
        .unwrap();
    assert!(got.update.success);
    assert_eq!(server.finish().len(), 3);
}

#[test]
fn a_query_is_retried_on_a_ratelimited_error_too() {
    let limited = json!({"errors": [{"message": "slow", "extensions": {"code": "RATELIMITED"}}]});
    let server = serve(vec![
        (400, limited.to_string().into_bytes()),
        (200, fixture("update_state.json")),
    ]);
    let got: Update = client(&server.endpoint).query("q", json!({})).unwrap();
    assert!(got.update.success);
    server.finish();
}

#[test]
fn only_https_or_loopback_endpoints_are_accepted() {
    for ok in [
        "https://api.example.com/graphql",
        "http://127.0.0.1:8080/graphql",
        "http://localhost/graphql",
        "http://[::1]:9/graphql",
    ] {
        assert!(allowed_endpoint(ok), "{ok}");
        assert!(Client::new(ok.to_owned(), Secret::new(KEY)).is_ok());
    }
    for bad in [
        "http://api.example.com/graphql",
        "http://127.0.0.1.example.com/graphql",
        "http://127.0.0.1@example.com/graphql",
        "ftp://127.0.0.1/",
        "api.example.com",
    ] {
        assert!(!allowed_endpoint(bad), "{bad}");
    }
    let err = Client::new("http://example.com".into(), Secret::new(KEY)).err();
    assert!(matches!(err, Some(Error::InsecureEndpoint)));
}

#[test]
fn rate_limiting_is_read_from_the_error_code_only() {
    assert!(rate_limited(
        r#"{"errors":[{"extensions":{"code":"RATELIMITED"}}]}"#
    ));
    assert!(!rate_limited(
        r#"{"errors":[{"extensions":{"code":"INPUT_ERROR"}}]}"#
    ));
    assert!(!rate_limited("<html>"));
    assert!(!rate_limited("{}"));
    assert!(retryable(429, "", false) && retryable(503, "", true));
    assert!(!retryable(503, "", false) && !retryable(200, "{}", true));
}

#[test]
fn replies_that_are_not_graphql_are_decode_or_http_errors() {
    let nodata = decode::<Value>(200, "{}").unwrap_err();
    assert!(matches!(nodata, Error::Decode(_)));
    let nulldata = decode::<Value>(200, r#"{"data":null}"#).unwrap_err();
    assert!(matches!(nulldata, Error::Decode(_)));
    let notjson = decode::<Value>(200, "<html>").unwrap_err();
    assert!(matches!(notjson, Error::Decode(_)));
    assert!(matches!(
        decode::<Value>(404, "nope"),
        Err(Error::Http(404))
    ));
    assert!(matches!(decode::<Value>(400, "{}"), Err(Error::Http(400))));
    let shape = decode::<Update>(200, r#"{"data":{"x":1}}"#).unwrap_err();
    assert!(matches!(shape, Error::Decode(_)));
    let unnamed = decode::<Value>(200, r#"{"errors":[{}]}"#).unwrap_err();
    assert!(matches!(unnamed, Error::Graphql(m) if m == ["unknown error"]));
}

#[test]
fn the_secret_is_redacted_in_debug_and_scrub() {
    let s = Secret::new(KEY);
    assert_eq!(format!("{s:?}"), "Secret([redacted])");
    assert_eq!(s.scrub(&format!("a {KEY} b")), "a [redacted] b");
    assert_eq!(Secret::new("").scrub("abc"), "abc");
}

#[test]
fn a_reply_cut_off_mid_body_is_transport_without_the_key() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/graphql", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut seen = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let n = conn.read(&mut chunk).unwrap();
            seen.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&seen).to_lowercase();
            let Some(head) = text.find("\r\n\r\n") else {
                continue;
            };
            let want = text
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if seen.len() >= head + 4 + want {
                break;
            }
        }
        conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 500\r\n\r\n{\"data\":")
            .unwrap();
    });
    let err = client(&url).query::<Value>("q", json!({})).unwrap_err();
    server.join().unwrap();
    assert!(matches!(err, Error::Transport(_)), "{err:?}");
    assert!(!format!("{err:?}").contains(KEY));
}

fn sent(request: &str) -> Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

fn mutation<T>(name: &str, call: impl FnOnce(&Client) -> T) -> (T, Value) {
    let server = serve(vec![(200, fixture(name))]);
    let got = call(&client(&server.endpoint));
    let seen = server.finish();
    (got, sent(&seen[0]))
}

fn nowhere() -> (tokio::net::TcpSocket, Client) {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let url = format!("http://{}/graphql", socket.local_addr().unwrap());
    (socket, client(&url))
}

#[test]
fn a_state_change_sends_the_ids_and_reads_the_new_state() {
    let id = "c9200a85-38f2-44ac-9ac3-14829334e8e5";
    let (got, req) = mutation("update_state.json", |c| c.set_state(id, "s-1"));
    let got = got.unwrap();
    assert_eq!(req["variables"], json!({"id": id, "stateId": "s-1"}));
    assert!(req["query"].as_str().unwrap().contains("stateId: $stateId"));
    assert_eq!(got.identifier, "ENG-1");
    let state = got.state.unwrap();
    assert_eq!(
        (state.name.as_str(), state.kind.as_str()),
        ("In Progress", "started")
    );
}

#[test]
fn labels_are_replaced_whole_and_read_back() {
    let ids = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
    let (got, req) = mutation("update_labels_add.json", |c| c.set_labels("i-1", &ids));
    assert_eq!(req["variables"]["labelIds"], json!(["a", "b", "c"]));
    let got = got.unwrap();
    assert_eq!(got.label_ids.len(), 3);
    assert_eq!(got.label_ids[2], "6ae18593-1ca5-4d38-b513-d33bafb8632f");
    let (back, _) = mutation("update_labels_restore.json", |c| c.set_labels("i-1", &ids));
    assert_eq!(back.unwrap().label_ids.len(), 2);
}

#[test]
fn a_due_date_is_set_and_restored() {
    let (got, req) = mutation("update_due_date.json", |c| {
        c.set_due_date("i-1", Some("2026-10-23"))
    });
    assert_eq!(
        req["variables"],
        json!({"id": "i-1", "dueDate": "2026-10-23"})
    );
    assert_eq!(got.unwrap().due_date.as_deref(), Some("2026-10-23"));
    let (back, req) = mutation("update_due_date_restore.json", |c| {
        c.set_due_date("i-1", None)
    });
    assert_eq!(req["variables"]["dueDate"], Value::Null);
    assert_eq!(back.unwrap().due_date.as_deref(), Some("2026-10-20"));
}

#[test]
fn a_refused_update_is_rejected() {
    let mut v: Value = serde_json::from_slice(&fixture("update_state.json")).unwrap();
    v["data"]["issueUpdate"]["success"] = json!(false);
    assert!(matches!(updated(&v["data"]), Err(Error::Rejected)));
    let odd = json!({"issueUpdate": 3});
    assert!(matches!(updated(&odd), Err(Error::Decode(_))));
}

#[test]
fn bad_input_is_refused_before_any_request() {
    let (_held, c) = nowhere();
    assert!(matches!(c.set_state("bad id", "s"), Err(Error::Invalid(_))));
    assert!(matches!(c.set_state("i", ""), Err(Error::Invalid(_))));
    assert!(matches!(
        c.set_due_date("i", Some("23.10.2026")),
        Err(Error::Invalid(_))
    ));
    let none: [String; 0] = [];
    let err = c.set_labels("i", &none).unwrap_err();
    assert_eq!(err.to_string(), "Keep at least one label");
    assert!(matches!(
        c.set_labels("i", &["x y".to_owned()]),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        c.create_comment("i", "  ", None),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        c.create_comment("i", "done", Some("p q")),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn ids_and_dates_are_checked_by_shape() {
    assert!(valid_id("c9200a85-38f2-44ac-9ac3-14829334e8e5"));
    assert!(valid_id("ENG-1"));
    assert!(!valid_id(""));
    assert!(!valid_id(&"a".repeat(128)));
    assert!(!valid_id("a/b"));
    assert!(valid_date("2026-10-23"));
    assert!(!valid_date("2026-1-23"));
    assert!(!valid_date("2026/10/23"));
}

#[test]
fn a_comment_sends_its_input_and_a_reply_its_parent() {
    let ok = json!({"data": {"commentCreate": {"success": true, "comment": {"id": "c1"}}}});
    let server = serve(vec![
        (200, serde_json::to_vec(&ok).unwrap()),
        (200, serde_json::to_vec(&ok).unwrap()),
    ]);
    let c = client(&server.endpoint);
    assert_eq!(c.create_comment("i-1", "done", None).unwrap().id, "c1");
    c.create_comment("i-1", "yes", Some("c0")).unwrap();
    let seen = server.finish();
    assert_eq!(
        sent(&seen[0])["variables"],
        json!({"input": {"issueId": "i-1", "body": "done"}})
    );
    assert_eq!(sent(&seen[1])["variables"]["input"]["parentId"], "c0");
}

#[test]
#[ignore = "fixture pending capture"]
fn a_created_comment_is_read_from_the_capture() {
    let v: Value = serde_json::from_slice(&fixture("comment_create.json")).unwrap();
    let got = comment_created(&v["data"]).unwrap();
    assert!(!got.id.is_empty());
}

#[test]
fn a_comment_reply_of_the_wrong_shape_is_a_decode_error() {
    let got = comment_created(&json!({"commentCreate": 7})).unwrap_err();
    assert!(matches!(got, Error::Decode(_)), "{got:?}");
}
