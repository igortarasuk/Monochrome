use super::*;
use crate::icons::ui::Ui;
use crate::testing::simulator;
use crate::views::repo::model::TreeId;
use crate::views::repo::model::fixtures::loaded;
use crate::views::repo::tests::{click, view_with_model as view_with};
use crate::views::repo::*;

fn sized(ui: f32) -> Look {
    Look {
        ui,
        mono: ui + 1.0,
        ..Look::DEFAULT
    }
}

#[test]
fn the_tab_row_fits_the_pane_at_its_minimum_with_either_font() {
    let tabs = WorkspaceTab::ALL.map(WorkspaceTab::title);
    let tab_room =
        |l: Look| crate::layout::WORKSPACE_MIN - 2.0 * HEADER_PAD - l.chip() + kit::tabs::GAP;
    let extra = kit::tabs::EXTRA;
    for ui in [13.0, 16.0] {
        let l = sized(ui);
        let room = tab_room(l);
        let used =
            |t: &[String]| -> f32 { t.iter().map(|s| chrome::ui_width(s, ui) + extra).sum() };
        let whole: Vec<String> = tabs.iter().map(|s| (*s).to_owned()).collect();
        let fit = fitted_labels(l, &tabs, room, extra);
        assert!(used(&fit) <= room, "{ui} px {tabs:?}: {fit:?}");
        assert_eq!(fit.len(), tabs.len(), "no label is dropped");
        if used(&whole) > room {
            assert!(fit.last().unwrap().ends_with('…'), "{ui} px: {fit:?}");
            assert_eq!(fit[0], tabs[0], "the first label stays whole");
        }
    }
    let whole: f32 = tabs
        .iter()
        .map(|t| chrome::ui_width(t, 16.0) + kit::tabs::EXTRA)
        .sum();
    let room = tab_room(sized(16.0));
    assert!(whole > room, "the case this guards: {whole} > {room}");
}

#[test]
fn the_workspace_tabs_are_drawn_cut_not_wrapped_in_a_minimum_pane() {
    let (mut v, _rt) = view_with(loaded());
    v.model.workspace = WorkspaceTab::Explorer;
    let size = iced::Size::new(crate::layout::WORKSPACE_MIN, 600.0);
    let l = sized(16.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.workspace(l));
    assert!(ui.find("Sessions").is_ok(), "the first tab stays whole");
    assert!(ui.find("Changes").is_err(), "the last is cut");
    drop(ui);
    let wide = iced::Size::new(900.0, 600.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), wide, v.workspace(l));
    for t in ["Sessions", "Explorer", "Changes"] {
        assert!(ui.find(t).is_ok(), "{t}");
    }
}

#[test]
fn other_devices_follow_the_own_rows_and_scroll_with_them() {
    use mono_core::store::shares::RemoteSession;
    let (mut v, _rt) = view_with(loaded());
    let one = |s: &str, state: &str| RemoteSession {
        tenant: "personal:dev".into(),
        session: s.into(),
        origin: Some("dev · desktop-19c2".into()),
        state: state.into(),
        at: "2026-11-14T14:02:00Z".into(),
    };
    let remote = vec![one("9b2d0c11", "ended"), one("4f7e3a90", "live")];
    let personal = mono_agents::harness::profiles::Profile {
        name: "Personal".into(),
        config_dir: "/home/u/.claude-personal".into(),
        git: None,
    };
    v.session_page.choose(crate::views::session::Launch {
        profile: Some(personal.clone()),
        profiles: vec![personal],
        ..crate::views::session::Launch::default()
    });
    let _ = v.set_window_profile(Some("Personal".into()));
    v.start.loaded = std::sync::Arc::new(start::Loaded {
        remote: remote.clone(),
        tenants: vec![("personal:dev".into(), "/home/u/.claude-personal".into())],
        ..(*v.start.loaded).clone()
    });
    let l = Look::DEFAULT;
    assert!(
        simulator(v.sessions(l)).find(remote::HEAD).is_ok(),
        "no own rows"
    );
    v.model.sessions = sessions::tests::fake();
    {
        let mut ui = simulator(v.sessions(l));
        let last = ui.find("Fix the login").unwrap().bounds();
        let head = ui.find(remote::HEAD).unwrap().bounds();
        let gap = head.y - last.y;
        assert!(
            gap > 0.0 && gap < kit::row::row3(l) + remote::head_h(l),
            "{gap}"
        );
        assert!(ui.find("session 4f7e3a90").is_ok());
    }
    let many: Vec<_> = (0..40)
        .map(|i| sessions::SessionRow {
            title: format!("old session {i}"),
            ..sessions::tests::fake()[0].clone()
        })
        .collect();
    v.model.sessions = many;
    let size = iced::Size::new(400.0, 600.0);
    let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, v.sessions(l));
    let head = ui.find(remote::HEAD).map(|h| h.bounds().y).ok();
    assert!(
        head.is_none_or(|y| y >= size.height),
        "below the own rows, out of view until scrolled: {head:?}"
    );
    let picks = remote::Picks::default();
    let others = remote::shown(&remote, &remote::Placed::Unread);
    let face = v.session_page.model.face;
    let el = container(remote::view(l, &others, (&picks, face), |a| a).unwrap()).id("remote");
    let mut ui = simulator(el);
    let b = ui.find(iced::widget::Id::new("remote")).unwrap().bounds();
    assert!(
        (b.height - remote::height(l, &others, &picks)).abs() < 0.5,
        "{b:?}"
    );
}

