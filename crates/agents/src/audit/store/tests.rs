use std::sync::mpsc;
use std::time::{Duration, Instant};

use mono_core::events::{Bus, Event};
use time::macros::datetime;

use super::*;
use crate::audit::{Redacted, Traffic};

fn open(dir: &Path) -> AuditStore {
    AuditStore::open(&dir.join("audit.db"), None).unwrap()
}

fn entry(kind: Kind, subject: &str, payload: Option<&str>) -> Entry {
    let mut e = Entry::new(kind, "agent", subject, "allowed");
    e.session = Some("s-1".into());
    e.repo = Some("acme".into());
    e.payload = payload.map(str::to_owned);
    e
}

#[test]
fn stamps_sort_as_time_and_carry_milliseconds() {
    let a = stamp(datetime!(2026-10-19 08:07:06.5 +02:00));
    assert_eq!(a, "2026-10-19T06:07:06.500Z");
    assert!(stamp(datetime!(2026-10-19 06:07:06.499 UTC)) < a);
}

#[test]
fn time_filters_must_be_rfc_3339() {
    assert_eq!(
        bound(Some("2026-10-19T06:07:06Z")).unwrap().as_deref(),
        Some("2026-10-19T06:07:06.000Z")
    );
    assert!(bound(Some("yesterday")).is_err());
    assert_eq!(bound(None).unwrap(), None);
}

#[test]
fn query_words_are_quoted_so_fts_syntax_is_inert() {
    assert_eq!(fts_query("  "), None);
    assert_eq!(
        fts_query("cat \"x OR"),
        Some("\"cat\" \"\"\"x\" \"OR\"".into())
    );
}

#[test]
fn digests_match_the_fips_vectors() {
    assert_eq!(
        digest_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        digest_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn cut_keeps_whole_characters() {
    assert_eq!(cut("héllo", 2), "h");
    assert_eq!(cut("héllo", 3), "hé");
    assert_eq!(cut("abc", 10), "abc");
}

#[test]
fn appended_events_are_searchable_by_subject_and_payload() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let a = store
        .append(entry(
            Kind::ToolCall,
            "Bash",
            Some("{\"command\":\"terraform plan\"}"),
        ))
        .unwrap();
    let b = store
        .append(entry(Kind::Text, "text", Some("all done")))
        .unwrap();
    assert!(b > a);
    store.flush().unwrap();
    let hits = store.search("terraform", &Filters::default()).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, a);
    assert_eq!(hits[0].kind, "tool_call");
    assert!(
        hits[0]
            .excerpt
            .as_deref()
            .unwrap()
            .contains("terraform plan")
    );
    let all = store.search("", &Filters::default()).unwrap();
    assert_eq!(
        all.iter().map(|h| h.id).collect::<Vec<_>>(),
        vec![b, a],
        "newest first"
    );
    let only_text = Filters {
        kind: Some("text".into()),
        ..Filters::default()
    };
    assert_eq!(store.search("", &only_text).unwrap()[0].id, b);
    let other = Filters {
        session: Some("s-2".into()),
        ..Filters::default()
    };
    assert!(store.search("", &other).unwrap().is_empty());
    let bad = Filters {
        kind: Some("nope".into()),
        ..Filters::default()
    };
    assert!(store.search("", &bad).is_err());
}

#[test]
fn payloads_are_redacted_compressed_and_hashed() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let text = "token=hunter2-very-secret and more ".repeat(100);
    let id = store
        .append(entry(Kind::ToolResult, "toolu_1", Some(&text)))
        .unwrap();
    store.flush().unwrap();
    let conn = Connection::open(dir.path().join("audit.db")).unwrap();
    let stored = payload_text(&conn, id).unwrap().unwrap();
    assert!(!stored.contains("hunter2"), "{stored}");
    assert!(stored.contains("********"));
    let (bytes, size, sha, truncated): (Vec<u8>, i64, String, bool) = conn
        .query_row(
            "SELECT bytes, size, sha256, truncated FROM audit_payload",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert!(bytes.len() < stored.len() / 4, "zstd shrinks repeated text");
    assert_eq!(usize::try_from(size).unwrap(), stored.len());
    assert_eq!(sha, digest_hex(stored.as_bytes()));
    assert!(!truncated);
    assert!(
        store
            .search("hunter2", &Filters::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_secret_use_never_keeps_a_payload_or_shows_an_excerpt() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let id = store
        .append(entry(Kind::SecretUse, "acme-token", Some("the value")))
        .unwrap();
    store.flush().unwrap();
    let conn = Connection::open(dir.path().join("audit.db")).unwrap();
    assert_eq!(payload_text(&conn, id).unwrap(), None);
    let hits = store.search("acme-token", &Filters::default()).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].excerpt, None);
}

