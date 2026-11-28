#![allow(clippy::disallowed_methods, reason = "tokio::test macro")]

use std::os::unix::fs::MetadataExt;

use serde_json::{Value, json};

use super::*;
use crate::rpc::proto::METHODS;

#[test]
fn the_table_and_the_dispatcher_agree() {
    for m in METHODS {
        assert_eq!(route(m.name).is_some(), m.ready, "{}", m.name);
    }
    assert_eq!(route("task.nope"), None);
}

#[test]
fn only_a_peer_with_our_uid_is_allowed() {
    assert!(peer_allowed(Some(1000), 1000));
    assert!(!peer_allowed(Some(1001), 1000), "another user");
    assert!(!peer_allowed(None, 1000), "unknown peer");
}

#[tokio::test]
async fn our_uid_is_the_owner_of_a_file_we_create() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    std::fs::write(&file, "").unwrap();
    assert_eq!(own_uid().unwrap(), std::fs::metadata(&file).unwrap().uid());
}

async fn lines(input: &[u8], cap: usize) -> Vec<Result<Option<Vec<u8>>, String>> {
    let mut reader = input;
    let mut out = Vec::new();
    loop {
        let next = read_line(&mut reader, cap)
            .await
            .map_err(|e| format!("{e:?}"));
        let end = !matches!(next, Ok(Some(_)));
        out.push(next);
        if end {
            return out;
        }
    }
}

#[tokio::test]
async fn lines_are_read_up_to_the_cap() {
    let ok = |s: &str| Ok(Some(s.as_bytes().to_vec()));
    assert_eq!(
        lines(b"ab\ncd", 8).await,
        vec![ok("ab"), ok("cd"), Ok(None)]
    );
    assert_eq!(lines(b"", 8).await, vec![Ok(None)]);
    assert_eq!(
        lines(b"abc\n", 3).await,
        vec![ok("abc"), Ok(None)],
        "exactly the cap"
    );
    assert_eq!(lines(b"abcd\n", 3).await, vec![Err("TooLong".into())]);
    assert_eq!(
        lines(b"abcd", 3).await,
        vec![Err("TooLong".into())],
        "no newline"
    );
}

#[test]
fn only_a_stale_socket_is_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s");
    assert!(clear_stale(&path).is_ok(), "nothing there");
    std::fs::write(&path, "keep").unwrap();
    assert!(matches!(clear_stale(&path), Err(BindError::NotSocket(_))));
    assert!(path.exists());
    std::fs::remove_file(&path).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    assert!(clear_stale(&path).is_ok() && !path.exists(), "stale");
    let _live = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(matches!(clear_stale(&path), Err(BindError::Live(_))));
    let inside = dir.path().join("f").join("s");
    std::fs::write(dir.path().join("f"), "").unwrap();
    assert!(matches!(clear_stale(&inside), Err(BindError::Io { .. })));
}

#[test]
fn the_guard_removes_only_its_own_socket() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s");
    let config = |path: &Path| Config {
        socket: path.to_owned(),
        store: Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        git: Git::new(PathBuf::from("/bin/false")),
        bus: Bus::new(),
        limits: Limits::default(),
        broker: None,
        audit: None,
        gate: None,
    };
    drop(Server::bind(config(&path)).unwrap());
    assert!(!path.exists(), "removed on drop");
    let server = Server::bind(config(&path)).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, "someone else's").unwrap();
    drop(server);
    assert!(path.exists(), "a replaced file is left alone");
}

#[test]
fn a_mistyped_field_is_named_and_its_value_never_quoted() {
    let Value::Object(p) = json!({"stage": "sentinel-7f3a", "note": null}) else {
        unreachable!()
    };
    let e = field::<Stage>(&p, "stage").unwrap_err();
    assert_eq!(e.code, proto::code::INVALID_PARAMS);
    assert_eq!(
        e.message,
        "invalid params: parameter `stage` has the wrong shape"
    );
    assert_eq!(field::<Option<String>>(&p, "note"), Ok(None));
    assert_eq!(field::<Option<String>>(&p, "absent"), Ok(None));
    assert!(field::<String>(&p, "absent").is_err());
}

#[test]
fn the_probe_reports_a_listener_and_an_empty_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s");
    assert!(
        probe(&path, Duration::from_secs(5)).is_err(),
        "nothing there"
    );
    let _live = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert!(probe(&path, Duration::from_secs(5)).is_ok());
}

fn proven(id: mono_core::domain::SessionId) -> Caller {
    let mut p = Map::new();
    p.insert("session".into(), json!(id));
    caller::proven("infra.upsert", &mut p)
}

fn with_session(store: &Store) -> mono_core::domain::SessionId {
    let row = mono_core::domain::Session {
        id: mono_core::domain::SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "acme-model".into(),
        started_at: time::OffsetDateTime::UNIX_EPOCH,
        ended_at: None,
        transcript_path: PathBuf::new(),
    };
    sessions::insert(store.conn(), &row).unwrap();
    row.id
}

