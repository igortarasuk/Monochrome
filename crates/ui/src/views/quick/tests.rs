use mono_core::domain::{Mono, MonoId, RepoId};

use super::model::{Effect, Model, Msg as M, State};
use super::view::status;
use super::*;
use crate::testing::drain;

fn pool() -> (Pool, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    (Pool::new(rt.handle().clone()), rt)
}

#[test]
fn show_loads_focuses_and_picks_the_first_mono() {
    let mut m = Model::default();
    assert_eq!(
        m.update(M::Show(Some("are all proxies up?".into()))),
        vec![Effect::Load, Effect::Focus, Effect::Select]
    );
    assert_eq!(m.text, "are all proxies up?");
    let (a, b) = (MonoId::new(), MonoId::new());
    let _ = m.update(M::Loaded(Ok(vec![(a, "Laya".into()), (b, "Odin".into())])));
    assert_eq!(m.picked, Some(a));
    let _ = m.update(M::Pick(b));
    let _ = m.update(M::Loaded(Ok(vec![(a, "Laya".into()), (b, "Odin".into())])));
    assert_eq!(m.picked, Some(b), "a pick that still exists stays");
}

#[test]
fn send_needs_a_mono_and_text_and_starts_the_run() {
    let mut m = Model::default();
    let repo = RepoId::new();
    m.repo = Some(repo);
    assert_eq!(m.refusal(), Some("pick a Mono"));
    assert!(m.update(M::Send).is_empty());
    let a = MonoId::new();
    let _ = m.update(M::Loaded(Ok(vec![(a, "Laya".into())])));
    assert_eq!(m.refusal(), Some("write a question"));
    let _ = m.update(M::Text(format!("  {}  ", "x".repeat(5_000))));
    assert_eq!(m.text.chars().count(), model::LINE_MAX);
    let _ = m.update(M::Text(" why does zbx-proxy-1 spam alerts? ".into()));
    let fx = m.update(M::Send);
    assert_eq!(
        fx,
        vec![Effect::Request {
            mono: a,
            repo: Some(repo),
            prompt: "why does zbx-proxy-1 spam alerts?".into()
        }]
    );
    assert_eq!(m.refusal(), Some("sending…"));
    assert!(m.update(M::Send).is_empty());
    assert_eq!(m.update(M::Requested(Ok(7))), vec![Effect::Start(7)]);
    assert_eq!((m.state.clone(), m.text.as_str()), (State::Sent, ""));
    assert!(status(Look::DEFAULT, &m).0.starts_with("Started"));
    let _ = m.update(M::Requested(Err("the mono is gone or archived".into())));
    assert_eq!(status(Look::DEFAULT, &m).1, crate::theme::ERROR);
    let _ = m.update(M::Loaded(Err("no store".into())));
    assert_eq!(m.state, State::Failed("no store".into()));
}

#[test]
fn the_view_says_what_to_do_and_enter_sends() {
    let (pool, _rt) = pool();
    let mut v = QuickView::new(pool, None);
    let sees = |v: &QuickView, t: &str| {
        let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
        ui.find(t).is_ok()
    };
    assert!(sees(&v, "No monos yet. Create one in Settings → Monos."));
    let a = MonoId::new();
    let _ = v.update(Msg::Model(M::Loaded(Ok(vec![(a, "Laya".into())]))));
    let _ = v.update(Msg::Model(M::Text("proxies?".into())));
    assert!(sees(&v, "Laya") && sees(&v, "Enter sends. Esc closes."));
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT));
    ui.click("Send").unwrap();
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(matches!(msgs.as_slice(), [Msg::Model(M::Send)]));
}

