use std::path::{Path, PathBuf};

use mono_core::domain::{Mono, MonoId, Repo, RepoMeta, Session, ToolId, ToolSecret};
use mono_core::redact::Redacted;
use mono_core::store::repos;

use super::*;
use crate::rpc::proto::code;

fn repo(s: &Store, path: &str) -> Repo {
    let r = Repo {
        id: RepoId::new(),
        path: PathBuf::from(path),
        name: path.rsplit('/').next().unwrap_or(path).into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &r).unwrap();
    r
}

fn session(s: &Store, repo: RepoId, transcript: &Path, ended: bool) -> SessionId {
    let at = time::OffsetDateTime::UNIX_EPOCH;
    let row = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "acme-model".into(),
        started_at: at,
        ended_at: ended.then_some(at),
        transcript_path: transcript.to_owned(),
    };
    sessions::insert(s.conn(), &row).unwrap();
    let origin = sessions::Origin {
        repo,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(s.conn(), row.id, &origin).unwrap();
    row.id
}

fn mono(s: &Store, projects: Vec<RepoId>) -> Mono {
    let m = Mono {
        id: MonoId::new(),
        name: format!("ops-{}", projects.len()),
        soul: String::new(),
        profile: None,
        model: None,
        effort: None,
        projects,
        memory_dir: None,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        archived: false,
    };
    monos::insert(s.conn(), &m).unwrap();
    m
}

fn tool(repo: RepoId, name: &str, kind: ToolKind) -> Tool {
    Tool {
        id: ToolId::new(),
        repo,
        name: name.into(),
        kind,
        target: "https://zabbix.example.com".into(),
        args: Vec::new(),
        secrets: vec![ToolSecret {
            name: "zbx".into(),
            var: "Authorization".into(),
            env: false,
        }],
        enabled: true,
        rpc_reads: None,
    }
}

#[test]
fn a_scope_is_the_sessions_project_plus_its_monos() {
    let s = Store::open_in_memory().unwrap();
    let (a, b) = (repo(&s, "/src/acme"), repo(&s, "/src/beta"));
    let plain = session(&s, a.id, Path::new("/t"), false);
    let sc = scope(&s, Some(plain)).unwrap();
    assert_eq!((sc.repos, sc.mono), (vec![a.id], None));
    let m = mono(&s, vec![b.id, a.id]);
    let led = session(&s, a.id, Path::new("/t"), false);
    monos::set_lineage(s.conn(), led, Some(m.id), None).unwrap();
    let sc = scope(&s, Some(led)).unwrap();
    assert_eq!(sc.repos, vec![a.id, b.id]);
    assert_eq!(sc.mono.map(|x| x.id), Some(m.id));
    let none = scope(&s, None).err().unwrap();
    assert_eq!(none.code, code::REFUSED);
    let stranger = scope(&s, Some(SessionId::new())).err().unwrap();
    assert_eq!(stranger.code, code::INVALID_PARAMS);
}

#[test]
fn a_listed_tool_names_its_secrets_and_how_to_call_it() {
    let r = RepoId::new();
    let api = listed(&tool(r, "Zabbix", ToolKind::HttpApi));
    let shown = serde_json::to_value(&api).unwrap();
    assert_eq!(shown["secrets"], json!(["zbx"]));
    assert!(
        shown["use"]
            .as_str()
            .unwrap()
            .starts_with("infra_call(tool=\"Zabbix\"")
    );
    let mcp = how(&tool(r, "K8s Prod", ToolKind::McpStdio));
    assert_eq!(mcp, "MCP server `k8s-prod` in this session");
}

#[test]
fn text_is_trimmed_and_bounded() {
    assert_eq!(text_of("  go  ", "prompt").unwrap(), "go");
    assert_eq!(
        text_of(" ", "prompt").unwrap_err().code,
        code::INVALID_PARAMS
    );
    let long = "x".repeat(TEXT_MAX + 1);
    assert!(
        text_of(&long, "text")
            .unwrap_err()
            .message
            .contains("`text`")
    );
}