#[test]
fn explain_finds_a_path_as_subject_and_inside_tool_input() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let path = "/w/acme/src/main.rs";
    let wrote = store
        .append(entry(Kind::FileWrite, path, Some("+fn main() {}")))
        .unwrap();
    let read = store
        .append(entry(
            Kind::ToolCall,
            "Read",
            Some(&format!("{{\"file_path\":\"{path}\"}}")),
        ))
        .unwrap();
    store
        .append(entry(Kind::FileWrite, "/w/acme/src/lib.rs", None))
        .unwrap();
    store.flush().unwrap();
    let hits = store.explain(path, &Filters::default()).unwrap();
    assert_eq!(
        hits.iter().map(|h| h.id).collect::<Vec<_>>(),
        vec![read, wrote]
    );
}

#[test]
fn retention_removes_payloads_first_then_rows_of_that_repo_only() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let now = datetime!(2026-10-19 12:00 UTC);
    let mut old = entry(Kind::ToolResult, "toolu_old", Some("ancient output"));
    old.at = now - time::Duration::days(40);
    let old_id = store.append(old.clone()).unwrap();
    let mut elsewhere = old;
    elsewhere.repo = Some("other".into());
    let kept_id = store.append(elsewhere).unwrap();
    let fresh = store
        .append(entry(Kind::Text, "text", Some("new")))
        .unwrap();
    store.flush().unwrap();

    let first = store.expire_payloads("acme", 30, now).unwrap();
    assert_eq!(
        first,
        Expired {
            payloads: 1,
            rows: 0
        }
    );
    let conn = Connection::open(dir.path().join("audit.db")).unwrap();
    assert_eq!(payload_text(&conn, old_id).unwrap(), None, "payload gone");
    let rows = store.search("toolu_old", &Filters::default()).unwrap();
    assert_eq!(rows.len(), 2, "both rows remain after the payload step");
    assert_eq!(
        store.search("ancient", &Filters::default()).unwrap().len(),
        1
    );

    let done = store.retain("acme", 30, now).unwrap();
    assert_eq!(done.rows, 1);
    let left: Vec<i64> = store
        .search("", &Filters::default())
        .unwrap()
        .iter()
        .map(|h| h.id)
        .collect();
    assert_eq!(left, vec![fresh, kept_id]);
}

#[test]
fn the_writer_drains_its_queue_on_close_and_ids_continue_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let mut last = 0;
    for i in 0..1000 {
        last = store
            .append(entry(Kind::Text, "text", Some(&format!("n{i}"))))
            .unwrap();
    }
    let start = Instant::now();
    assert!(store.close(), "everything queued was committed");
    assert!(start.elapsed() < CLOSE_WAIT);
    assert!(store.close(), "a second close is a no-op");
    let conn = Connection::open(dir.path().join("audit.db")).unwrap();
    let on_disk: i64 = conn
        .query_row("SELECT COUNT(*) FROM audit_event", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        on_disk, 1000,
        "rows are on disk while the store still lives"
    );
    assert!(matches!(
        store.append(entry(Kind::Text, "t", None)),
        Err(AuditError::Closed)
    ));
    assert!(matches!(store.flush(), Err(AuditError::Closed)));
    drop(store);
    let again = open(dir.path());
    let n = again
        .search(
            "",
            &Filters {
                limit: Some(200),
                ..Filters::default()
            },
        )
        .unwrap();
    assert_eq!(n.len(), 200);
    assert_eq!(n[0].id, last);
    let conn = Connection::open(dir.path().join("audit.db")).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM audit_event", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1000);
    assert_eq!(
        again.append(entry(Kind::Text, "t", None)).unwrap(),
        last + 1
    );
}

#[test]
fn a_parent_that_does_not_exist_is_dropped_not_the_event() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let mut orphan = entry(Kind::Command, "[\"ls\"]", None);
    orphan.parent = Some(9999);
    let id = store.append(orphan).unwrap();
    let mut child = entry(Kind::ToolResult, "toolu", None);
    child.parent = Some(id);
    let kid = store.append(child).unwrap();
    store.flush().unwrap();
    let hits = store.search("", &Filters::default()).unwrap();
    assert_eq!(hits.iter().find(|h| h.id == id).unwrap().parent, None);
    assert_eq!(hits.iter().find(|h| h.id == kid).unwrap().parent, Some(id));
}

#[test]
fn a_failing_event_does_not_take_its_batch_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = connect(&dir.path().join("a.db")).unwrap();
    migrate(&mut conn).unwrap();
    let good = Box::new(entry(Kind::Text, "t", None));
    let batch = vec![(1, good.clone()), (1, good.clone()), (2, good)];
    assert_eq!(
        write_batch(&mut conn, &batch),
        vec![1, 2],
        "the duplicate id fails alone"
    );
}

#[test]
fn committed_events_are_announced_on_the_bus() {
    let dir = tempfile::tempdir().unwrap();
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let store = AuditStore::open(&dir.path().join("audit.db"), Some(bus)).unwrap();
    let id = store.append(entry(Kind::Text, "text", None)).unwrap();
    store.flush().unwrap();
    assert!(matches!(rx.try_recv(), Ok(Event::Audit(got)) if got == id));
}

