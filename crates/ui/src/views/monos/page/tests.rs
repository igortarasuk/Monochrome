use super::*;
use crate::testing::simulator;
use mono_core::domain::SessionId;
use time::macros::datetime;

fn mono(name: &str) -> Mono {
    Mono {
        id: MonoId::new(),
        name: name.into(),
        soul: String::new(),
        profile: None,
        model: Some("model-a".into()),
        effort: None,
        projects: Vec::new(),
        memory_dir: None,
        created_at: datetime!(2026-11-01 09:00:00 UTC),
        archived: false,
    }
}

fn listed(title: Option<&str>, ended: bool, interrupted: bool) -> Listed {
    Listed {
        id: SessionId::new(),
        model: "model-a".into(),
        title: title.map(str::to_owned),
        branch: Some("ENG-1-login".into()),
        profile: None,
        started_at: datetime!(2026-11-01 10:05:00 UTC),
        ended_at: ended.then_some(datetime!(2026-11-01 11:00:00 UTC)),
        worktree: None,
        removed_worktree: None,
        synced_tip: None,
        synced_head: None,
        interrupted,
        name: None,
        archived: false,
    }
}

fn loaded(monos: Vec<Mono>, working: Vec<MonoId>) -> (PageModel, Vec<Effect>, RepoId) {
    let acme = RepoId::new();
    let mut p = PageModel::default();
    assert_eq!(p.update(Msg::Opened), vec![Effect::Load(1)]);
    let c = Catalog {
        monos,
        repos: vec![(acme, "acme".into())],
        profiles: Vec::new(),
        working,
    };
    let fx = p.update(Msg::Loaded(1, Ok(c)));
    (p, fx, acme)
}

fn sees(p: &PageModel, texts: &[&str]) {
    let list = VirtualList::token("t", Look::row2);
    let mut ui = simulator(p.view(Look::DEFAULT, &list, &LocalZone::utc()));
    for t in texts {
        assert!(ui.find(*t).is_ok(), "{t}");
    }
}

#[test]
fn a_load_shows_the_first_active_mono_and_reads_its_sessions() {
    let mut old = mono("Ancient");
    old.archived = true;
    let (laya, ops) = (mono("Laya"), mono("Ops"));
    let (mut p, fx, _) = loaded(vec![old, laya.clone(), ops.clone()], vec![ops.id]);
    assert_eq!(fx, vec![Effect::Sessions(1, laya.id)]);
    let rows = p.rows();
    assert_eq!(rows.len(), 2, "archived left out");
    assert_eq!(
        (rows[0].name.as_str(), rows[0].state),
        ("Laya", MonoState::Idle)
    );
    assert_eq!(
        (rows[1].glyph.as_str(), rows[1].state),
        ("O", MonoState::Working)
    );
    assert_eq!(
        p.update(Msg::Select(ops.id)),
        vec![Effect::Sessions(2, ops.id)]
    );
    assert!(
        p.update(Msg::Sessions(1, Ok(vec![]))).is_empty(),
        "old read"
    );
    assert!(p.sessions.is_none());
    let _ = p.update(Msg::Sessions(2, Ok(vec![])));
    assert!(p.update(Msg::Select(ops.id)).is_empty(), "shown already");
    let _ = p.update(Msg::Opened);
    assert!(p.update(Msg::Loaded(1, Err("old".into()))).is_empty());
    let c = Catalog {
        monos: vec![ops.clone()],
        ..Catalog::default()
    };
    let fx = p.update(Msg::Loaded(2, Ok(c)));
    assert_eq!(fx, vec![Effect::Sessions(3, ops.id)], "kept and read again");
}

