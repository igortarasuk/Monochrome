use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use mono_core::domain::{RepoId, SecretApproval, SessionId, ToolId, ToolKind, ToolSecret};
use mono_core::store::{Store, secrets};

use super::*;
use crate::broker::{ApprovalSink, Config, Limits, VaultSlot};
use crate::linear::testserver::serve;
use crate::vault::{Vault, mock};

const TOKEN: &str = "zbx-tok-0123456789";

struct Fixed {
    decision: Decision,
    cards: Mutex<Vec<Card>>,
}

impl ApprovalSink for Fixed {
    fn ask(&self, card: &Card, _timeout: Duration) -> Decision {
        self.cards.lock().unwrap().push(card.clone());
        self.decision
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    db: std::path::PathBuf,
    vault: Arc<Vault>,
    sink: Arc<Fixed>,
    broker: Broker,
}

fn rig(decision: Decision, output: usize) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("m.db");
    let vault = Arc::new(Vault::open(&db, &mock()).unwrap());
    let slot: VaultSlot = Arc::new(OnceLock::new());
    slot.set(vault.clone()).unwrap();
    let sink = Arc::new(Fixed {
        decision,
        cards: Mutex::new(Vec::new()),
    });
    let config = Config {
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        cwd: dir.path().to_owned(),
        limits: Limits {
            output,
            ..Limits::default()
        },
        secret_dir: dir.path().to_owned(),
    };
    let broker = Broker::new(slot, sink.clone(), config);
    Rig {
        _dir: dir,
        db,
        vault,
        sink,
        broker,
    }
}

impl Rig {
    fn asked(&self) -> usize {
        self.sink.cards.lock().unwrap().len()
    }

    fn rows(&self, name: &str) -> Vec<mono_core::domain::SecretAudit> {
        let store = Store::open(&self.db).unwrap();
        let s = secrets::get_by_name(store.conn(), name).unwrap().unwrap();
        secrets::audit_for(store.conn(), s.id).unwrap()
    }
}

fn base(endpoint: &str) -> String {
    endpoint.trim_end_matches("/graphql").to_owned()
}

fn request(target: &str, secret: bool, method: &str, path: &str) -> CallRequest {
    CallRequest {
        tool: Tool {
            id: ToolId::new(),
            repo: RepoId::new(),
            name: "zabbix".into(),
            kind: ToolKind::HttpApi,
            target: target.into(),
            args: Vec::new(),
            secrets: if secret {
                vec![ToolSecret {
                    name: "zbx".into(),
                    var: "Authorization".into(),
                    env: false,
                }]
            } else {
                Vec::new()
            },
            enabled: true,
            rpc_reads: None,
        },
        method: method.into(),
        path: path.into(),
        body: None,
    }
}

fn caller() -> Caller {
    Caller {
        session: Some(SessionId::new()),
        repo: None,
        cwd: None,
        profile: None,
    }
}

#[test]
fn a_read_sends_the_header_and_masks_the_value_in_the_reply() {
    let r = rig(Decision::Refused, 64 * 1024);
    r.vault
        .set("zbx", TOKEN, Vec::new(), SecretApproval::Allow)
        .unwrap();
    let echo = format!("{{\"result\":\"{TOKEN}\",\"ok\":true}}");
    let server = serve(vec![(200, echo.into_bytes())]);
    let req = request(&base(&server.endpoint), true, "get", "/api_jsonrpc.php");
    let out = r.broker.call(&req, &caller()).unwrap();
    assert_eq!(out.status, 200);
    assert_eq!(out.body, "{\"result\":\"[redacted]\",\"ok\":true}");
    assert!(!out.truncated);
    assert_eq!(r.asked(), 0);
    let seen = server.finish();
    assert!(seen[0].starts_with("GET /api_jsonrpc.php"), "{}", seen[0]);
    assert!(
        seen[0]
            .to_ascii_lowercase()
            .contains(&format!("authorization: {TOKEN}").to_ascii_lowercase())
    );
    let rows = r.rows("zbx");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].exit_code, Some(200));
    assert!(!rows[0].argv.as_deref().unwrap_or_default().contains(TOKEN));
}

#[test]
fn a_write_asks_even_under_allow_and_a_refusal_sends_nothing() {
    let r = rig(Decision::Refused, 64 * 1024);
    r.vault
        .set("zbx", TOKEN, Vec::new(), SecretApproval::Allow)
        .unwrap();
    let req = request("https://zabbix.example.com", true, "POST", "/x");
    let err = r.broker.call(&req, &caller()).unwrap_err();
    assert!(matches!(err, Error::Denied(Denial::Refused)), "{err}");
    assert_eq!(r.asked(), 1);
    let card = r.sink.cards.lock().unwrap()[0].clone();
    assert_eq!(card.argv, ["POST", "https://zabbix.example.com/x"]);
    assert_eq!(card.env_var.as_deref(), Some("Authorization"));
}