#[test]
fn sessions_tab_lists_newest_first_and_searches() {
    let (mut v, _rt) = view_with(loaded());
    assert!(
        simulator(v.sessions(Look::DEFAULT))
            .find("no sessions yet")
            .is_ok()
    );
    v.model.sessions = sessions::tests::fake();
    let l = Look::DEFAULT;
    let mut ui = simulator(v.sessions(l));
    let order = ["Write the README", "Review graph", "Fix the login"];
    let ys: Vec<f32> = order
        .iter()
        .map(|t| ui.find(*t).unwrap_or_else(|_| panic!("{t}")).bounds().y)
        .collect();
    for w in ys.windows(2) {
        assert!((w[1] - w[0] - kit::row::row3(l)).abs() < 0.5, "{ys:?}");
    }
    let feet = ["acme", "acme/feat/graph", "acme/ENG-1-login"];
    for (foot, y) in feet.iter().zip(&ys) {
        let m = ui.find(*foot).unwrap_or_else(|_| panic!("{foot}")).bounds();
        assert!(m.y > *y && m.y < y + kit::row::row3(l), "{foot} under");
    }
    let search = ui
        .find(iced::widget::Id::new(SESSION_SEARCH))
        .unwrap()
        .bounds();
    assert!((search.height - l.ctrl()).abs() < 0.5, "{search:?}");
    assert!(search.y + search.height <= ys[0], "{search:?}");
    assert!(ui.find("Start agent").is_err() && ui.find("Start").is_err());
    assert!(ui.find("Working…").is_err());
    ui.click("Search sessions").unwrap();
    ui.typewrite("graph");
    let msgs: Vec<_> = ui.into_messages().collect();
    assert!(
        msgs.iter()
            .any(|m| matches!(m, Msg::Model(model::Msg::SessionQuery(q)) if q == "g")),
        "{msgs:?}"
    );
    let _ = v.update(model::Msg::SessionQuery("graph".into()).into());
    {
        let mut ui = simulator(v.sessions(Look::DEFAULT));
        assert!(ui.find("Review graph").is_ok());
        assert!(ui.find("Fix the login").is_err());
    }
    let _ = v.update(model::Msg::SessionQuery("zzz".into()).into());
    assert!(
        simulator(v.sessions(Look::DEFAULT))
            .find("no match")
            .is_ok()
    );
}

#[test]
fn the_plus_opens_the_card_whose_start_starts_and_esc_closes_it() {
    let (mut v, _rt) = view_with(loaded());
    v.model.workspace = WorkspaceTab::Sessions;
    let l = Look::DEFAULT;
    let plus = crate::testing::ph(Ui::Plus);
    let mut ui = simulator(v.workspace(l));
    assert!(ui.find(crate::testing::ph(Ui::Funnel).as_str()).is_ok());
    ui.click(plus.as_str()).unwrap();
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(msgs.as_slice(), [Msg::Start(start::Msg::New)]),
        "{msgs:?}"
    );
    for m in msgs {
        let _ = v.update(m);
    }
    assert!(v.start.card.is_some(), "the + opens the card");
    let mut ui = simulator(v.sessions(l));
    for chip in ["model —", "Own worktree"] {
        assert!(ui.find(chip).is_ok(), "{chip} in the card");
    }
    ui.click("Start").unwrap();
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert!(
        matches!(msgs.as_slice(), [Msg::Start(start::Msg::Press)]),
        "the same start message: {msgs:?}"
    );
    let _ = v.apply(model::Msg::Escape);
    assert!(v.start.card.is_none(), "Esc cancels");
    assert!(!v.start_escape(), "nothing left to close");
    v.model.workspace = WorkspaceTab::Explorer;
    let mut ui = simulator(v.workspace(l));
    assert!(ui.find(plus.as_str()).is_err(), "Sessions only");
}

#[test]
fn clicking_a_group_folds_it() {
    let (v, _rt) = view_with(loaded());
    let msgs = click(v.changes(Look::DEFAULT), "CHANGES");
    assert!(
        matches!(
            msgs.as_slice(),
            [model::Msg::Toggle(TreeId::Section(model::Group::Changes))]
        ),
        "{msgs:?}"
    );
}
