use std::io::Write as _;

use hyper::header::{HeaderMap, HeaderName, HeaderValue};
use mono_core::redact::{Match, Rule, builtin_rules};

use super::*;
use crate::proxy::rewrite::tests::fixture;

pub(crate) fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    enc.write_all(bytes).unwrap_or_default();
    enc.finish().unwrap_or_default()
}

fn captured_names() -> Vec<String> {
    let text = String::from_utf8(fixture("headers.txt")).unwrap_or_default();
    text.lines()
        .skip(1)
        .take_while(|l| !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

#[test]
fn credential_values_are_masked_and_the_rest_kept_in_order() {
    let mut map = HeaderMap::new();
    for name in captured_names() {
        let n = HeaderName::from_bytes(name.as_bytes()).unwrap_or(hyper::header::ACCEPT);
        map.append(n, HeaderValue::from_static("acme-token-value-1"));
    }
    let got = headers(&map);
    assert_eq!(got.len(), captured_names().len());
    let auth: Vec<&(String, String)> = got.iter().filter(|(k, _)| k == "authorization").collect();
    assert_eq!(auth, [&("authorization".to_owned(), "*".repeat(32))]);
    let plain = got.iter().find(|(k, _)| k == "user-agent");
    assert_eq!(plain.map(|p| p.1.as_str()), Some("acme-token-value-1"));
    assert!(credential("X-Api-Key") && credential("anthropic-auth-x") && !credential("accept"));
}

#[test]
fn gzip_deflate_and_identity_decode_and_others_do_not() {
    let sse = fixture("sse-tools.bin");
    assert_eq!(decode(&gzip(&sse), Some("gzip")).as_deref(), Some(&sse[..]));
    assert_eq!(decode(&sse, None).as_deref(), Some(&sse[..]));
    assert_eq!(decode(&sse, Some("identity")).as_deref(), Some(&sse[..]));
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&sse).unwrap_or_default();
    let zipped = z.finish().unwrap_or_default();
    assert_eq!(decode(&zipped, Some("deflate")).as_deref(), Some(&sse[..]));
    assert_eq!(decode(&sse, Some("br")), None);
    let cut = gzip(&sse);
    let half = decode(&cut[..cut.len() / 2], Some("gzip")).unwrap_or_default();
    assert!(!half.is_empty() && sse.starts_with(&half));
    assert_eq!(decode(b"not gzip", Some("gzip")), None);
}

#[test]
fn a_response_row_carries_its_tool_calls_and_hits() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let store =
        AuditStore::open(&dir.path().join("audit.db"), None).unwrap_or_else(|e| panic!("{e}"));
    let mut rules = builtin_rules();
    rules.insert(0, Rule::new("acme", Match::Literal("note.txt".into())));
    let rules = Rules::compile(&rules, &[]).unwrap_or_else(|e| panic!("{e}"));
    let who = Who {
        session: "s-1",
        repo: Some("r-1"),
    };
    let sse = fixture("sse-tools.bin");
    let got = Got {
        status: 200,
        headers: Vec::new(),
        encoding: Some("gzip".into()),
        request_id: Some("req_acme".into()),
        kept: gzip(&sse),
        total: 99,
        failed: None,
    };
    let id = response(Some(&store), &who, None, got, &rules).unwrap_or_default();
    store.flush().unwrap_or_else(|e| panic!("{e}"));
    let detail = store
        .detail(id)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("no row"));
    assert_eq!(
        (detail.hit.kind.as_str(), detail.hit.outcome.as_str()),
        ("response", "status:200")
    );
    let payload = detail.payload.unwrap_or_default();
    assert!(
        !payload.contains("note.txt"),
        "split across deltas: {payload}"
    );
    let v: Value = serde_json::from_str(&payload).unwrap_or_default();
    assert_eq!(v["raw_omitted"], true);
    assert!(v["body"].is_null());
    assert_eq!(
        stored_texts(&payload),
        ["Running echo and reading ********."]
    );
    let hits = store
        .search(
            "",
            &crate::audit::Filters {
                kind: Some("redaction".into()),
                ..crate::audit::Filters::default()
            },
        )
        .unwrap_or_default();
    assert!(!hits.is_empty() && hits.iter().all(|h| h.parent == Some(id)));
    assert!(stored_texts("{}").is_empty());
    let mut call = Entry::new(Kind::Command, "agent", "[\"echo\",\"hello\"]", "allowed")
        .with_source(Source::PreHook);
    call.session = Some("s-1".into());
    call.tool_use_id = Some("toolu_01AcmeBash0000000000001".into());
    let call = store.append(call).unwrap_or_default();
    store.flush().unwrap_or_else(|e| panic!("{e}"));
    let why = store
        .why(call)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("no why"));
    assert_eq!(
        (why.response, why.tool.as_str(), why.inferred),
        (id, "Bash", false)
    );
    assert!(why.input.contains("echo hello"));
    assert_eq!(why.text, ["Running echo and reading ********."]);
}

#[test]
fn a_failure_row_names_why_without_a_body() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let store =
        AuditStore::open(&dir.path().join("audit.db"), None).unwrap_or_else(|e| panic!("{e}"));
    let who = Who {
        session: "s-1",
        repo: None,
    };
    let id = failure(Some(&store), &who, None, "cannot connect").unwrap_or_default();
    store.flush().unwrap_or_else(|e| panic!("{e}"));
    let d = store
        .detail(id)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("no row"));
    assert_eq!(d.hit.outcome, "error");
    assert!(d.payload.unwrap_or_default().contains("cannot connect"));
    assert_eq!(failure(None, &who, None, "x"), None);
}