#[test]
fn a_secretless_tool_reads_freely_and_asks_for_a_write() {
    let r = rig(Decision::Approved, 64 * 1024);
    let server = serve(vec![(204, Vec::new()), (200, b"gone".to_vec())]);
    let target = base(&server.endpoint);
    let read = r
        .broker
        .call(&request(&target, false, "HEAD", "/up"), &caller())
        .unwrap();
    assert_eq!(read.status, 204);
    assert_eq!(r.asked(), 0);
    let mut write = request(&target, false, "DELETE", "/host/1");
    write.body = Some("{}".into());
    let out = r.broker.call(&write, &caller()).unwrap();
    assert_eq!((out.status, out.body.as_str()), (200, "gone"));
    assert_eq!(r.asked(), 1);
    assert_eq!(r.sink.cards.lock().unwrap()[0].secret, "tool zabbix");
    let seen = server.finish();
    assert!(seen[1].starts_with("DELETE /host/1"));
    assert!(
        seen[1]
            .to_ascii_lowercase()
            .contains("content-type: application/json")
    );
}

#[test]
fn scope_shape_and_kind_are_checked_before_anything_is_sent() {
    let r = rig(Decision::Approved, 64 * 1024);
    let other = RepoId::new();
    r.vault
        .set("zbx", TOKEN, vec![other], SecretApproval::Allow)
        .unwrap();
    let target = "https://zabbix.example.com";
    let scoped = r.broker.call(&request(target, true, "GET", "/"), &caller());
    assert!(matches!(scoped, Err(Error::Unknown)));
    let bad_path = r
        .broker
        .call(&request(target, false, "GET", "../x"), &caller());
    assert!(matches!(bad_path, Err(Error::Invalid(_))));
    let bad_verb = r
        .broker
        .call(&request(target, false, "TRACE", "/"), &caller());
    assert!(matches!(bad_verb, Err(Error::Invalid(_))));
    let mut mcp = request(target, false, "GET", "/");
    mcp.tool.kind = ToolKind::McpHttp;
    assert!(matches!(
        r.broker.call(&mcp, &caller()),
        Err(Error::Invalid(_))
    ));
    assert_eq!(r.asked(), 0);
}

#[test]
fn a_long_reply_is_cut_at_the_cap() {
    let r = rig(Decision::Approved, 16);
    let server = serve(vec![(200, vec![b'a'; 10_000])]);
    let req = request(&base(&server.endpoint), false, "GET", "/big");
    let out = r.broker.call(&req, &caller()).unwrap();
    assert_eq!(out.body.len(), 16);
    assert!(out.truncated);
    server.finish();
}

#[test]
fn a_write_card_shows_the_masked_body_cut_at_the_cap() {
    let r = rig(Decision::Refused, 64 * 1024);
    let mut req = request("https://zabbix.example.com", false, "POST", "/api");
    let token = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
    req.body = Some(format!(r#"{{"method":"host.delete","auth":"{token}"}}"#));
    assert!(r.broker.call(&req, &caller()).is_err());
    let card = r.sink.cards.lock().unwrap()[0].clone();
    assert_eq!(card.argv.len(), 4);
    assert_eq!(card.argv[2], "methods: host.delete ×1");
    assert!(card.argv[3].starts_with("body: {\"method\":\"host.delete\""));
    assert!(!card.argv[3].contains(token));
    let long = card_body(&"é".repeat(CARD_BODY));
    assert!(
        long.ends_with(&format!("… ({CARD_BODY} bytes not shown)")),
        "{long}"
    );
}

#[test]
fn a_json_rpc_read_runs_under_policy_and_a_write_asks_with_its_body() {
    let r = rig(Decision::Refused, 64 * 1024);
    r.vault
        .set("zbx", TOKEN, Vec::new(), SecretApproval::Allow)
        .unwrap();
    let server = serve(vec![(200, br#"{"result":[]}"#.to_vec())]);
    let mut req = request(&base(&server.endpoint), true, "POST", "/api_jsonrpc.php");
    req.tool.rpc_reads = Some(vec!["*.get".into(), "apiinfo.version".into()]);
    req.body = Some(r#"{"jsonrpc":"2.0","method":"host.get","params":{},"id":1}"#.into());
    let out = r.broker.call(&req, &caller()).unwrap();
    assert_eq!(out.status, 200);
    assert_eq!(r.asked(), 0, "a read method needs no card under allow");
    server.finish();
    req.body = Some(r#"{"jsonrpc":"2.0","method":"host.delete","params":["1"],"id":2}"#.into());
    assert!(matches!(
        r.broker.call(&req, &caller()),
        Err(Error::Denied(Denial::Refused))
    ));
    let card = r.sink.cards.lock().unwrap()[0].clone();
    assert_eq!(card.argv[2], "methods: host.delete ×1");
    assert!(card.argv[3].contains("host.delete"));
}
