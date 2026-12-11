use std::path::PathBuf;

use mono_core::domain::{Mono, Repo, RepoId, RepoMeta, Session};
use mono_core::store::{Store, repos, sessions};
use serde_json::json;

use super::*;
use crate::linear::client::Secret;
use crate::linear::testserver::{fixture, serve};

fn session(s: &Store, repo: RepoId, mono: Option<MonoId>) -> SessionId {
    let at = time::OffsetDateTime::UNIX_EPOCH;
    let row = Session {
        id: SessionId::new(),
        workstream: None,
        harness: "claude".into(),
        model: "acme-model".into(),
        started_at: at,
        ended_at: None,
        transcript_path: PathBuf::from("/t"),
    };
    sessions::insert(s.conn(), &row).unwrap();
    let origin = sessions::Origin {
        repo,
        branch: None,
        title: "t".into(),
        profile: None,
    };
    sessions::set_origin(s.conn(), row.id, &origin).unwrap();
    monos::set_lineage(s.conn(), row.id, mono, None).unwrap();
    row.id
}

fn mono(s: &Store, name: &str, repo: RepoId) -> MonoId {
    let m = Mono {
        id: MonoId::new(),
        name: name.into(),
        soul: String::new(),
        profile: None,
        model: None,
        effort: None,
        projects: vec![repo],
        memory_dir: None,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        archived: false,
    };
    monos::insert(s.conn(), &m).unwrap();
    m.id
}

#[allow(clippy::disallowed_methods, reason = "tokio::test macro")]
#[tokio::test(flavor = "multi_thread")]
async fn only_the_planner_session_may_send_a_week_plan() {
    let s = Store::open_in_memory().unwrap();
    let repo = Repo {
        id: RepoId::new(),
        path: PathBuf::from("/src/acme"),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: RepoMeta::default(),
    };
    repos::insert(s.conn(), &repo).unwrap();
    let planner = mono(&s, "Sprint planner", repo.id);
    let other = mono(&s, "Reviewer", repo.id);
    let plain = session(&s, repo.id, None);
    let reviewer = session(&s, repo.id, Some(other));
    let planning = session(&s, repo.id, Some(planner));
    let server = serve(vec![(200, fixture("unauthorized.json"))]);
    let endpoint = server.endpoint.clone();
    let client: LinearClient = Arc::new(move || {
        let c = Client::new(endpoint.clone(), Secret::new("lin_api_test"))
            .map_err(|e| e.to_string())?
            .with_sleep(|_| {});
        let settings = LinearSettings {
            planner: Some(planner),
            ..LinearSettings::default()
        };
        Ok((c, settings))
    });
    let state = Arc::new(State {
        store: Arc::new(std::sync::Mutex::new(s)),
        git: mono_git::run::Git::new(PathBuf::from("/bin/false")),
        bus: mono_core::events::Bus::new(),
        broker: None,
        audit: None,
        gate: None,
        embedder: crate::embed::Shared::default(),
        diagnostics: None,
        linear: Some(LinearAccess {
            client,
            path_env: OsString::new(),
            temp_dir: PathBuf::new(),
            zone: LocalZone::utc(),
        }),
        slack: None,
    });
    let mut heard = state.bus.subscribe();
    let ask = |who: Option<SessionId>| {
        let p: Map<String, Value> = serde_json::from_value(json!({
            "items": [{"title": "Step", "description": "d", "estimate": 1, "due": "2026-10-12"}],
            "session": who,
        }))
        .unwrap();
        p
    };
    for who in [None, Some(plain), Some(reviewer)] {
        let mut p = ask(who);
        let who = super::super::caller::proven("linear.plan", &mut p);
        let err = plan(&state, who, &p).await.unwrap_err();
        assert!(
            err.message.ends_with(NOT_THE_PLANNER),
            "{who:?}: {}",
            err.message
        );
    }
    let mut p = ask(Some(planning));
    let who = super::super::caller::proven("linear.plan", &mut p);
    let passed = plan(&state, who, &p).await.unwrap_err();
    assert!(
        !passed.message.ends_with(NOT_THE_PLANNER),
        "{}",
        passed.message
    );
    assert_eq!(server.finish().len(), 1, "only the planner reached Linear");
    assert!(heard.try_recv().is_err(), "nothing reached the calendar");
}
