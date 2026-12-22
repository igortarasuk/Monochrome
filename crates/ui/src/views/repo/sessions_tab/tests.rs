use std::sync::Arc;

use mono_core::events::Bus;
use mono_core::store::shares::RemoteSession;

use super::*;
use crate::pool::Pool;
use crate::testing::drain;
use crate::views::repo::model::fixtures::loaded;
use crate::views::repo::remote::{self, Act};

const ENDED: &str = "7c1e4a2b-0000-4000-8000-000000000001";
const CONVERSATION: &str = "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e51";

fn remote_row(session: &str, state: &str) -> RemoteSession {
    RemoteSession {
        tenant: "personal:dev".into(),
        session: session.into(),
        origin: Some("dev · desktop-19c2".into()),
        state: state.into(),
        at: "2026-11-14T14:02:00Z".into(),
    }
}

fn settle(v: &mut RepoView, t: Task<Msg>) {
    let mut queue = drain(t);
    while let Some(m) = queue.pop() {
        queue.extend(drain(v.update(m)));
    }
}

fn view() -> (tempfile::TempDir, RepoView, tokio::runtime::Runtime) {
    let dir = crate::testing::temp_repo();
    let git = crate::testing::isolated_git(&dir.path().join("home"));
    let root = dir.path().join("repo");
    let s = jobs::start(&root, Bus::new(), None, None, git, None)
        .unwrap()
        .0;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut v = RepoView::new(
        mono_core::domain::RepoId::new(),
        "r".into(),
        root,
        Some(dir.path().join("monochrome.db")),
        Pool::new(rt.handle().clone()),
        Bus::new(),
        crate::testing::wiring(),
    );
    v.model = loaded();
    v.session = Some(s);
    let personal = mono_agents::harness::profiles::Profile {
        name: "Personal".into(),
        config_dir: dir.path().join("cfg"),
        git: None,
    };
    v.session_page.choose(crate::views::session::Launch {
        profile: Some(personal.clone()),
        profiles: vec![personal],
        ..crate::views::session::Launch::default()
    });
    let _ = v.set_window_profile(Some("Personal".into()));
    Arc::make_mut(&mut v.start.loaded).remote =
        vec![remote_row(ENDED, "ended"), remote_row("4f7e3a90", "live")];
    (dir, v, rt)
}

fn press(v: &mut RepoView, act: Act) -> Task<Msg> {
    v.update(Msg::Start(start::Msg::Remote(act)))
}

#[test]
fn continue_without_a_window_profile_does_nothing() {
    let (_dir, mut v, _rt) = view();
    v.session_page
        .choose(crate::views::session::Launch::default());
    let _ = v.set_window_profile(None);
    let _ = press(&mut v, Act::Pick(ENDED.into()));
    assert_eq!(press(&mut v, Act::Continue(ENDED.into())).units(), 0);
    assert_eq!(v.start.remote.busy, None, "no profile, no sync folder");
}

#[test]
fn continue_on_a_live_row_does_nothing_and_without_a_sync_client_the_row_says_why() {
    let (_dir, mut v, _rt) = view();
    assert!(
        press(&mut v, Act::Continue("4f7e3a90".into())).units() == 0,
        "AS1: live"
    );
    let _ = press(&mut v, Act::Pick(ENDED.into()));
    assert_eq!(v.start.remote.pick.as_deref(), Some(ENDED));
    let t = press(&mut v, Act::Continue(ENDED.into()));
    assert_eq!(v.start.remote.busy.as_deref(), Some(ENDED));
    assert!(
        press(&mut v, Act::Continue(ENDED.into())).units() == 0,
        "one restore at a time"
    );
    settle(&mut v, t);
    assert_eq!(v.start.remote.busy, None);
    let row = &v.start.loaded.remote[0];
    assert_eq!(
        remote::off_reason(row, &v.start.remote),
        Some(mono_sync::control::ControlError::NotRunning.to_string()),
        "the real call without a sync client"
    );
}

#[test]
fn a_restored_session_opens_its_tab_ready_to_resume_in_its_folder() {
    let (dir, mut v, _rt) = view();
    let cwd = dir.path().join("repo");
    let back = mono_sync::control::Continued {
        session: ENDED.into(),
        conversation: CONVERSATION.into(),
        cwd: cwd.clone(),
        repo: v.id.0.to_string(),
        title: Some("Release notes draft".into()),
        branch: Some("main".into()),
        model: "claude-sonnet-5-5".into(),
        transcript: dir.path().join("t.jsonl"),
        lines: 28,
    };
    v.start.remote.pick = Some(ENDED.into());
    let t = v.update(Msg::Start(start::Msg::Continued(
        ENDED.into(),
        Ok(Arc::new(back.clone())),
    )));
    drop(drain(t));
    let id = SessionId(ENDED.parse().unwrap());
    let tab = v
        .session_page
        .model
        .tab_of(id)
        .expect("a tab for the session");
    let a = v.session_page.model.agent(tab).unwrap();
    assert_eq!(
        a.origin.resume_id.as_deref(),
        Some(CONVERSATION),
        "--resume target"
    );
    assert_eq!(a.origin.cwd.as_deref(), Some(cwd.as_path()));
    assert_eq!(
        v.session_page.model.tab(tab).map(|t| t.title.as_str()),
        Some("Release notes draft")
    );
    assert_eq!(v.start.remote.pick, None);
    let elsewhere = mono_sync::control::Continued {
        session: "11111111-0000-4000-8000-000000000003".into(),
        repo: mono_core::domain::RepoId::new().0.to_string(),
        ..back
    };
    let t = v.update(Msg::Start(start::Msg::Continued(
        elsewhere.session.clone(),
        Ok(Arc::new(elsewhere)),
    )));
    drop(drain(t));
    assert_eq!(v.start.notice.as_deref(), Some(remote::ELSEWHERE));
    let refused = mono_sync::control::ControlError::Locked("locked: no key".into()).to_string();
    let _ = v.update(Msg::Start(start::Msg::Continued(
        ENDED.into(),
        Err(refused.clone()),
    )));
    assert_eq!(
        remote::off_reason(&v.start.loaded.remote[0], &v.start.remote),
        Some(refused)
    );
}