#[test]
fn a_full_queue_waits_then_reports_a_drop() {
    let (tx, rx) = mpsc::sync_channel(1);
    send_within(&tx, Msg::Flush(mpsc::sync_channel(1).0), Duration::ZERO).unwrap();
    let start = Instant::now();
    let second = send_within(
        &tx,
        Msg::Flush(mpsc::sync_channel(1).0),
        Duration::from_millis(50),
    );
    assert!(matches!(second, Err(AuditError::Dropped)));
    assert!(start.elapsed() >= Duration::from_millis(50));
    drop(rx);
    let gone = send_within(&tx, Msg::Flush(mpsc::sync_channel(1).0), Duration::ZERO);
    assert!(matches!(gone, Err(AuditError::Closed)));
}

#[test]
fn a_counted_drop_is_audited_by_the_next_append() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.dropped.store(3, Ordering::SeqCst);
    store.append(entry(Kind::Text, "text", None)).unwrap();
    store.flush().unwrap();
    let notices = store
        .search(
            "",
            &Filters {
                kind: Some("audit".into()),
                ..Filters::default()
            },
        )
        .unwrap();
    assert_eq!(notices.len(), 1);
    assert!(
        notices[0]
            .excerpt
            .as_deref()
            .unwrap()
            .starts_with("3 audit events")
    );
    assert_eq!(store.dropped.load(Ordering::SeqCst), 0);
}

#[test]
fn a_store_in_an_unusable_place_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plain");
    std::fs::write(&file, "x").unwrap();
    assert!(AuditStore::open(&file.join("audit.db"), None).is_err());
    let shown = format!("{:?}", open(dir.path()));
    assert!(shown.starts_with("AuditStore"));
}

#[test]
fn search_over_ten_thousand_events_is_fast() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    for i in 0..10_000 {
        let body = format!("cargo test run {i} finished in {} ms", i % 97);
        store
            .append(entry(Kind::ToolResult, "toolu", Some(&body)))
            .unwrap();
    }
    store
        .append(entry(Kind::Text, "text", Some("needle-unique")))
        .unwrap();
    store.flush().unwrap();
    let start = Instant::now();
    let hits = store.search("needle-unique", &Filters::default()).unwrap();
    let common = store.search("cargo finished", &Filters::default()).unwrap();
    let took = start.elapsed();
    println!("two searches over 10k events: {took:?}");
    assert_eq!(hits.len(), 1);
    assert_eq!(common.len(), 50);
    assert!(took < Duration::from_secs(2), "{took:?}");
}

#[test]
fn a_retention_step_that_fails_in_the_database_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.flush().unwrap();
    Connection::open(dir.path().join("audit.db"))
        .unwrap()
        .execute_batch("DROP TABLE audit_event")
        .unwrap();
    let now = datetime!(2026-10-19 12:00 UTC);
    let err = store.expire_payloads("acme", 30, now).unwrap_err();
    assert!(matches!(err, AuditError::Io(_)), "{err:?}");
}

#[test]
fn tool_events_are_counted_per_session() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let at = |kind: Kind, session: &str| {
        let mut e = entry(kind, "x", None).with_source(Source::PreHook);
        e.session = Some(session.into());
        store.append(e).unwrap();
    };
    at(Kind::ToolCall, "s1");
    at(Kind::Command, "s1");
    at(Kind::FileRead, "s1");
    at(Kind::Text, "s1");
    at(Kind::Policy, "s1");
    at(Kind::Net, "s2");
    at(Kind::Thinking, "s3");
    for source in [
        Source::PostHook,
        Source::Gate,
        Source::Transcript,
        Source::Unknown,
    ] {
        let mut e = entry(Kind::Command, "x", None).with_source(source);
        e.session = Some("s1".into());
        store.append(e).unwrap();
    }
    let mut shim = entry(Kind::Command, "ssh", None).with_source(Source::Shim);
    shim.session = Some("s3".into());
    store.append(shim).unwrap();
    store.flush().unwrap();
    let ids: Vec<String> = ["s1", "s2", "s3", "s4"].map(String::from).to_vec();
    let got = store.tool_events(&ids).unwrap();
    assert_eq!(got.get("s1"), Some(&3));
    assert_eq!(got.get("s2"), Some(&1));
    assert_eq!(got.get("s3"), Some(&1), "a shim decision counts");
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(store.tool_events(&[]).unwrap().is_empty());
}

#[test]
fn every_source_is_stored_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    for source in Source::ALL {
        store
            .append(entry(Kind::Command, source.as_str(), None).with_source(source))
            .unwrap();
    }
    store.flush().unwrap();
    let hits = store.search("", &Filters::default()).unwrap();
    for h in hits {
        assert_eq!(h.source, h.subject, "the column holds the source");
        assert!(Source::parse(&h.source).is_some());
    }
    assert_eq!(Source::parse("nope"), None);
}