#[test]
fn a_cli_call_is_the_engineers_and_a_proven_session_is_its_agents() {
    let store = Store::open_in_memory().unwrap();
    let p = provenance(&store, Caller::ENGINEER).unwrap();
    assert_eq!((p.author, p.session), (Author::Engineer, None));
    let id = with_session(&store);
    let p = provenance(&store, proven(id)).unwrap();
    let agent = Author::Agent {
        harness: "claude".into(),
        model: "acme-model".into(),
    };
    assert_eq!((p.author, p.session), (agent, Some(id)));
    let gone = provenance(&store, proven(mono_core::domain::SessionId::new()));
    assert_eq!(gone.unwrap_err().code, proto::code::INVALID_PARAMS);
}

#[test]
fn a_repo_is_found_by_id_or_absolute_path_only() {
    let store = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: PathBuf::from("/src/acme"),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    repos::insert(store.conn(), &repo).unwrap();
    assert_eq!(resolve_repo(&store, "/src/acme").unwrap().id, repo.id);
    let id = serde_json::to_value(repo.id).unwrap();
    assert_eq!(
        resolve_repo(&store, id.as_str().unwrap()).unwrap().id,
        repo.id
    );
    for text in ["acme", "/src/other"] {
        let e = resolve_repo(&store, text).unwrap_err();
        assert_eq!(e.code, proto::code::INVALID_PARAMS, "{text}");
    }
}

#[test]
fn creating_a_child_needs_a_title_and_a_parent() {
    let store = Store::open_in_memory().unwrap();
    let a = |title: &str| ChildArgs {
        parent: TaskId::new(),
        title: title.into(),
        purpose: String::new(),
    };
    assert!(
        create_child(&store, a(" "))
            .unwrap_err()
            .message
            .contains("`title` is empty")
    );
    assert!(
        create_child(&store, a("t"))
            .unwrap_err()
            .message
            .contains("no such parent")
    );
}

#[test]
fn a_skill_proposal_needs_a_name_and_stage_needs_a_workstream() {
    let store = Store::open_in_memory().unwrap();
    let p = ProposeArgs {
        name: String::new(),
        body: String::new(),
        sources: vec![],
        repo: None,
        audience: None,
    };
    assert_eq!(
        propose(&store, p).unwrap_err().code,
        proto::code::INVALID_PARAMS
    );
    let s = StageArgs {
        workstream: WorkstreamId::new(),
        stage: Stage::Review,
        note: None,
    };
    assert_eq!(
        set_stage(&store, Caller::ENGINEER, s).unwrap_err().code,
        proto::code::INVALID_PARAMS
    );
    let b = BranchArgs {
        task: TaskId::new(),
        repo: "/x".into(),
        name: None,
        from: None,
    };
    let git = Git::new(PathBuf::from("/bin/false"));
    assert_eq!(
        branch_for_task(&store, &git, b).unwrap_err().code,
        proto::code::INVALID_PARAMS
    );
}

