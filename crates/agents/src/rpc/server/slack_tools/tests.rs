use std::path::PathBuf;
use std::sync::Mutex;

use mono_core::domain::SessionId;
use mono_core::store::{Store, secrets};
use serde_json::json;

use super::*;
use crate::broker::Card;
use crate::linear::testserver::serve;
use crate::rpc::proto::code;
use crate::rpc::server::caller;

const TOKEN: &str = "xoxp-0000000000-test-token";
const MESSAGE: &str = "https://acme.slack.com/archives/C024BE91L/p1733900000000100";

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/slack");
    std::fs::read(format!("{dir}/{name}")).unwrap()
}

struct Answer {
    decision: Decision,
    seen: Mutex<Vec<PostCard>>,
}

impl ApprovalSink for Answer {
    fn ask(&self, _card: &Card, _timeout: Duration) -> Decision {
        Decision::Unavailable
    }

    fn ask_post(&self, card: &PostCard, _timeout: Duration) -> Decision {
        self.seen.lock().unwrap().push(card.clone());
        self.decision
    }
}

fn state(endpoint: &str, token: Option<&str>, decision: Decision) -> (Arc<State>, Arc<Answer>) {
    let store = Store::open_in_memory().unwrap();
    if let Some(t) = token {
        secrets::set_value(store.conn(), slack::TOKEN_NAME, t).unwrap();
    }
    let answer = Arc::new(Answer {
        decision,
        seen: Mutex::new(Vec::new()),
    });
    let state = Arc::new(State {
        store: Arc::new(std::sync::Mutex::new(store)),
        git: mono_git::run::Git::new(PathBuf::from("/bin/false")),
        bus: mono_core::events::Bus::new(),
        broker: None,
        audit: None,
        gate: None,
        embedder: crate::embed::Shared::default(),
        diagnostics: None,
        linear: None,
        slack: Some(SlackAccess {
            endpoint: endpoint.trim_end_matches("/graphql").to_owned(),
            asks: answer.clone(),
            timeout: Duration::from_secs(1),
        }),
    });
    (state, answer)
}

fn params(v: Value) -> Map<String, Value> {
    serde_json::from_value(v).unwrap()
}

#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
#[tokio::test(flavor = "multi_thread")]
async fn a_read_needs_the_vault_token_and_then_returns_the_thread() {
    let (none, _) = state("https://slack.com/api", None, Decision::Refused);
    let e = read(&none, &params(json!({"link": MESSAGE})))
        .await
        .unwrap_err();
    assert_eq!(e.code, code::REFUSED);
    assert!(e.message.contains(slack::TOKEN_NAME), "{}", e.message);
    let server = serve(vec![
        (200, fixture("replies.json")),
        (200, fixture("user_a.json")),
        (200, fixture("user_b.json")),
    ]);
    let (s, _) = state(&server.endpoint, Some(TOKEN), Decision::Refused);
    let got = read(&s, &params(json!({"link": MESSAGE}))).await.unwrap();
    assert_eq!(got["messages"][2]["text"], "ClickHouse prod, read only");
    assert_eq!(got["messages"][0]["author"], "acme-dev");
    assert!(!got.to_string().contains(TOKEN));
    server.finish();
    let bad = read(&s, &params(json!({"link": "https://example.com/x"}))).await;
    assert_eq!(bad.unwrap_err().code, code::INVALID_PARAMS);
}

#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
#[tokio::test(flavor = "multi_thread")]
async fn a_post_shows_its_exact_text_and_goes_out_only_when_approved() {
    let session = SessionId::new();
    let mut p = params(json!({
        "link": MESSAGE,
        "text": "Done: read only on analytics",
        "session": session,
    }));
    let who = caller::proven("slack.post", &mut p);
    let silent = serve(Vec::new());
    let (s, answer) = state(&silent.endpoint, Some(TOKEN), Decision::Refused);
    let e = post(&s, who, &p).await.unwrap_err();
    assert_eq!(e.message, format!("refused: {REFUSED}"));
    assert_eq!(
        silent.finish().len(),
        0,
        "nothing reaches Slack on a refusal"
    );
    let card = answer.seen.lock().unwrap()[0].clone();
    assert_eq!(card.text, "Done: read only on analytics");
    assert_eq!(card.session, Some(session));
    assert_eq!(
        card.place,
        "channel C024BE91L, reply in the thread of 1733900000.000100"
    );
    for (decision, why) in [
        (Decision::TimedOut, NO_ANSWER),
        (Decision::Unshown, NOT_ASKED),
    ] {
        let quiet = serve(Vec::new());
        let (s, _) = state(&quiet.endpoint, Some(TOKEN), decision);
        let e = post(&s, who, &p).await.unwrap_err();
        assert_eq!(e.message, format!("refused: {why}"));
        assert!(quiet.finish().is_empty());
    }
    let server = serve(vec![(200, fixture("posted.json"))]);
    let (s, _) = state(&server.endpoint, Some(TOKEN), Decision::Approved);
    let posted = post(&s, who, &p).await.unwrap();
    assert_eq!(posted["ts"], "1733900300.000400");
    assert_eq!(server.finish().len(), 1);
    let empty = params(json!({"link": MESSAGE, "text": "  "}));
    let e = post(&s, who, &empty).await.unwrap_err();
    assert_eq!(e.code, code::INVALID_PARAMS);
}