#[test]
fn progress_follows_a_run_from_request_to_its_ended_session() {
    let s = Store::open_in_memory().unwrap();
    let a = repo(&s, "/src/acme");
    let m = mono(&s, vec![a.id]);
    let me = session(&s, a.id, Path::new("/t"), false);
    monos::set_lineage(s.conn(), me, Some(m.id), None).unwrap();
    let run = mono_runs::Run {
        id: 0,
        mono: m.id,
        repo: Some(a.id),
        prompt: "are all proxies up?".into(),
        parent: Some(me),
        schedule: None,
        session: None,
        requested_at: time::OffsetDateTime::UNIX_EPOCH,
        error: None,
    };
    let id = mono_runs::request(s.conn(), &run).unwrap();
    let (p, path) = progress(&s, Some(me), id).unwrap();
    assert_eq!((p.state, path), ("requested", None));
    let fixture = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/claude/two-turns.jsonl"
    ));
    let busy = session(&s, a.id, fixture, false);
    mono_runs::attach(s.conn(), id, busy).unwrap();
    assert_eq!(progress(&s, Some(me), id).unwrap().0.state, "running");
    let child = session(&s, a.id, fixture, true);
    mono_runs::attach(s.conn(), id, child).unwrap();
    let (p, path) = progress(&s, Some(me), id).unwrap();
    assert_eq!(p.state, "ended");
    assert_eq!(p.session, Some(child));
    assert_eq!(path.as_deref(), Some(fixture));
    let other = mono(&s, vec![]);
    let them = session(&s, a.id, Path::new("/t"), false);
    monos::set_lineage(s.conn(), them, Some(other.id), None).unwrap();
    let err = progress(&s, Some(them), id).err().unwrap();
    assert_eq!(err.code, code::INVALID_PARAMS);
}

fn mono_rig() -> (Store, Repo, Mono, SessionId) {
    let s = Store::open_in_memory().unwrap();
    let a = repo(&s, "/src/acme");
    let m = mono(&s, vec![a.id]);
    let top = session(&s, a.id, Path::new("/t"), false);
    monos::set_lineage(s.conn(), top, Some(m.id), None).unwrap();
    (s, a, m, top)
}

#[test]
fn only_a_top_mono_session_starts_runs_and_at_most_four_at_once() {
    let (s, a, m, top) = mono_rig();
    let now = time::OffsetDateTime::UNIX_EPOCH;
    let path = a.path.display().to_string();
    let start = |who| start_run(&s, Some(who), &path, "check".into(), now);
    let first = start(top).unwrap();
    let other = repo(&s, "/src/beta");
    let out = start_run(
        &s,
        Some(top),
        &other.path.display().to_string(),
        "p".into(),
        now,
    );
    assert!(out.unwrap_err().message.contains("scope"));
    let child = session(&s, a.id, Path::new("/t"), false);
    monos::set_lineage(s.conn(), child, Some(m.id), Some(top)).unwrap();
    let refused = start(child).unwrap_err();
    assert_eq!(refused.code, code::REFUSED);
    assert!(
        refused.message.contains("child session"),
        "{}",
        refused.message
    );
    for _ in 1..OPEN_RUNS_MAX {
        start(top).unwrap();
    }
    let full = start(top).unwrap_err();
    assert!(full.message.contains("unfinished runs"), "{}", full.message);
    mono_runs::fail(s.conn(), first, &Redacted::precise("gone"), now).unwrap();
    assert!(start(top).is_ok(), "a failed run frees its place");
    let plain = session(&s, a.id, Path::new("/t"), false);
    assert_eq!(start(plain).unwrap_err().code, code::REFUSED);
}

#[test]
fn a_failed_run_settles_its_wait_with_the_reason() {
    let (s, _a, _m, top) = mono_rig();
    let now = time::OffsetDateTime::UNIX_EPOCH;
    let path = "/src/acme".to_owned();
    let id = start_run(&s, Some(top), &path, "check".into(), now).unwrap();
    let (p, _) = progress(&s, Some(top), id).unwrap();
    assert!(!p.settled());
    mono_runs::fail(s.conn(), id, &Redacted::precise("acme is archived"), now).unwrap();
    let (p, _) = progress(&s, Some(top), id).unwrap();
    assert_eq!(
        (p.state, p.error.as_deref()),
        ("failed", Some("acme is archived"))
    );
    assert!(p.settled());
}