#[test]
fn an_archive_without_the_source_column_gains_it_as_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.db");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(SCHEMA).unwrap();
        old.execute(
            "INSERT INTO audit_event (id, at, session, kind, actor, subject, outcome)
             VALUES (1, '2026-10-19T06:00:00.000Z', 's-1', 'command', 'agent', 'ls', 'allowed')",
            [],
        )
        .unwrap();
    }
    let store = AuditStore::open(&path, None).unwrap();
    let mut e = entry(Kind::Command, "pwd", None).with_source(Source::Shim);
    e.session = Some("s-1".into());
    assert_eq!(store.append(e).unwrap(), 2, "ids continue");
    store.flush().unwrap();
    let hits = store.search("", &Filters::default()).unwrap();
    let got: Vec<(&str, &str)> = hits
        .iter()
        .map(|h| (h.subject.as_str(), h.source.as_str()))
        .collect();
    assert_eq!(got, [("pwd", "shim"), ("ls", "unknown")]);
    drop(store);
    let again = AuditStore::open(&path, None).unwrap();
    assert_eq!(again.search("", &Filters::default()).unwrap().len(), 2);
    drop(again);
    let conn = Connection::open(&path).unwrap();
    let v: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 5, "the ladder's top");
}

#[test]
fn actor_outcome_and_after_narrow_a_search() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let add = |actor: &str, outcome: &str| {
        let mut e = entry(Kind::Command, "ls", None);
        e.actor = actor.into();
        e.outcome = outcome.into();
        store.append(e).unwrap()
    };
    let first = add("agent", "allowed");
    add("engineer", "denied");
    add("agent", "exit:2");
    add("agent", "exit:0");
    store.flush().unwrap();
    let ids = |f: Filters| -> Vec<i64> {
        store
            .search("", &f)
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect()
    };
    let by = |actor: Option<&str>, outcome: Option<&str>| Filters {
        actor: actor.map(str::to_owned),
        outcome: outcome.map(str::to_owned),
        ..Filters::default()
    };
    assert_eq!(ids(by(Some("engineer"), None)), [first + 1]);
    assert_eq!(ids(by(None, Some("denied"))), [first + 1]);
    assert_eq!(ids(by(Some("agent"), Some("exit"))), [first + 3, first + 2]);
    assert_eq!(ids(by(None, Some("exit:2"))), [first + 2]);
    let after = Filters {
        after: Some(first + 1),
        ..Filters::default()
    };
    assert_eq!(ids(after), [first + 3, first + 2]);
}

#[test]
fn a_detail_holds_the_whole_payload_but_never_a_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let long = "x".repeat(EXCERPT * 3);
    let id = store
        .append(entry(
            Kind::ToolResult,
            "t1",
            Some(&format!("token=abcdef123456 {long}")),
        ))
        .unwrap();
    let mut secret = entry(Kind::SecretUse, "DB_PASSWORD", Some("hunter2"));
    secret.policy_rule = Some("run: exit 1".into());
    let sid = store.append(secret).unwrap();
    store.flush().unwrap();
    let d = store.detail(id).unwrap().unwrap();
    let text = d.payload.unwrap();
    assert!(text.ends_with(&long), "not cut at the excerpt");
    assert!(!text.contains("abcdef123456"), "redacted as stored");
    assert!(!d.cut);
    let s = store.detail(sid).unwrap().unwrap();
    assert_eq!(
        (s.payload, s.hit.policy_rule.as_deref()),
        (None, Some("run: exit 1"))
    );
    assert!(store.detail(9999).unwrap().is_none());
}

#[test]
fn a_payload_over_the_detail_cap_is_cut_and_flagged() {
    let big = "y".repeat(DETAIL_MAX + 10);
    let bytes = zstd::bulk::compress(big.as_bytes(), LEVEL).unwrap();
    let (text, more) = whole(&bytes).unwrap();
    assert_eq!((text.len(), more), (DETAIL_MAX, true));
    let small = zstd::bulk::compress(b"ok", LEVEL).unwrap();
    assert_eq!(whole(&small), Some(("ok".to_owned(), false)));
    let across = format!("{}\u{1F600}tail", "z".repeat(DETAIL_MAX - 2));
    let bytes = zstd::bulk::compress(across.as_bytes(), LEVEL).unwrap();
    let (text, more) = whole(&bytes).unwrap();
    assert_eq!((text.len(), more), (DETAIL_MAX - 2, true));
    assert!(!text.contains('\u{FFFD}'));
    assert_eq!(whole(b"not zstd at all"), None);
}