#[test]
fn new_session_prepares_once_and_a_refusal_is_shown() {
    let laya = mono("Laya");
    let (mut p, _, acme) = loaded(vec![laya.clone()], vec![]);
    assert_eq!(p.update(Msg::NewSession), vec![Effect::Prepare(laya.id)]);
    assert!(p.update(Msg::NewSession).is_empty(), "one at a time");
    let h = Handoff {
        repo: acme,
        project: "acme".into(),
        title: "Laya · acme".into(),
        start: Box::new(crate::views::monos::start::MonoStart {
            mono: laya,
            repo: acme,
            profile: None,
            files: Vec::new(),
            parent: None,
            run: None,
        }),
    };
    assert_eq!(
        p.update(Msg::Prepared(Ok(h.clone()))),
        vec![Effect::Start(h.clone())]
    );
    let _ = p.update(Msg::NewSession);
    let _ = p.update(Msg::Prepared(Err("Laya has no project".into())));
    sees(&p, &["Laya has no project"]);
    for m in [Msg::Start(h), Msg::OpenSettings] {
        assert!(p.update(m).is_empty(), "routed by the app");
    }
    let mut empty = PageModel::default();
    assert!(empty.update(Msg::NewSession).is_empty(), "no mono shown");
}

#[test]
fn the_page_shows_the_mono_its_knobs_projects_and_sessions() {
    let mut laya = mono("Laya");
    let (p, _, _) = loaded(vec![], vec![]);
    sees(
        &p,
        &["No monos yet. Create one in Settings → Monos.", "Settings"],
    );
    sees(&PageModel::default(), &["Reading monos…"]);
    let (mut p, _, acme) = loaded(vec![laya.clone()], vec![laya.id]);
    sees(
        &p,
        &[
            "Laya",
            "Working",
            "Projects: none",
            "New session",
            "Reading sessions…",
        ],
    );
    let knobs = "Profile: not set · Model: model-a · Effort: not set".to_owned();
    sees(&p, &[knobs.as_str()]);
    laya.projects = vec![acme];
    let c = Catalog {
        monos: vec![laya],
        repos: vec![(acme, "acme".into())],
        ..Catalog::default()
    };
    let _ = p.update(Msg::Opened);
    let _ = p.update(Msg::Loaded(2, Ok(c)));
    let rows = vec![
        listed(Some("Fix the login"), false, false),
        listed(None, true, true),
        listed(Some("Done"), true, false),
    ];
    let seq = p.sessions_seq;
    let _ = p.update(Msg::Sessions(seq, Ok(rows)));
    sees(&p, &["Projects: acme", "Idle", "Fix the login", "Session"]);
    sees(&p, &["model-a • ENG-1-login • 2026-11-01 10:05 • Working…"]);
    sees(
        &p,
        &["model-a • ENG-1-login • 2026-11-01 10:05 • interrupted"],
    );
    sees(&p, &["model-a • ENG-1-login • 2026-11-01 10:05 • ended"]);
    let _ = p.update(Msg::Sessions(seq, Ok(vec![])));
    sees(&p, &["No sessions yet."]);
    let _ = p.update(Msg::Sessions(seq, Err("disk".into())));
    sees(&p, &["disk"]);
    let mut broken = PageModel::default();
    let _ = broken.update(Msg::Opened);
    let _ = broken.update(Msg::Loaded(1, Err("the settings are not open".into())));
    sees(&broken, &["the settings are not open"]);
}

#[test]
fn presses_send_new_session_and_settings() {
    let (p, _, _) = loaded(vec![mono("Laya")], vec![]);
    let list = VirtualList::token("t", Look::row2);
    let mut ui = simulator(p.view(Look::DEFAULT, &list, &LocalZone::utc()));
    ui.click("New session").unwrap();
    ui.click("Settings").unwrap();
    let msgs: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(msgs.as_slice(), [Msg::NewSession, Msg::OpenSettings]),
        "{msgs:?}"
    );
}

#[test]
fn a_session_foot_wears_the_offset_of_its_own_side_of_a_switch() {
    let kyiv = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    let mut s = listed(None, true, false);
    s.started_at = datetime!(2026-07-15 12:05 UTC);
    assert!(
        foot(&s, &kyiv).contains("2026-07-15 15:05"),
        "{}",
        foot(&s, &kyiv)
    );
    s.started_at = datetime!(2026-01-15 12:05 UTC);
    assert!(
        foot(&s, &kyiv).contains("2026-01-15 14:05"),
        "{}",
        foot(&s, &kyiv)
    );
}
