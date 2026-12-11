use super::*;
use crate::memory::Error;
use crate::rpc::proto::code;

#[test]
fn tool_failures_map_to_their_rpc_codes() {
    let cases = [
        (ToolError::Invalid("bad"), code::INVALID_PARAMS),
        (ToolError::Refused("no"), code::REFUSED),
        (ToolError::Failed(Error::Hash(2, 1)), code::INTERNAL),
    ];
    for (e, want) in cases {
        assert_eq!(tool_error(e).code, want);
    }
    let shown = tool_error(ToolError::Failed(Error::Hash(2, 1))).message;
    assert_eq!(shown, "internal error: git hashed 1 of 2 files");
}

#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
#[tokio::test(flavor = "multi_thread")]
async fn memory_search_over_rpc_uses_the_embedder_the_server_was_given() {
    use mono_core::domain::{Repo, RepoId, RepoMeta, Session, SessionId};
    use mono_core::embed::Fake;
    use mono_core::memory::{Draft, Kind, Source};
    use mono_core::store::{Store, memory, repos, sessions};
    let dir = tempfile::tempdir().unwrap();
    let git = mono_git::run::Git::locate()
        .unwrap()
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1");
    git.raw(
        dir.path(),
        &["init", "-q", "-b", "main"],
        std::time::Duration::from_secs(20),
    )
    .unwrap();
    let s = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: dir.path().to_path_buf(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &repo).unwrap();
    let now = time::OffsetDateTime::UNIX_EPOCH;
    let session = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: now,
        ended_at: None,
        transcript_path: std::path::PathBuf::new(),
    };
    sessions::insert(s.conn(), &session).unwrap();
    let origin = sessions::Origin {
        repo: repo.id,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(s.conn(), session.id, &origin).unwrap();
    for text in ["always use rg for search", "the theme has two palettes"] {
        let d = Draft {
            id: memory::clock(s.conn()).unwrap().tick(),
            parent: None,
            session: None,
            kind: Kind::Convention,
            source: Source::Agent,
            text: text.into(),
            links: vec![],
            evidence: vec![],
        };
        memory::insert(s.conn(), repo.id, now, &[d]).unwrap();
    }
    let fake = Fake::new("fake:words@1", 64);
    crate::embed::index::all(&s, &fake, now).unwrap();
    let shared = crate::embed::Shared::default();
    let state = Arc::new(State {
        store: Arc::new(std::sync::Mutex::new(s)),
        git,
        bus: mono_core::events::Bus::new(),
        broker: None,
        audit: None,
        gate: None,
        embedder: shared.clone(),
        diagnostics: None,
        linear: None,
        slack: None,
    });
    let mut p = Map::new();
    p.insert("session".into(), Value::String(session.id.0.to_string()));
    p.insert("query".into(), Value::String("rg".into()));
    let who = super::super::caller::proven("memory.search", &mut p);
    let off = search(&state, who, &p).await.unwrap();
    assert_eq!(off, Value::Array(vec![]), "no embedder, words only");
    shared.set(Some(Arc::new(fake)));
    let on = search(&state, who, &p).await.unwrap();
    let texts: Vec<&str> = on
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["text"].as_str())
        .collect();
    assert_eq!(texts, ["always use rg for search"]);
}