#[test]
fn a_tail_starts_at_a_line_and_a_missing_file_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("t.jsonl");
    std::fs::write(&f, "first line\nsecond\nthird\n").unwrap();
    assert_eq!(tail_of(&f, 1024), "first line\nsecond\nthird\n");
    assert_eq!(tail_of(&f, 9), "third\n");
    assert_eq!(tail_of(&dir.path().join("none"), 9), "");
}

#[test]
fn a_shared_tool_name_needs_its_project() {
    let s = Store::open_in_memory().unwrap();
    let (a, b) = (repo(&s, "/src/acme"), repo(&s, "/src/beta"));
    let (ta, tb) = (
        tool(a.id, "zabbix", ToolKind::HttpApi),
        tool(b.id, "Zabbix", ToolKind::HttpApi),
    );
    tools::insert(s.conn(), &ta).unwrap();
    tools::insert(s.conn(), &tb).unwrap();
    let mcp = tool(a.id, "k8s", ToolKind::McpStdio);
    tools::insert(s.conn(), &mcp).unwrap();
    let both = [a.id, b.id];
    let err = pick_tool(&s, &both, "zabbix").unwrap_err();
    assert!(err.message.contains("project/name"), "{}", err.message);
    assert_eq!(pick_tool(&s, &both, "beta/ZABBIX").unwrap().id, tb.id);
    assert_eq!(pick_tool(&s, &[a.id], "zabbix").unwrap().id, ta.id);
    assert!(pick_tool(&s, &both, "k8s").is_err(), "not an HTTP API");
    assert!(pick_tool(&s, &both, "gamma/zabbix").is_err());
}

#[test]
fn a_wait_reads_again_on_a_session_end_and_errs_on_a_closed_bus() {
    let ended = Ok(Ok(Event::SessionEnded(SessionId::new())));
    assert_eq!(wake(&ended).unwrap(), Wake::Read);
    assert_eq!(wake(&Ok(Ok(Event::MonoRun(3)))).unwrap(), Wake::Read);
    assert_eq!(wake(&Ok(Err(RecvError::Lagged(2)))).unwrap(), Wake::Read);
    assert_eq!(wake(&Ok(Ok(Event::Audit(9)))).unwrap(), Wake::Wait);
    let closed = wake(&Ok(Err(RecvError::Closed))).unwrap_err();
    assert_eq!(closed.code, code::INTERNAL);
}

#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
#[tokio::test(flavor = "multi_thread")]
async fn session_wait_answers_when_the_child_ends_not_at_its_timeout() {
    let (s, a, _m, top) = mono_rig();
    let now = time::OffsetDateTime::UNIX_EPOCH;
    let run = start_run(&s, Some(top), "/src/acme", "check".into(), now).unwrap();
    let child = session(&s, a.id, Path::new("/t"), false);
    mono_runs::attach(s.conn(), run, child).unwrap();
    let store = Arc::new(std::sync::Mutex::new(s));
    let state = Arc::new(State {
        store: store.clone(),
        git: mono_git::run::Git::new(PathBuf::from("/bin/false")),
        bus: mono_core::events::Bus::new(),
        broker: None,
        audit: None,
        gate: None,
        embedder: crate::embed::Shared::default(),
        diagnostics: None,
        linear: None,
        slack: None,
    });
    let ender = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let s = ender.store.lock().unwrap();
        sessions::end(s.conn(), child, now).unwrap();
        drop(s);
        ender.bus.publish(Event::Audit(1));
        ender.bus.publish(Event::SessionEnded(child));
    });
    let started = std::time::Instant::now();
    let mut p: Map<String, Value> =
        serde_json::from_value(json!({"id": run, "timeout": 20, "session": top})).unwrap();
    let who = super::super::caller::proven("session.wait", &mut p);
    let out = session_wait(&state, who, &p).await.unwrap();
    assert_eq!(out["state"], "ended");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}