#[test]
fn a_payload_that_does_not_decompress_is_unreadable_in_the_detail() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let id = store.append(entry(Kind::Text, "t", Some("hello"))).unwrap();
    store.flush().unwrap();
    {
        let conn = connect(&dir.path().join("audit.db")).unwrap();
        conn.execute("UPDATE audit_payload SET bytes = X'00010203'", [])
            .unwrap();
    }
    let d = store.detail(id).unwrap().unwrap();
    assert!(d.unreadable && d.payload.is_none());
}

#[test]
fn retention_of_all_covers_every_stored_repo_and_rows_of_none() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let now = datetime!(2026-10-20 12:00 UTC);
    for (repo, days) in [
        (Some("gone"), 40),
        (Some("acme"), 40),
        (None, 40),
        (Some("acme"), 1),
    ] {
        let mut e = entry(Kind::Command, "ls", Some("out"));
        e.repo = repo.map(str::to_owned);
        e.at = now - time::Duration::days(days);
        store.append(e).unwrap();
    }
    store.flush().unwrap();
    let done = store.retain_all(30, now).unwrap();
    assert_eq!((done.rows, done.payloads), (3, 3));
    let left = store.search("", &Filters::default()).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].repo.as_deref(), Some("acme"));
}

#[test]
fn a_version_two_archive_gains_the_link_columns_and_keeps_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.db");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(SCHEMA).unwrap();
        old.execute_batch(ADD_SOURCE).unwrap();
        old.pragma_update(None, "user_version", 2).unwrap();
        old.execute(
            "INSERT INTO audit_event (id, at, session, kind, actor, subject, outcome, source)
             VALUES (1, '2026-10-19T06:00:00.000Z', 's-1', 'command', 'agent', 'ls', 'allowed', 'shim')",
            [],
        )
        .unwrap();
    }
    let store = AuditStore::open(&path, None).unwrap();
    let mut e = entry(Kind::Command, "pwd", None).with_source(Source::PreHook);
    e.tool_use_id = Some("toolu_1".into());
    let id = store.append(e).unwrap();
    store.flush().unwrap();
    assert_eq!(store.search("", &Filters::default()).unwrap().len(), 2);
    assert_eq!(store.why(1).unwrap(), None, "an old row links nothing");
    assert_eq!(store.why(id).unwrap(), None, "no response holds toolu_1");
    assert_eq!(store.why(999).unwrap(), None);
    drop(store);
    let conn = Connection::open(&path).unwrap();
    let v: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 5);
    let t: Option<String> = conn
        .query_row(
            "SELECT tool_use_id FROM audit_event WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(t.as_deref(), Some("toolu_1"));
}

fn exchange_rows(store: &AuditStore, command: &str) -> (i64, i64) {
    let mut req = entry(Kind::Request, "POST /v1/messages", None).with_source(Source::Proxy);
    req.wire_bytes = Some(100);
    req.hits = Some(2);
    req.redacted = Some(Redacted::new(r#"{"body":"{}"}"#.into()));
    let req = store.append(req).unwrap();
    let mut resp = entry(Kind::Response, "200", None).with_source(Source::Proxy);
    resp.parent = Some(req);
    resp.wire_bytes = Some(40);
    resp.hits = Some(1);
    resp.outcome = "status:200".into();
    let body = serde_json::json!({"blocks": [{"kind": "text", "text": "run it"}]});
    resp.redacted = Some(Redacted::new(body.to_string()));
    resp.tool_uses = vec![crate::audit::ToolUse {
        id: format!("toolu_{command}"),
        name: "Bash".into(),
        input: serde_json::json!({"command": command}).to_string(),
        size: 0,
    }];
    let resp = store.append(resp).unwrap();
    (req, resp)
}

#[test]
fn a_shim_row_without_an_id_is_linked_by_argv_and_flagged_inferred() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let (req, resp) = exchange_rows(&store, "ssh deploy@db.example.com uptime");
    exchange_rows(&store, "ls -la");
    let mut shim = entry(
        Kind::Command,
        r#"["/usr/bin/ssh","deploy@db.example.com","uptime"]"#,
        None,
    )
    .with_source(Source::Shim);
    shim.session = Some("s-1".into());
    let shim = store.append(shim).unwrap();
    let mut hooked = entry(Kind::Command, "x", None).with_source(Source::PreHook);
    hooked.tool_use_id = Some("toolu_ls -la".into());
    let hooked = store.append(hooked).unwrap();
    store.flush().unwrap();
    let why = store.why(shim).unwrap().unwrap();
    assert_eq!(
        (why.response, why.request, why.inferred),
        (resp, Some(req), true)
    );
    assert_eq!(why.text, ["run it"]);
    let direct = store.why(hooked).unwrap().unwrap();
    assert!(!direct.inferred && direct.input.contains("ls -la"));
    let mut other = entry(Kind::Command, r#"["/usr/bin/scp"]"#, None).with_source(Source::Shim);
    other.session = Some("s-1".into());
    let other = store.append(other).unwrap();
    store.flush().unwrap();
    assert_eq!(store.why(other).unwrap(), None);
}

#[test]
fn a_request_id_finds_the_request_its_response_answered() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let (req, resp) = exchange_rows(&store, "ls");
    store.flush().unwrap();
    assert_eq!(store.request_of("s-1", "req_0001").unwrap(), None);
    let mut later = entry(Kind::Response, "200", None).with_source(Source::Proxy);
    later.parent = Some(req);
    later.request_id = Some("req_0001".into());
    store.append(later).unwrap();
    store.flush().unwrap();
    assert_eq!(store.request_of("s-1", "req_0001").unwrap(), Some(req));
    assert_eq!(
        store.request_of("s-2", "req_0001").unwrap(),
        None,
        "another session"
    );
    assert_ne!(resp, req);
}

#[test]
fn an_exchange_pairs_both_sides_and_traffic_sums_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let (req, resp) = exchange_rows(&store, "ls");
    let mut refused = entry(Kind::Request, "POST /v1/messages", None).with_source(Source::Proxy);
    refused.outcome = "denied".into();
    refused.wire_bytes = Some(5);
    let refused = store.append(refused).unwrap();
    let text = store.append(entry(Kind::Text, "hi", None)).unwrap();
    store.flush().unwrap();
    for id in [req, resp] {
        let ex = store.exchange(id).unwrap().unwrap();
        assert_eq!(ex.request.hit.id, req);
        assert_eq!(ex.response.map(|r| r.hit.id), Some(resp));
    }
    let lone = store.exchange(refused).unwrap().unwrap();
    assert!(lone.response.is_none());
    assert!(store.exchange(text).unwrap().is_none());
    assert!(store.exchange(4242).unwrap().is_none());
    let t = store.traffic("s-1").unwrap();
    assert_eq!(
        (t.requests, t.bytes_out, t.bytes_in, t.hits, t.denials),
        (2, 105, 40, 3, 1)
    );
    assert_eq!(store.traffic("nobody").unwrap(), Traffic::default());
}

