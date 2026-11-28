#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mono_core::domain::{Stage, Task, TaskId, TaskSource};
use mono_core::events::Bus;
use mono_core::store::{Store, tasks};
use mono_git::run::Git;
use rmcp::ServiceExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::oneshot;

use super::server::{
    GitState, McpServer, TaskStage, into_result, params_value, reveal_result, tool_name,
    tools_match_methods, with_session,
};
use crate::rpc::client::ClientError;
use crate::rpc::proto::{METHODS, RpcError};
use crate::rpc::server::{Config, Limits, Server};

const WAIT: Duration = Duration::from_secs(20);

struct Rig {
    _dir: Option<tempfile::TempDir>,
    stop: Option<oneshot::Sender<()>>,
    reader: BufReader<ReadHalf<DuplexStream>>,
    writer: WriteHalf<DuplexStream>,
    next: u64,
}

impl Rig {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("monochrome.sock");
        let store = Store::open_in_memory().unwrap();
        tasks::insert(
            store.conn(),
            &Task {
                id: TaskId::new(),
                parent: None,
                source: TaskSource::Local,
                title: "Acme root".into(),
                purpose: String::new(),
                stage: Stage::Doing,
                tags: vec![],
                blocked_by: vec![],
            },
        )
        .unwrap();
        let server = Server::bind(Config {
            socket: socket.clone(),
            store: Arc::new(Mutex::new(store)),
            git: Git::locate().unwrap(),
            bus: Bus::new(),
            limits: Limits::default(),
            broker: None,
            audit: None,
            gate: None,
        })
        .unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        tokio::spawn(server.run(async {
            let _ = stopped.await;
        }));
        Self::pipe(McpServer::new(socket, WAIT), Some(dir), Some(stop)).await
    }

    async fn pipe(
        mcp: McpServer,
        dir: Option<tempfile::TempDir>,
        stop: Option<oneshot::Sender<()>>,
    ) -> Self {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            let running = mcp.serve(server_io).await.unwrap();
            let _ = running.waiting().await;
        });
        let (r, writer) = tokio::io::split(client_io);
        let mut rig = Rig {
            _dir: dir,
            stop,
            reader: BufReader::new(r),
            writer,
            next: 1,
        };
        let init = rig
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "acme-test", "version": "0"}
                }),
            )
            .await;
        assert!(
            init["result"]["capabilities"]["tools"].is_object(),
            "{init}"
        );
        let told = init["result"]["instructions"].as_str().unwrap_or_default();
        assert!(
            told.contains("secret_list") && told.contains("secret_run") && told.contains("as_file"),
            "the model learns broker-run: {init}"
        );
        rig.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        rig
    }

    async fn send(&mut self, message: &Value) {
        let mut line = message.to_string().into_bytes();
        line.push(b'\n');
        self.writer.write_all(&line).await.unwrap();
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        loop {
            let mut line = String::new();
            let n = tokio::time::timeout(WAIT, self.reader.read_line(&mut line))
                .await
                .unwrap()
                .unwrap();
            assert!(n > 0, "the server closed the pipe");
            let reply: Value = serde_json::from_str(&line).unwrap();
            if reply["id"] == json!(id) {
                return reply;
            }
        }
    }

    async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let reply = self
            .request("tools/call", json!({"name": tool, "arguments": arguments}))
            .await;
        reply["result"].clone()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