#[test]
fn a_failed_snapshot_is_an_internal_error() {
    let repo = Repo {
        id: RepoId::new(),
        path: PathBuf::from("/nonexistent/acme"),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    let git = Git::new(PathBuf::from("/bin/false"));
    assert_eq!(
        git_state(&git, &repo).unwrap_err().code,
        proto::code::INTERNAL
    );
}

#[test]
fn a_store_error_is_internal() {
    let e = RpcError::from(mono_core::store::Error::Cycle);
    assert_eq!(e.code, proto::code::INTERNAL);
    assert!(e.message.contains("cycle"));
}

#[test]
fn a_new_node_is_inserted_and_a_known_one_updated() {
    let store = Store::open_in_memory().unwrap();
    let mut node = InfraNode {
        id: InfraNodeId::new(),
        kind: mono_core::domain::InfraKind::Host,
        name: "a".into(),
        location: "l".into(),
        access: "ssh".into(),
        check: None,
        links: vec![],
        provenance: provenance(&store, Caller::ENGINEER).unwrap(),
        repo: None,
        logs: String::new(),
        notes: String::new(),
    };
    upsert(&store, Caller::ENGINEER, node.clone()).unwrap();
    node.name = "b".into();
    node.provenance.author = Author::Importer {
        name: "forged".into(),
    };
    node.provenance.session = Some(mono_core::domain::SessionId::new());
    upsert(&store, Caller::ENGINEER, node.clone()).unwrap();
    let read = infra::get(store.conn(), node.id).unwrap().unwrap();
    assert_eq!(read.name, "b");
    assert_eq!(
        (read.provenance.author, read.provenance.session),
        (Author::Engineer, None),
        "a forged author and session are replaced"
    );
    let id = with_session(&store);
    upsert(&store, proven(id), node.clone()).unwrap();
    let read = infra::get(store.conn(), node.id).unwrap().unwrap();
    assert_eq!(read.provenance.session, Some(id));
    assert!(matches!(read.provenance.author, Author::Agent { .. }));
}

#[test]
fn a_reveal_line_is_built_once_in_a_buffer_that_never_grows() {
    use zeroize::Zeroizing;
    let worst = "\u{1}\u{2}\"\\acme-value";
    let shown = crate::broker::Revealed::for_test(worst);
    let id = json!(7);
    let want = reveal_capacity(b"7", b"\"acme\"", worst);
    let line: Zeroizing<Vec<u8>> = reveal_line(&id, "acme", &shown);
    assert_eq!(line.capacity(), want, "the buffer was reallocated");
    assert_eq!(line.last(), Some(&b'\n'));
    let back: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(back["id"], json!(7));
    assert_eq!(back["result"]["name"], "acme");
    assert_eq!(back["result"]["value"], worst);
}

#[tokio::test]
async fn a_panicked_handler_says_only_that() {
    let join = tokio::task::spawn_blocking(|| panic!("secret detail"))
        .await
        .unwrap_err();
    let e = panicked(join);
    assert_eq!(e.code, crate::rpc::proto::code::INTERNAL);
    assert!(!e.message.contains("secret detail"), "{}", e.message);
}

#[test]
fn internal_and_broker_errors_carry_the_display_text() {
    assert!(internal("disk full").message.ends_with("disk full"));
    assert_eq!(
        broker_error(broker::Error::Unknown).code,
        crate::rpc::proto::code::REFUSED
    );
    assert_eq!(
        broker_error(broker::Error::Invalid("bad")).code,
        crate::rpc::proto::code::INVALID_PARAMS
    );
    assert_eq!(
        broker_error(broker::Error::NoVault).code,
        crate::rpc::proto::code::INTERNAL
    );
    let shell = broker_error(broker::Error::Shell("bash".into()));
    assert_eq!(shell.code, crate::rpc::proto::code::REFUSED);
    assert!(
        shell.message.contains("(bash)") && shell.message.contains("allow shells"),
        "{}",
        shell.message
    );
}

#[test]
fn a_session_lists_gets_and_proposes_skills_of_its_own_profile_only() {
    use mono_core::store::profiles::set_session;
    let store = Store::open_in_memory().unwrap();
    let c = store.conn();
    let started = |dir: &str| {
        let s = mono_core::domain::Session {
            id: SessionId::new(),
            workstream: None,
            harness: "claude".into(),
            model: "m".into(),
            started_at: time::OffsetDateTime::UNIX_EPOCH,
            ended_at: None,
            transcript_path: PathBuf::new(),
        };
        mono_core::store::sessions::insert(c, &s).unwrap();
        set_session(c, s.id, Some(dir)).unwrap();
        s.id
    };
    let (work, home) = (
        started("/home/acme/.claude-work"),
        started("/home/acme/.claude"),
    );
    let args = |name: &str| ProposeArgs {
        name: name.into(),
        body: "how".into(),
        sources: vec![],
        repo: None,
        audience: None,
    };
    for (s, name) in [(work, "deploy-work"), (home, "deploy-home")] {
        let k = propose_as(&store, args(name), Some(s)).unwrap();
        c.execute("UPDATE skill_review SET proposed = 0", [])
            .unwrap();
        mono_core::store::skills::set_stale(c, k.id, false).unwrap();
    }
    let names = |s| -> Vec<String> {
        listed_skills(&store, Some(s))
            .unwrap()
            .into_iter()
            .map(|k| k.name)
            .collect()
    };
    assert_eq!(names(work), ["deploy-work"]);
    assert_eq!(names(home), ["deploy-home"]);
    assert!(
        skill_named(&store, None, Some(work), "deploy-home")
            .unwrap()
            .is_none()
    );
    assert!(
        skill_named(&store, None, Some(home), "deploy-home")
            .unwrap()
            .is_some()
    );
    assert!(
        listed_skills(&store, None).unwrap().is_empty(),
        "no session sees nothing"
    );
    assert!(
        skill_named(&store, None, None, "deploy-home")
            .unwrap()
            .is_none()
    );
    let any =
        mono_core::store::skills::list_as(c, &mono_core::store::profiles::Profiled::Any).unwrap();
    assert_eq!(any.len(), 2);
    let mine = mono_core::store::skills::list_as(
        c,
        &mono_core::store::profiles::Profiled::Only(Some("/home/acme/.claude-work".into())),
    )
    .unwrap();
    assert_eq!(
        mine.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(),
        ["deploy-work"]
    );
}

#[test]
fn a_server_given_an_embedder_shares_it_and_one_without_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let config = |path: &Path| Config {
        socket: path.to_owned(),
        store: Arc::new(Mutex::new(Store::open_in_memory().unwrap())),
        git: Git::new(PathBuf::from("/bin/false")),
        bus: Bus::new(),
        limits: Limits::default(),
        broker: None,
        audit: None,
        gate: None,
    };
    let bare = Server::bind(config(&dir.path().join("a"))).unwrap();
    assert!(bare.state.embedder.get().is_none());
    let shared = crate::embed::Shared::default();
    let given = Server::bind(config(&dir.path().join("b")))
        .unwrap()
        .with_embedder(shared.clone());
    shared.set(Some(Arc::new(mono_core::embed::Fake::new(
        "fake:words@1",
        8,
    ))));
    let seen = given.state.embedder.get().unwrap();
    assert_eq!(
        seen.tag(),
        "fake:words@1",
        "the indexer's later choice reaches the server"
    );
}