#[test]
fn a_pre_redacted_payload_is_kept_byte_for_byte_and_cut_at_its_cap() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let kept = "token=abc123 stays as given".to_owned();
    let mut e = entry(Kind::Request, "r", None);
    e.redacted = Some(Redacted::new(kept.clone()));
    e.payload = Some("ignored".into());
    let id = store.append(e).unwrap();
    let big = "x".repeat(TRAFFIC_MAX + 10);
    let mut e = entry(Kind::Request, "r", None);
    e.redacted = Some(Redacted::new(big));
    let cut_id = store.append(e).unwrap();
    store.flush().unwrap();
    let conn = Connection::open(dir.path().join("audit.db")).unwrap();
    assert_eq!(
        payload_text(&conn, id).unwrap().as_deref(),
        Some(kept.as_str())
    );
    let (size, truncated): (i64, bool) = conn
        .query_row(
            "SELECT p.size, p.truncated FROM audit_event e JOIN audit_payload p
             ON p.id = e.payload_ref WHERE e.id = ?1",
            [cut_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(size, i64::try_from(TRAFFIC_MAX + 10).unwrap());
    assert!(truncated);
}

#[test]
fn retention_drops_the_tool_call_links_of_expired_responses() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let (_, resp) = exchange_rows(&store, "ls");
    let mut call = entry(Kind::Command, "x", None).with_source(Source::PreHook);
    call.tool_use_id = Some("toolu_ls".into());
    let call = store.append(call).unwrap();
    store.flush().unwrap();
    assert_eq!(store.why(call).unwrap().map(|w| w.response), Some(resp));
    let later = time::OffsetDateTime::now_utc() + time::Duration::days(30);
    store.retain("acme", 1, later).unwrap();
    assert_eq!(store.why(call).unwrap(), None);
}

#[test]
fn rows_carry_their_tool_wire_bytes_and_hits_and_filter_by_kinds_parent_hits() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let (req, resp) = exchange_rows(&store, "ls -la");
    let mut hooked = entry(Kind::Command, r#"["ls","-la"]"#, None).with_source(Source::PreHook);
    hooked.tool_use_id = Some("toolu_ls -la".into());
    let hooked = store.append(hooked).unwrap();
    let mut masked = entry(Kind::Redaction, "a****", None).with_source(Source::Proxy);
    masked.parent = Some(req);
    let masked = store.append(masked).unwrap();
    store.flush().unwrap();
    let all = store.search("", &Filters::default()).unwrap();
    let by = |id: i64| all.iter().find(|h| h.id == id).unwrap();
    let r = by(req);
    assert_eq!(
        (r.wire_bytes, r.hits, r.tool.as_deref()),
        (Some(100), Some(2), None)
    );
    let h = by(hooked);
    assert_eq!(h.tool_use_id.as_deref(), Some("toolu_ls -la"));
    assert_eq!(h.tool.as_deref(), Some("Bash"));
    assert_eq!(
        store.detail(hooked).unwrap().unwrap().hit.tool.as_deref(),
        Some("Bash")
    );
    let ids =
        |f: &Filters| -> Vec<i64> { store.search("", f).unwrap().iter().map(|h| h.id).collect() };
    let traffic = Filters {
        kinds: vec!["request".into(), "response".into()],
        ..Filters::default()
    };
    assert_eq!(ids(&traffic), [resp, req]);
    let children = Filters {
        parent: Some(req),
        ..Filters::default()
    };
    assert_eq!(ids(&children), [masked, resp]);
    let hit = Filters {
        has_hits: true,
        ..Filters::default()
    };
    assert_eq!(ids(&hit), [masked, resp, req]);
    let bad = Filters {
        kinds: vec!["nope".into()],
        ..Filters::default()
    };
    assert!(store.search("", &bad).is_err());
}