fn text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_flag_of_a_tool_says_what_it_does() {
    let mut rig = Rig::new().await;
    let reply = rig.request("tools/list", json!({})).await;
    let mut flags = 0;
    for t in reply["result"]["tools"].as_array().unwrap() {
        let Some(props) = t["inputSchema"]["properties"].as_object() else {
            continue;
        };
        for (name, p) in props {
            if p["type"] == "boolean" {
                flags += 1;
                let said = p["description"].as_str().unwrap_or("");
                assert!(!said.trim().is_empty(), "{}.{name} says nothing", t["name"]);
            }
        }
    }
    assert!(flags >= 1, "secret_run has as_file");
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_list_names_every_method_with_a_description_and_schema() {
    let mut rig = Rig::new().await;
    let reply = rig.request("tools/list", json!({})).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let mut names: Vec<String> = tools
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    let mut want: Vec<String> = METHODS.iter().map(|m| tool_name(m.name)).collect();
    want.sort();
    assert_eq!(names, want);
    for t in tools {
        assert!(!t["description"].as_str().unwrap().is_empty(), "{t}");
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
    }
    let run = tools.iter().find(|t| t["name"] == "secret_run").unwrap();
    let said = run["description"].as_str().unwrap();
    assert!(
        said.contains("Shells and inline interpreters in argv are refused unless the secret allows them; pass the binary and its arguments directly."),
        "{said}"
    );
    assert_eq!(
        run["inputSchema"]["properties"]["as_file"]["type"], "boolean",
        "{run}"
    );
    let file = run["inputSchema"]["properties"]["as_file"]["description"].as_str();
    assert!(
        file.is_some_and(|d| d.contains("private 0600 file")),
        "{run}"
    );
    assert_eq!(
        run["inputSchema"]["required"],
        json!(["name", "env_var", "argv"])
    );
    let stage = tools.iter().find(|t| t["name"] == "task_stage").unwrap();
    assert_eq!(
        stage["inputSchema"]["required"],
        json!(["workstream", "stage"])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn task_list_returns_the_stored_task_as_content() {
    let mut rig = Rig::new().await;
    let result = rig.call("task_list", json!({})).await;
    assert_ne!(result["isError"], json!(true), "{result}");
    let tasks: Value = serde_json::from_str(&text(&result)).unwrap();
    assert_eq!(tasks[0]["title"], "Acme root");
    let version = rig.call("version", json!({})).await;
    assert_ne!(version["isError"], json!(true), "{version}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_not_implemented_tool_is_a_tool_error_not_a_transport_error() {
    let mut rig = Rig::new().await;
    let reply = rig
        .request(
            "tools/call",
            json!({"name": "infra_check", "arguments": {"id": TaskId::new()}}),
        )
        .await;
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
    assert!(text(&reply["result"]).contains("not implemented"));
    let secret = rig
        .call(
            "secret_run",
            json!({"name": "acme-token", "env_var": "TOKEN", "argv": ["true"]}),
        )
        .await;
    assert_eq!(secret["isError"], json!(true));
    assert!(!text(&secret).contains("acme-token"));
}

#[tokio::test(flavor = "multi_thread")]
async fn parameter_errors_name_the_field_and_never_the_value() {
    let mut rig = Rig::new().await;
    let bad = rig.call("task_get", json!({"id": "not-a-uuid-1234"})).await;
    assert_eq!(bad["isError"], json!(true), "{bad}");
    assert!(text(&bad).contains("`id`"), "{}", text(&bad));
    assert!(!text(&bad).contains("not-a-uuid-1234"));
    let typed = rig.call("git_state", json!({"repo": 98_765})).await;
    assert_eq!(typed["isError"], json!(true), "{typed}");
    assert!(text(&typed).contains("`repo`") && !text(&typed).contains("98765"));
    let unknown = rig
        .call("git_state", json!({"repo": "/x", "extra-secret-key": 1}))
        .await;
    assert_eq!(unknown["isError"], json!(true), "{unknown}");
    assert!(
        text(&unknown).contains("unknown parameter"),
        "{}",
        text(&unknown)
    );
    let missing = rig.call("task_stage", json!({"stage": "review"})).await;
    assert!(text(&missing).contains("`workstream`"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_from_the_app_is_a_tool_error() {
    let mut rig = Rig::new().await;
    let refused = rig
        .call("git_state", json!({"repo": "relative/path"}))
        .await;
    assert_eq!(refused["isError"], json!(true), "{refused}");
    assert!(!text(&refused).contains("relative/path"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_is_gone_is_a_tool_error_naming_the_socket() {
    let gone = McpServer::new(PathBuf::from("/nonexistent/acme.sock"), WAIT);
    let mut rig = Rig::pipe(gone, None, None).await;
    let result = rig.call("task_list", json!({})).await;
    assert_eq!(result["isError"], json!(true), "{result}");
    assert_eq!(text(&result), "monochrome is not running");
}

#[test]
fn tools_match_methods_holds() {
    assert_eq!(tools_match_methods(), Ok(()));
}

#[test]
fn a_parameter_a_tool_offers_but_the_table_lacks_is_drift() {
    let method = METHODS.iter().find(|m| m.name == "note.write").unwrap();
    let schema = |props: &[&str]| {
        let properties: serde_json::Map<String, Value> =
            props.iter().map(|p| ((*p).to_owned(), json!({}))).collect();
        let Value::Object(map) = json!({"properties": properties, "required": ["kind", "text"]})
        else {
            unreachable!()
        };
        map
    };
    let all = ["kind", "text", "paths", "audience"];
    assert_eq!(
        super::server::parameters_differ(method, &schema(&all)),
        None
    );
    let extra = ["kind", "text", "paths", "audience", "invented"];
    let drift = super::server::parameters_differ(method, &schema(&extra)).unwrap();
    assert!(drift.contains("invented"), "{drift}");
    let lacking = super::server::parameters_differ(method, &schema(&["kind", "text"])).unwrap();
    assert!(lacking.contains("audience"), "{lacking}");
}

#[test]
fn skill_propose_and_note_write_declare_the_audience_their_tools_offer() {
    for name in ["skill.propose", "note.write"] {
        let method = METHODS.iter().find(|m| m.name == name).unwrap();
        let audience = method.params.iter().find(|p| p.name == "audience").unwrap();
        assert!(!audience.required, "{name}");
    }
}

#[test]
fn tool_names_replace_dots_with_underscores() {
    assert_eq!(tool_name("task.create_child"), "task_create_child");
    assert_eq!(tool_name("version"), "version");
}

#[test]
fn params_value_drops_absent_options() {
    let with = TaskStage {
        workstream: "w".into(),
        stage: "review".into(),
        note: Some("n".into()),
    };
    let without = TaskStage { note: None, ..with };
    assert_eq!(
        params_value(&without),
        json!({"workstream": "w", "stage": "review"})
    );
    assert_eq!(
        params_value(&GitState { repo: "r".into() }),
        json!({"repo": "r"})
    );
}

#[test]
fn outcomes_become_content_or_tool_errors() {
    let ok = serde_json::to_value(into_result(Ok(json!({"a": 1})))).unwrap();
    assert_ne!(ok["isError"], json!(true));
    assert_eq!(text(&ok), r#"{"a":1}"#);
    let refused =
        serde_json::to_value(into_result(Err(ClientError::Rpc(RpcError::refused("no"))))).unwrap();
    assert_eq!(refused["isError"], json!(true));
    assert_eq!(text(&refused), "refused: no");
    let io = serde_json::to_value(into_result(Err(ClientError::Protocol("x".into())))).unwrap();
    assert_eq!(io["isError"], json!(true));
    assert!(!text(&io).contains('x'), "transport detail is not echoed");
}

#[test]
fn with_session_sets_ours_and_drops_any_sent() {
    let proof = crate::broker::proof::Proof::new("ours".into());
    let sent = json!({"name": "n", "session": "theirs", "token": "theirs"});
    assert_eq!(
        with_session(sent.clone(), Some("ours"), Some(&proof)),
        json!({"name": "n", "session": "ours", "token": "ours"})
    );
    assert_eq!(
        with_session(sent.clone(), Some("ours"), None),
        json!({"name": "n", "session": "ours"})
    );
    assert_eq!(with_session(sent, None, None), json!({"name": "n"}));
    assert_eq!(with_session(json!(1), Some("ours"), None), json!(1));
}

const VALUE: &str = "tok-0123456789-value";

fn secret_app(dir: &std::path::Path) -> (PathBuf, String, oneshot::Sender<()>) {
    use mono_core::domain::{
        Repo, RepoId, RepoMeta, SecretApproval, Session, SessionId, Workstream, WorkstreamId,
    };
    use mono_core::store::{repos, sessions, workstreams};
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let repo = Repo {
        id: RepoId::new(),
        path: dir.to_owned(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(c, &repo).unwrap();
    let task = TaskId::new();
    tasks::insert(
        c,
        &Task {
            id: task,
            parent: None,
            source: TaskSource::Local,
            title: "Acme".into(),
            purpose: String::new(),
            stage: Stage::Doing,
            tags: vec![],
            blocked_by: vec![],
        },
    )
    .unwrap();
    let ws = Workstream {
        id: WorkstreamId::new(),
        task,
        repo: repo.id,
        branch: "eng-1".into(),
        merge_request: None,
        stage: Stage::Doing,
    };
    workstreams::insert(c, &ws).unwrap();
    let session = Session {
        id: SessionId::new(),
        workstream: Some(ws.id),
        harness: "claude".into(),
        model: "acme-model".into(),
        started_at: time::OffsetDateTime::UNIX_EPOCH,
        ended_at: None,
        transcript_path: PathBuf::new(),
    };
    sessions::insert(c, &session).unwrap();
    let vault = crate::vault::Vault::open(&dir.join("secrets.db"), &crate::vault::mock()).unwrap();
    vault
        .set(
            "acme-token",
            VALUE,
            vec![repo.id],
            SecretApproval::AlwaysAsk,
        )
        .unwrap();
    let slot: crate::broker::VaultSlot = Arc::new(std::sync::OnceLock::new());
    slot.set(Arc::new(vault)).unwrap();
    let (sink, asks) = crate::broker::ChannelSink::new();
    std::thread::spawn(move || asks.into_iter().for_each(|a| a.answer(true)));
    let broker = crate::broker::Broker::new(
        slot,
        Arc::new(sink),
        crate::broker::Config {
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            cwd: dir.to_owned(),
            limits: crate::broker::Limits::default(),
            secret_dir: dir.to_owned(),
        },
    );
    let socket = dir.join("monochrome.sock");
    let server = Server::bind(Config {
        socket: socket.clone(),
        store: Arc::new(Mutex::new(store)),
        git: Git::locate().unwrap(),
        bus: Bus::new(),
        limits: Limits::default(),
        broker: Some(Arc::new(broker)),
        audit: None,
        gate: None,
    })
    .unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    tokio::spawn(server.run(async {
        let _ = stopped.await;
    }));
    (socket, session.id.0.to_string(), stop)
}

fn proof_of(session: &str) -> crate::broker::proof::Proof {
    crate::broker::proof::mint(session).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn secret_tools_without_the_session_proof_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (socket, session, stop) = secret_app(dir.path());
    let other = mono_core::domain::SessionId::new().0.to_string();
    let shims = [
        McpServer::new(socket.clone(), WAIT).with_session(session.clone()),
        McpServer::new(socket.clone(), WAIT)
            .with_session(session.clone())
            .with_proof(proof_of(&other)),
    ];
    let _serving = stop;
    for mcp in shims {
        let mut rig = Rig::pipe(mcp, None, None).await;
        for (tool, args) in [
            ("secret_list", json!({})),
            ("secret_reveal", json!({"name": "acme-token"})),
            (
                "secret_run",
                json!({"name": "acme-token", "env_var": "TOKEN", "argv": ["printenv", "TOKEN"]}),
            ),
        ] {
            let out = rig.call(tool, args).await;
            assert_eq!(out["isError"], json!(true), "{tool}: {out}");
            assert!(text(&out).contains("not proven"), "{tool}: {}", text(&out));
            assert!(!text(&out).contains(VALUE));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn secret_tools_run_and_reveal_as_the_server_session() {
    let dir = tempfile::tempdir().unwrap();
    let (socket, session, stop) = secret_app(dir.path());
    let proof = proof_of(&session);
    let mcp = McpServer::new(socket.clone(), WAIT)
        .with_session(session)
        .with_proof(proof);
    let mut rig = Rig::pipe(mcp, None, Some(stop)).await;
    let other = mono_core::domain::SessionId::new();
    let args = json!({"name": "acme-token", "env_var": "TOKEN",
        "argv": ["printenv", "TOKEN"], "session": other});
    let ran = rig.call("secret_run", args).await;
    assert_ne!(ran["isError"], json!(true), "{ran}");
    let out: Value = serde_json::from_str(&text(&ran)).unwrap();
    assert_eq!(out["stdout"], "[redacted]\n");
    assert!(!text(&ran).contains(VALUE));
    let shown = rig
        .call("secret_reveal", json!({"name": "acme-token"}))
        .await;
    let shown: Value = serde_json::from_str(&text(&shown)).unwrap();
    assert_eq!(shown["value"], VALUE);
    let listed = rig.call("secret_list", json!({})).await;
    assert_ne!(listed["isError"], json!(true), "{listed}");
    let listed: Value = serde_json::from_str(&text(&listed)).unwrap();
    assert_eq!(listed["secrets"][0]["name"], "acme-token", "{listed}");
    assert!(!listed.to_string().contains(VALUE));

    let anonymous = McpServer::new(socket, WAIT);
    let mut rig = Rig::pipe(anonymous, None, None).await;
    let hidden = rig
        .call("secret_reveal", json!({"name": "acme-token"}))
        .await;
    assert_eq!(hidden["isError"], json!(true), "{hidden}");
    assert!(
        text(&hidden).contains("no such secret"),
        "{}",
        text(&hidden)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn memory_tools_write_and_search_as_the_server_session() {
    let dir = tempfile::tempdir().unwrap();
    let (socket, session, stop) = secret_app(dir.path());
    let unproven = McpServer::new(socket.clone(), WAIT).with_session(session.clone());
    let mut rig = Rig::pipe(unproven, None, None).await;
    let refused = rig
        .call("note_write", json!({"kind": "note", "text": "forged"}))
        .await;
    assert!(text(&refused).contains("not proven"), "{}", text(&refused));
    let proof = proof_of(&session);
    let mcp = McpServer::new(socket.clone(), WAIT)
        .with_session(session)
        .with_proof(proof);
    let mut rig = Rig::pipe(mcp, None, Some(stop)).await;
    let other = mono_core::domain::SessionId::new();
    let note = json!({"kind": "convention", "text": "acme rule", "session": other,
        "token": "forged"});
    let wrote = rig.call("note_write", note).await;
    assert_ne!(wrote["isError"], json!(true), "{wrote}");
    let found = rig.call("memory_search", json!({"query": "acme"})).await;
    let found: Value = serde_json::from_str(&text(&found)).unwrap();
    assert_eq!(found.as_array().map(Vec::len), Some(1), "{found}");
    assert_eq!(found[0]["text"], "acme rule", "{found}");

    let anonymous = McpServer::new(socket, WAIT);
    let mut rig = Rig::pipe(anonymous, None, None).await;
    let refused = rig.call("memory_search", json!({"query": "acme"})).await;
    assert_eq!(refused["isError"], json!(true), "{refused}");
    assert!(
        text(&refused).contains("need a session"),
        "{}",
        text(&refused)
    );
}

#[test]
fn a_reveal_line_becomes_name_and_value_content() {
    let line = br#"{"jsonrpc":"2.0","id":1,"result":{"name":"acme","value":"a\"b"}}"#;
    let ok = serde_json::to_value(reveal_result(line)).unwrap();
    assert_ne!(ok["isError"], json!(true), "{ok}");
    let shown: Value = serde_json::from_str(&text(&ok)).unwrap();
    assert_eq!(shown, json!({"name": "acme", "value": "a\"b"}));
    let bad = serde_json::to_value(reveal_result(b"{}")).unwrap();
    assert_eq!(bad["isError"], json!(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_tool_forwards_to_the_app_and_answers_in_content() {
    let mut rig = Rig::new().await;
    let id = TaskId::new().0.to_string();
    let calls = [
        ("version", json!({})),
        ("task_get", json!({"id": id})),
        ("task_list", json!({})),
        ("task_children", json!({"id": id})),
        ("task_note", json!({"task": id, "text": "t"})),
        ("task_stage", json!({"workstream": id, "stage": "review"})),
        (
            "task_create_child",
            json!({"parent": id, "title": "t", "purpose": "p"}),
        ),
        ("git_state", json!({"repo": "/nonexistent/acme"})),
        (
            "git_branch_for_task",
            json!({"task": id, "repo": "/nonexistent/acme"}),
        ),
        ("skill_list", json!({})),
        ("skill_get", json!({"name": "acme"})),
        (
            "skill_propose",
            json!({"name": "acme", "body": "b", "sources": []}),
        ),
        ("infra_find", json!({"query": "acme"})),
        ("infra_get", json!({"id": id})),
        ("infra_upsert", json!({"node": {"name": "acme"}})),
        ("infra_check", json!({"id": id})),
        (
            "secret_run",
            json!({"name": "n", "env_var": "TOKEN", "argv": ["true"]}),
        ),
        ("secret_reveal", json!({"name": "n"})),
        ("audit_search", json!({"query": "acme"})),
        ("audit_explain", json!({"path": "/acme/file"})),
        ("note_write", json!({"kind": "note", "text": "t"})),
        ("memory_search", json!({"query": "acme"})),
    ];
    for (tool, arguments) in calls {
        let result = rig.call(tool, arguments).await;
        assert!(result["content"][0]["text"].is_string(), "{tool}: {result}");
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct Odd {
    n: u32,
}

impl super::server::Params for Odd {
    const METHOD: &'static str = "acme.odd";
}

#[test]
fn parameters_of_the_wrong_type_are_refused_without_the_value() {
    use super::server::Checked;
    let bad = serde_json::from_value::<Checked<Odd>>(json!({"n": "secret-text"})).unwrap_err();
    assert_eq!(bad.to_string(), "invalid parameters");
    let list = serde_json::from_value::<Checked<Odd>>(json!([1])).unwrap_err();
    assert_eq!(list.to_string(), "parameters must be an object");
    let ok = serde_json::from_value::<Checked<Odd>>(json!({"n": 3})).unwrap();
    assert_eq!(ok.0.n, 3);
}

fn recording_app(dir: &std::path::Path) -> (PathBuf, Arc<Mutex<Vec<Value>>>) {
    use std::io::{BufRead, Write};
    let socket = dir.join("monochrome.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let mut line = String::new();
            std::io::BufReader::new(&conn).read_line(&mut line).unwrap();
            let asked: Value = serde_json::from_str(&line).unwrap();
            let reply = json!({"jsonrpc": "2.0", "id": asked["id"], "result": {}});
            log.lock().unwrap().push(asked);
            let _ = conn.write_all(format!("{reply}\n").as_bytes());
        }
    });
    (socket, seen)
}

fn sample(kind: crate::rpc::proto::Kind) -> Value {
    use crate::rpc::proto::Kind;
    match kind {
        Kind::Str => json!("x"),
        Kind::Id => json!(TaskId::new()),
        Kind::Object => json!({}),
        Kind::Objects => json!([{}]),
        Kind::Strings => json!(["x"]),
        Kind::Int => json!(1),
        Kind::Bool => json!(true),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_call_that_names_the_session_carries_its_proof_and_no_other_does() {
    let dir = tempfile::tempdir().unwrap();
    let (socket, seen) = recording_app(dir.path());
    let session = mono_core::domain::SessionId::new().0.to_string();
    let proof = proof_of(&session);
    let mcp = McpServer::new(socket, WAIT)
        .with_session(session.clone())
        .with_proof(proof.clone());
    let mut rig = Rig::pipe(mcp, None, None).await;
    for m in METHODS {
        let mut args = serde_json::Map::new();
        for p in m.params.iter().filter(|p| p.required) {
            args.insert(p.name.into(), sample(p.kind));
        }
        if m.takes_session() {
            args.insert("session".into(), json!(TaskId::new()));
            args.insert("token".into(), json!("forged"));
        }
        rig.call(&tool_name(m.name), Value::Object(args)).await;
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), METHODS.len(), "every tool reached the app");
    for asked in seen.iter() {
        let m = crate::rpc::proto::method(asked["method"].as_str().unwrap()).unwrap();
        let p = &asked["params"];
        if m.takes_session() {
            assert_eq!(p["session"], json!(session), "{}", m.name);
            assert_eq!(p["token"], json!(proof.expose()), "{}", m.name);
        } else {
            assert!(
                p.get("session").is_none() && p.get("token").is_none(),
                "{}",
                m.name
            );
        }
    }
}
