use super::*;
use crate::testing::simulator;
use crate::views::repo::model::fixtures::loaded;
use crate::views::repo::tests::{click, main, on, rebasing, view_at, view_with_model as view_with};
use crate::views::repo::*;
use mono_git::state::{HeadState, Op};

#[test]
fn the_sparkle_asks_for_a_message_and_without_a_session_says_why_in_the_card() {
    let (mut v, _rt) = view_with(loaded());
    let spark = crate::testing::ph(crate::icons::ui::Ui::Sparkle);
    let msgs = click(v.changes(Look::DEFAULT), &spark);
    assert!(
        matches!(
            msgs.as_slice(),
            [model::Msg::Generate(model::Generate::Commit)]
        ),
        "{msgs:?}"
    );
    let t = v.update(Msg::Model(model::Msg::Generate(model::Generate::Commit)));
    for m in crate::testing::drain(t) {
        let _ = v.update(m);
    }
    assert_eq!(
        v.model.commit.generate_note(model::Generate::Commit),
        Some(NO_SESSION)
    );
    assert_eq!(v.model.commit.generating(), None);
    assert!(simulator(v.changes(Look::DEFAULT)).find(NO_SESSION).is_ok());
}

fn with_fake_sessions(v: RepoView) -> RepoView {
    let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
    v.with_sessions(Arc::new(fake), SessionEnv::default())
}

#[test]
fn resolve_with_agent_opens_the_session_page_with_the_ways_out() {
    for head in [rebasing(), HeadState::Merging { into: "dev".into() }] {
        let (v, _rt) = view_at(head, true);
        let mut v = with_fake_sessions(v);
        let msgs = click(v.changes(Look::DEFAULT), "Resolve with agent");
        assert!(matches!(
            msgs.as_slice(),
            [model::Msg::Panel {
                generation: 1,
                act: model::PanelAct::Resolve
            }]
        ));
        for m in msgs {
            let _ = v.apply(m);
        }
        assert_eq!(v.model.tabs.active(), Some(&Tab::Session));
        let page = &v.session_page.model;
        assert!(page.resolving());
        let id = page.active.unwrap();
        assert!(matches!(
            &page.agent(id).unwrap().state,
            session::model::RunState::Failed(w) if w.contains("not open")
        ));
        let mut ui = simulator(main(&v));
        let mut all = Vec::new();
        let _ = ui.find(|c: iced_test::selector::Candidate<'_>| {
            if let iced_test::selector::Candidate::Text { content, .. } = c {
                all.push(content.to_owned());
            }
            None::<iced_test::selector::Target>
        });
        assert!(
            !all.iter().any(|t| t == "Resolve with agent"),
            "not on the page"
        );
        assert!(all.iter().any(|t| t.starts_with("Abort")), "{all:?}");
    }
}

#[test]
fn a_second_resolve_press_shows_the_live_session() {
    let (v, _rt) = view_at(rebasing(), true);
    let mut v = with_fake_sessions(v);
    let agents = |v: &RepoView| {
        v.session_page
            .model
            .tabs
            .iter()
            .filter(|t| matches!(t.kind, session::model::Kind::Agent(_)))
            .count()
    };
    let press = model::Msg::Panel {
        generation: 1,
        act: model::PanelAct::Resolve,
    };
    let _ = v.apply(press.clone());
    assert_eq!(v.session_page.model.resolve_live(), None);
    let _ = v.apply(press.clone());
    assert_eq!(agents(&v), 2);
    let _ = v.session_page.model.start_agent("fake", true);
    let live = v.session_page.model.resolve_live().unwrap();
    let _ = v.update(Msg::Session(session::Msg::NewShell));
    let _ = v.apply(press);
    assert_eq!(agents(&v), 3, "no new session");
    assert_eq!(v.session_page.model.active, Some(live));
    let msgs = click(v.changes(Look::DEFAULT), "Resolve with agent");
    assert!(msgs.is_empty(), "the button is greyed");
}

#[test]
fn a_running_panel_offers_no_resolve_press() {
    let (mut v, _rt) = view_at(rebasing(), false);
    let _ = v.apply(model::Msg::Panel {
        generation: 1,
        act: model::PanelAct::Op(Op::RebaseSkip),
    });
    let msgs = click(v.changes(Look::DEFAULT), "Resolve with agent");
    assert!(msgs.is_empty());
    let (v, _rt) = view_at(on("feat"), false);
    assert!(
        simulator(v.changes(Look::DEFAULT))
            .find("Resolve with agent")
            .is_err()
    );
}

#[test]
fn a_new_terminal_opens_the_page_and_ctrl_w_closes_its_tab() {
    let (v, _rt) = view_with(loaded());
    let mut v = with_fake_sessions(v);
    assert!(v.session_close().is_none());
    assert!(v.session_zoom().is_none());
    let _ = v.new_terminal();
    assert_eq!(v.model.tabs.active(), Some(&Tab::Session));
    assert!(v.session_zoomable());
    assert!(simulator(main(&v)).find("SHELL is not set").is_ok());
    let _ = v.session_zoom().unwrap();
    assert!(v.session_zoomed());
    let tab = v.session_page.model.active.unwrap();
    assert!(!v.terminal_keys(), "a failed shell has no grid");
    let frame = Arc::new(session::grid::GridSnap::default());
    let _ = v.update(Msg::Session(session::Msg::Frame(tab, frame)));
    assert!(v.terminal_keys());
    let _ = v.session_close().unwrap();
    assert!(v.session_page.model.tabs.is_empty());
    assert!(!v.session_zoomed());
    assert!(v.session_close().is_none());
    v.rename("renamed".into());
    let _ = v.new_terminal();
    let t = &v.session_page.model.tabs[0];
    assert_eq!(t.title, "renamed — shell");
    v.follow(Look::DEFAULT);
}