#[test]
fn the_whole_payload_is_read_past_the_detail_cut_but_never_a_secret() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let big = "x".repeat(DETAIL_MAX + 10);
    let mut e = entry(Kind::Request, "POST /v1/messages", None).with_source(Source::Proxy);
    e.redacted = Some(Redacted::new(big.clone()));
    let id = store.append(e).unwrap();
    let secret = store
        .append(entry(Kind::SecretUse, "db", Some("value")))
        .unwrap();
    let none = store.append(entry(Kind::Command, "ls", None)).unwrap();
    store.flush().unwrap();
    assert!(store.detail(id).unwrap().unwrap().cut);
    assert_eq!(store.payload(id).unwrap().as_deref(), Some(big.as_str()));
    assert_eq!(store.payload(secret).unwrap(), None);
    assert_eq!(store.payload(none).unwrap(), None);
    assert_eq!(store.payload(9999).unwrap(), None);
}

#[test]
fn search_filters_by_tool_use_id() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(dir.path());
    let mut a = entry(Kind::Output, "a", Some("one"));
    a.tool_use_id = Some("toolu_a".into());
    let mut b = entry(Kind::Output, "b", Some("two"));
    b.tool_use_id = Some("toolu_b".into());
    let a = s.append(a).unwrap();
    s.append(b).unwrap();
    s.flush().unwrap();
    let f = Filters {
        tool_use_id: Some("toolu_a".into()),
        ..Filters::default()
    };
    let hits = s.search("", &f).unwrap();
    assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), vec![a]);
}

#[test]
fn the_repo_backfill_fills_known_sessions_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let mut rows = Vec::new();
    for (session, repo) in [
        ("s-a", None),
        ("s-a", None),
        ("s-b", None),
        ("s-a", Some("keep")),
    ] {
        let mut e = entry(Kind::Command, "ls", None);
        e.session = Some(session.into());
        e.repo = repo.map(str::to_owned);
        rows.push(store.append(e).unwrap());
    }
    store.flush().unwrap();
    let pairs = vec![("s-a".to_owned(), "repo-1".to_owned())];
    assert_eq!(store.backfill_repos(pairs).unwrap(), 2);
    let repos = |store: &AuditStore| -> Vec<Option<String>> {
        let hits = store.search("", &Filters::default()).unwrap();
        rows.iter()
            .map(|id| hits.iter().find(|h| h.id == *id).unwrap().repo.clone())
            .collect()
    };
    let want = [Some("repo-1"), Some("repo-1"), None, Some("keep")];
    let want: Vec<_> = want.iter().map(|r| r.map(str::to_owned)).collect();
    assert_eq!(repos(&store), want);
    let late = vec![("s-b".to_owned(), "repo-2".to_owned())];
    assert_eq!(store.backfill_repos(late).unwrap(), 0, "it ran once");
    assert_eq!(repos(&store), want);
}

fn plant_raw(conn: &Connection, id: i64, subject: &str, text: &str) {
    let bytes = zstd::bulk::compress(text.as_bytes(), LEVEL).unwrap();
    conn.execute(
        "INSERT INTO audit_payload (bytes, size, sha256, truncated) VALUES (?1, ?2, 'x', 0)",
        params![bytes, i64::try_from(text.len()).unwrap()],
    )
    .unwrap();
    let pid = conn.last_insert_rowid();
    conn.execute(
        "UPDATE audit_event SET payload_ref = ?2, subject = ?3 WHERE id = ?1",
        params![id, pid, subject],
    )
    .unwrap();
    conn.execute("DELETE FROM audit_fts WHERE rowid = ?1", [id])
        .unwrap();
    conn.execute(
        "INSERT INTO audit_fts (rowid, subject, body) VALUES (?1, ?2, ?3)",
        params![id, subject, text],
    )
    .unwrap();
}

