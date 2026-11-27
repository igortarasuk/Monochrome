use serde_json::json;

use mono_agents::audit::Sent;

use super::*;

fn usage(output: Option<u64>) -> Usage {
    Usage {
        message_id: "m".into(),
        request_id: Some("req_1".into()),
        model: None,
        input: 2,
        cache_read: 16569,
        cache_write: 18556,
        output,
        at: None,
    }
}

#[test]
fn the_label_reads_tokens_then_masks_once_known() {
    let mut r = Request {
        n: 3,
        usage: usage(None),
        gate: Gate::Pending,
    };
    assert_eq!(r.label(), "#3 · 35k in · 16k cached");
    r.usage.output = Some(485);
    r.gate = Gate::Seen {
        masked: vec!["a".into(), "b".into()],
        body: String::new(),
    };
    assert_eq!(r.label(), "#3 · 35k in · 16k cached · 485 out · 2 masked");
    r.gate = Gate::Missing;
    assert_eq!(r.masked(), None);
}

#[test]
fn a_payload_reads_as_its_messages_and_hits() {
    let body = json!({
        "system": [{"type": "text", "text": "You are Claude Code"}],
        "messages": [
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t", "content": "DATABASE_URL=postgres://app:************@db"},
                {"type": "text", "text": "go on"}
            ]},
            {"role": "assistant", "content": [{"type": "tool_use", "name": "Bash", "input": {}}]},
            {"role": "user", "content": "plain"}
        ]
    });
    let payload = json!({
        "body": body.to_string(),
        "hits": [{"rule": "url-password", "excerpt": "postgres://app:****\n@db"}, {"excerpt": "no rule"}],
        "omitted": {"messages": 14, "previous": 8812},
    });
    let Gate::Seen { masked, body } = gate_of(&Sent::of(&payload)) else {
        panic!("seen");
    };
    assert_eq!(masked, ["url-password · postgres://app:**** @db"]);
    assert_eq!(
        body,
        "… 14 earlier messages, as in the request before\n\n\
         user:\n[tool result]\nDATABASE_URL=postgres://app:************@db\ngo on\n\n\
         assistant:\n[tool call Bash]\n\n\
         user:\nplain"
    );
    assert!(
        !body.contains("You are Claude Code"),
        "the system prompt stays out"
    );
}

#[test]
fn a_payload_without_a_body_is_seen_and_empty() {
    assert_eq!(
        gate_of(&Sent::of(&json!({}))),
        Gate::Seen {
            masked: vec![],
            body: String::new(),
        }
    );
    let blocks = json!({"type": "tool_result", "content": [{"type": "text", "text": "a"}, {"type": "image"}]});
    assert_eq!(block(&blocks), "[tool result]\na");
    assert_eq!(block(&json!({"type": "image"})), "[image]");
    assert_eq!(block(&json!({"type": "thinking"})), "[thinking]");
}

#[test]
fn read_finds_a_requests_stored_body_by_its_api_id() {
    use mono_agents::audit::{AuditStore, Entry, Kind, Source};
    let dir = tempfile::tempdir().unwrap();
    let store = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let mut rq = Entry::new(Kind::Request, "agent", "POST /v1/messages", "allowed")
        .with_source(Source::Proxy);
    rq.session = Some("s-1".into());
    let body = json!({"messages": [{"role": "user", "content": "hi"}]});
    let payload = json!({"body": body.to_string(), "hits": [{"rule": "token", "excerpt": "****"}]});
    rq.payload = Some(payload.to_string());
    let rq = store.append(rq).unwrap();
    let mut rs =
        Entry::new(Kind::Response, "agent", "200", "status:200").with_source(Source::Proxy);
    rs.session = Some("s-1".into());
    rs.parent = Some(rq);
    rs.request_id = Some("req_1".into());
    store.append(rs).unwrap();
    store.flush().unwrap();
    let got = read(&store, "s-1", &["req_1".into(), "req_2".into()]).unwrap();
    assert_eq!(
        got,
        [
            (
                "req_1".to_owned(),
                Some(Gate::Seen {
                    masked: vec!["token · ****".into()],
                    body: "user:\nhi".into(),
                })
            ),
            ("req_2".to_owned(), None),
        ]
    );
    assert_eq!(read(&store, "s-2", &["req_1".into()]).unwrap()[0].1, None);
}

#[test]
fn a_failed_read_is_asked_again_unless_no_archive_is_open() {
    assert!(Gate::Pending.asked_again());
    assert!(Gate::Unread("disk I/O error".into()).asked_again());
    assert!(!Gate::Unread(NO_ARCHIVE.into()).asked_again());
    assert!(!Gate::Missing.asked_again());
    let seen = Gate::Seen {
        masked: vec![],
        body: String::new(),
    };
    assert!(!seen.asked_again());
}

#[test]
fn read_reports_an_archive_it_cannot_read() {
    use mono_agents::audit::AuditStore;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("audit.db");
    let store = AuditStore::open(&db, None).unwrap();
    let other = rusqlite::Connection::open(&db).unwrap();
    other
        .execute("ALTER TABLE audit_event RENAME TO audit_event_gone", [])
        .unwrap();
    let got = read(&store, "s-1", &["req_1".into()]);
    let why = got.expect_err("the table is gone");
    assert!(why.contains("audit_event"), "{why}");
}

#[test]
fn a_turn_reads_as_one_line_of_its_requests() {
    let one = Request {
        n: 1,
        usage: Usage {
            cache_read: 0,
            cache_write: 4000,
            input: 1000,
            ..usage(None)
        },
        gate: Gate::Pending,
    };
    let two = Request {
        n: 2,
        usage: usage(Some(485)),
        gate: Gate::Seen {
            masked: vec!["a".into(), "b".into()],
            body: String::new(),
        },
    };
    assert_eq!(
        turn_label(&[&one]),
        format!("{TURN}: 1 request · 5.0k ctx · cache 0%")
    );
    assert_eq!(
        turn_label(&[&one, &two]),
        format!("{TURN}: 2 requests · 35k ctx · cache 41% · 2 masked"),
        "ctx is the last prompt; the cache share is over the turn"
    );
}