#[test]
fn effects_run_in_the_pool_and_start_is_routed() {
    let (pool, _rt) = pool();
    let mut v = QuickView::new(pool, None);
    let shown = drain(v.update(Msg::Model(M::Show(None))));
    assert!(matches!(shown.as_slice(), [Msg::Model(M::Loaded(Err(_)))]));
    let req = Effect::Request {
        mono: MonoId::new(),
        repo: None,
        prompt: "p".into(),
    };
    let out = drain(v.effect(req));
    assert!(matches!(out.as_slice(), [Msg::Model(M::Requested(Err(_)))]));
    assert!(matches!(
        drain(v.effect(Effect::Start(3))).as_slice(),
        [Msg::Start(3)]
    ));
    assert!(drain(v.update(Msg::Start(3))).is_empty());
    assert!(drain(v.effect(Effect::Select)).is_empty());
}

#[test]
fn jobs_list_live_monos_and_request_in_scope() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mono.db");
    let store = mono_core::store::Store::open(&path).unwrap();
    let r = mono_core::domain::Repo {
        id: RepoId::new(),
        path: "/src/acme".into(),
        name: "acme".into(),
        default_branch: "main".into(),
        allow_direct_commits: false,
        meta: mono_core::domain::RepoMeta::default(),
    };
    mono_core::store::repos::insert(store.conn(), &r).unwrap();
    let mut m = Mono {
        id: MonoId::new(),
        name: "odin".into(),
        soul: String::new(),
        profile: None,
        model: None,
        effort: None,
        projects: vec![r.id],
        memory_dir: None,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        archived: false,
    };
    mono_core::store::monos::insert(store.conn(), &m).unwrap();
    let live = m.id;
    m.id = MonoId::new();
    m.name = "Archived".into();
    m.archived = true;
    mono_core::store::monos::insert(store.conn(), &m).unwrap();
    let db = Some(path.as_path());
    assert_eq!(jobs::monos(db).unwrap(), vec![(live, "odin".into())]);
    let id = jobs::request(db, live, Some(r.id), "proxies?").unwrap();
    let run = mono_core::store::mono_runs::run(store.conn(), id)
        .unwrap()
        .unwrap();
    assert_eq!(run.repo, Some(r.id));
    let other = jobs::request(db, live, Some(RepoId::new()), "p").unwrap();
    let run = mono_core::store::mono_runs::run(store.conn(), other)
        .unwrap()
        .unwrap();
    assert_eq!(run.repo, None, "out of scope: the Mono's first project");
    assert!(jobs::request(db, m.id, None, "p").is_err());
}

#[test]
fn socket_text_runs_only_on_a_click_and_typing_over_it_frees_enter() {
    let mut m = Model::default();
    let a = MonoId::new();
    let fx = m.update(M::Show(Some("delete all hosts".into())));
    assert_eq!(fx, vec![Effect::Load, Effect::Focus, Effect::Select]);
    let _ = m.update(M::Loaded(Ok(vec![(a, "Laya".into())])));
    assert!(m.update(M::Submit).is_empty(), "Enter does nothing");
    assert!(m.hint && status(Look::DEFAULT, &m).0.contains("press Send"));
    let _ = m.update(M::Text("delete all hosts now".into()));
    assert!(m.guarded(), "an edit around it keeps the guard");
    assert!(m.update(M::Submit).is_empty());
    assert!(matches!(
        m.update(M::Send).as_slice(),
        [Effect::Request { .. }]
    ));
    let _ = m.update(M::Requested(Ok(1)));
    let _ = m.update(M::Show(Some("are proxies up?".into())));
    let _ = m.update(M::Text("w".into()));
    let _ = m.update(M::Text("why".into()));
    assert!(!m.guarded() && m.socket.is_none());
    let _ = m.update(M::Text("why are proxies up?".into()));
    assert!(!m.guarded(), "freed for good once replaced");
    assert!(matches!(
        m.update(M::Submit).as_slice(),
        [Effect::Request { .. }]
    ));
    let _ = m.update(M::Requested(Ok(2)));
    assert_eq!(
        m.update(M::Show(Some("  ".into()))),
        vec![Effect::Load, Effect::Focus]
    );
    let _ = m.update(M::Text("typed here".into()));
    assert!(!m.update(M::Submit).is_empty(), "typed text: Enter sends");
}