#[test]
fn remask_masks_what_older_rules_missed_byte_for_byte_and_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let a = store
        .append(entry(Kind::Output, "cat notes", Some("x")))
        .unwrap();
    let b = store
        .append(entry(Kind::Output, "ls", Some("plain words only")))
        .unwrap();
    store.flush().unwrap();
    let conn = Connection::open(dir.path().join("audit.db")).unwrap();
    let text = "- `TOKEN=qmzr&*Kxtwplo4ve;u31%*`, then toolu_01AcmeBash0000000000001";
    plant_raw(&conn, a, "echo password=hunter22", text);
    let found = |q: &str| store.search(q, &Filters::default()).unwrap().len();
    assert_eq!(found("Kxtwplo4ve"), 1);
    let done = store.remask(Vec::new()).unwrap();
    assert_eq!((done.payloads, done.changed, done.subjects), (3, 1, 1));
    let stored = payload_text(&conn, a).unwrap().unwrap();
    assert_eq!(stored.len(), text.len(), "offsets stay valid");
    assert!(
        !stored.contains("Kxtw") && stored.contains("toolu_01AcmeBash"),
        "{stored}"
    );
    assert_eq!(found("Kxtwplo4ve"), 0);
    assert_eq!(found("hunter22"), 0);
    assert_eq!(found("toolu_01AcmeBash0000000000001"), 1);
    assert_eq!(
        payload_text(&conn, b).unwrap().as_deref(),
        Some("plain words only")
    );
    let again = store.remask(Vec::new()).unwrap();
    assert_eq!((again.changed, again.subjects), (0, 0), "idempotent");
}

#[test]
fn remask_with_vault_values_masks_a_reversed_value_in_an_archived_line() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let a = store.append(entry(Kind::Output, "rev", Some("x"))).unwrap();
    store.flush().unwrap();
    let conn = Connection::open(dir.path().join("audit.db")).unwrap();
    let text = "{\"type\":\"raw\",\"text\":\"6202-ekaf-2retnuh\"}";
    plant_raw(&conn, a, "printenv ACME_TOKEN | rev", text);
    let found = |q: &str| store.search(q, &Filters::default()).unwrap().len();
    assert_eq!(found("2retnuh"), 1);
    let values = vec![("k".to_owned(), "hunter2-fake-2026".to_owned().into())];
    let done = store.remask(values).unwrap();
    assert_eq!(done.changed, 1);
    let stored = payload_text(&conn, a).unwrap().unwrap();
    assert_eq!(stored.len(), text.len(), "offsets stay valid");
    assert!(!stored.contains("ekaf"), "{stored}");
    assert_eq!(found("2retnuh"), 0);
    let values = vec![("k".to_owned(), "hunter2-fake-2026".to_owned().into())];
    let again = store.remask(values).unwrap();
    assert_eq!((again.changed, again.subjects), (0, 0), "idempotent");
}

#[test]
fn a_sent_request_reads_its_body_masks_omitted_and_parts_typed() {
    use crate::audit::{SentHit, SentParts};
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let payload = serde_json::json!({
        "body": "{\"messages\":[]}",
        "hits": [{"rule": "token", "excerpt": "****"}, {"excerpt": "no rule"}],
        "omitted": {"messages": 14, "previous": 3},
        "parts": {"system": 12774, "tools": 5407, "messages": 3876, "cache_end": 16593},
    });
    let req = store
        .append(
            entry(
                Kind::Request,
                "POST /v1/messages",
                Some(&payload.to_string()),
            )
            .with_source(Source::Proxy),
        )
        .unwrap();
    let mut resp = entry(Kind::Response, "200", None).with_source(Source::Proxy);
    resp.parent = Some(req);
    resp.request_id = Some("req_1".into());
    store.append(resp).unwrap();
    store.flush().unwrap();
    let sent = store.sent("s-1", "req_1").unwrap().unwrap();
    assert_eq!(sent.body.as_deref(), Some("{\"messages\":[]}"));
    assert_eq!(
        sent.hits,
        [SentHit {
            rule: "token".into(),
            excerpt: "****".into()
        }]
    );
    assert_eq!(sent.omitted, Some(14));
    assert_eq!(
        sent.parts,
        Some(SentParts {
            system: 12774,
            tools: 5407,
            messages: 3876,
            cached: None,
        }),
        "cache_end is a body offset, not the cached prefix"
    );
    assert_eq!(store.sent("s-1", "req_2").unwrap(), None);
    assert_eq!(
        crate::audit::Sent::of(&serde_json::Value::Null),
        crate::audit::Sent::default()
    );
}

#[test]
fn an_archive_from_a_newer_build_is_refused_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.db");
    drop(AuditStore::open(&path, None).unwrap());
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 6)
        .unwrap();
    let said = AuditStore::open(&path, None).unwrap_err().to_string();
    assert_eq!(
        said,
        "audit store: the audit database is at schema 6, newer than this build understands (5); \
         update Monochrome before opening it"
    );
    let v: i64 = Connection::open(&path)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 6);
}