#[test]
fn a_raw_stream_is_kept_when_masking_it_leaves_no_secret() {
    let dir = tempfile::tempdir().unwrap();
    let store = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let mut rules = builtin_rules();
    rules.insert(0, Rule::new("bash", Match::Literal("\"Bash\"".into())));
    let rules = Rules::compile(&rules, &[]).unwrap();
    let who = Who {
        session: "s-1",
        repo: None,
    };
    let got = Got {
        status: 200,
        headers: Vec::new(),
        encoding: None,
        request_id: None,
        kept: fixture("sse-tools.bin"),
        total: 1,
        failed: None,
    };
    let id = response(Some(&store), &who, None, got, &rules).unwrap();
    store.flush().unwrap();
    let payload = store.detail(id).unwrap().unwrap().payload.unwrap();
    let v: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(v["raw_omitted"], false);
    let body = v["body"].as_str().unwrap();
    assert!(body.contains("event: message_start") && !body.contains("\"Bash\""));
}

#[test]
fn a_session_trace_holds_the_answer_model_tokens_and_the_calls_it_asked_for() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let store =
        AuditStore::open(&dir.path().join("audit.db"), None).unwrap_or_else(|e| panic!("{e}"));
    let rules = Rules::compile(&builtin_rules(), &[]).unwrap_or_else(|e| panic!("{e}"));
    let who = Who {
        session: "s-1",
        repo: None,
    };
    let got = Got {
        status: 200,
        headers: Vec::new(),
        encoding: None,
        request_id: None,
        kept: fixture("sse-tools.bin"),
        total: 1,
        failed: None,
    };
    let answer = response(Some(&store), &who, None, got, &rules).unwrap_or_default();
    let mut call = Entry::new(Kind::ToolCall, "agent", "Bash", "allowed");
    call.session = Some("s-1".into());
    call.tool_use_id = Some("toolu_01AcmeBash0000000000001".into());
    let call = store.append(call).unwrap_or_default();
    let mut other = Entry::new(Kind::Text, "agent", "text", "allowed");
    other.session = Some("s-2".into());
    store.append(other).unwrap_or_default();
    store.flush().unwrap_or_else(|e| panic!("{e}"));
    let rows = store.trace("s-1").unwrap_or_default();
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    assert_eq!(ids, [answer, call]);
    assert_eq!(rows[0].model.as_deref(), Some("claude-fable-5-1"));
    assert_eq!(rows[0].tokens, Some(2 + 12454 + 209));
    assert_eq!(rows[1].asked_by, Some(answer));
    assert_eq!(rows[0].asked_by, None);
}

#[test]
fn the_latest_session_is_the_newest_agent_row_not_the_engineer() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let store =
        AuditStore::open(&dir.path().join("audit.db"), None).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(store.latest_session().unwrap_or_default(), None);
    for s in ["s-1", "s-2"] {
        let mut e = Entry::new(Kind::Text, "agent", "text", "allowed");
        e.session = Some(s.into());
        store.append(e).unwrap_or_default();
    }
    store
        .append(Entry::new(
            Kind::Command,
            "engineer",
            "[\"git\"]",
            "allowed",
        ))
        .unwrap_or_default();
    store.flush().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        store.latest_session().unwrap_or_default().as_deref(),
        Some("s-2")
    );
}

fn open_store() -> (tempfile::TempDir, AuditStore) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let store =
        AuditStore::open(&dir.path().join("audit.db"), None).unwrap_or_else(|e| panic!("{e}"));
    (dir, store)
}

#[test]
fn a_response_payload_splits_its_tokens_into_four_counts() {
    let (_dir, store) = open_store();
    let rules = Rules::compile(&builtin_rules(), &[]).unwrap_or_else(|e| panic!("{e}"));
    let who = Who {
        session: "s-1",
        repo: None,
    };
    let got = Got {
        status: 200,
        headers: Vec::new(),
        encoding: None,
        request_id: None,
        kept: fixture("sse-tools.bin"),
        total: 1,
        failed: None,
    };
    let id = response(Some(&store), &who, None, got, &rules).unwrap_or_default();
    store.flush().unwrap_or_else(|e| panic!("{e}"));
    let detail = store
        .detail(id)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("no row"));
    let v: Value = serde_json::from_str(&detail.payload.unwrap_or_default()).unwrap_or_default();
    assert_eq!(
        v["usage"],
        serde_json::json!({"input": 2, "cache_read": 0, "cache_write": 12454, "output": 209})
    );
}

#[test]
fn a_request_payload_carries_the_parts_of_its_body() {
    let (_dir, store) = open_store();
    let who = Who {
        session: "s-1",
        repo: None,
    };
    let body = fixture("messages-tools.json");
    let parts = crate::proxy::parts::of(&body);
    let sent = Sent {
        method: "POST",
        path: "/v1/messages",
        headers: Vec::new(),
        body: None,
        hits: &[],
        omitted: None,
        size: body.len(),
        outcome: "allowed",
        rule: None,
        thinking_unmasked: 0,
        parts,
    };
    let id = request(Some(&store), &who, &sent).unwrap_or_default();
    store.flush().unwrap_or_else(|e| panic!("{e}"));
    let detail = store
        .detail(id)
        .unwrap_or_default()
        .unwrap_or_else(|| panic!("no row"));
    let v: Value = serde_json::from_str(&detail.payload.unwrap_or_default()).unwrap_or_default();
    assert_eq!(v["parts"]["system"], 12_774);
    assert_eq!(v["parts"]["tools"], 5_407);
    assert_eq!(v["parts"]["messages"], 3_867);
    assert!(v["parts"]["cache_end"].as_u64().is_some());
    assert_eq!(v["parts"]["cached"], 18_181, "tools and system, R-1");
}
