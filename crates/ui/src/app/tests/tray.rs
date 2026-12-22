use super::*;
use crate::app::alerts::{ALLOW, AlertMsg, DENY, OPEN};
use crate::app::tray::{DISMISS, Placement};
use crate::notify::Target;
use crate::testing::{asked, exits};
use crate::tray::Event as TrayEvent;
use crate::views::session::model::{ARM, Header};
use mono_agents::harness::SessionEvent;

const ASK: &str = include_str!("../../../../../tests/fixtures/claude/permission-ask.jsonl");
const QUESTION: &str = include_str!("../../../../../tests/fixtures/claude/ask-user-question.jsonl");

fn permission_ask() -> SessionEvent {
    ASK.lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| matches!(e, SessionEvent::PermissionAsked(_)))
        .unwrap()
}

fn seat(app: &mut App, repo: RepoId, events: Vec<SessionEvent>) -> Target {
    let tab = project(app, repo)
        .session_page
        .seat_agent(Header::default(), None, events);
    Target::Session { repo, tab }
}

fn asking() -> (App, tokio::runtime::Runtime, Vec<RepoId>, Target) {
    let (mut app, rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[1]).into()));
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    let target = seat(&mut app, ids[1], vec![permission_ask()]);
    app.window_state.tray.up = Some(true);
    (app, rt, ids, target)
}

fn asking_closed() -> (App, tokio::runtime::Runtime, Vec<RepoId>, Target) {
    let (mut app, rt, ids, target) = asking();
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[0]).into()));
    let _ = app.update(Message::CloseRequested);
    assert_eq!(app.window_state.main, None);
    (app, rt, ids, target)
}

fn popup(app: &App) -> iced_test::Simulator<'_, Message> {
    let (id, _) = app.window_state.popup.expect("the popup is open");
    iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(352.0, 640.0),
        app.view_of(id),
    )
}

fn arm(app: &mut App, target: Target) {
    let Target::Session { repo, tab } = target else {
        unreachable!()
    };
    project(app, repo).session_page.model.age_asks(tab, ARM * 2);
}

fn permit_from_popup(app: &App, label: &str, target: Target) -> Message {
    let mut ui = popup(app);
    ui.click(label).unwrap();
    ui.into_messages()
        .find(|m| matches!(m, Message::Alert(AlertMsg::Permit(t, ..)) if *t == target))
        .expect("the button answers the request from the popup")
}

#[test]
fn without_a_tray_closing_the_window_quits_as_before() {
    let (mut app, _rt) = app();
    assert_eq!(app.window_state.tray.up, None);
    let main = app.window_state.main;
    let quits = app.update(Message::CloseRequested);
    assert!(
        exits(quits),
        "with no icon to come back from, closing quits"
    );
    assert_eq!(
        app.window_state.tray.up,
        Some(false),
        "tests never put an icon up"
    );
    assert_eq!(
        app.window_state.main, main,
        "the window is not closed to a tray that is not there"
    );
}

#[test]
fn with_a_tray_closing_the_window_keeps_the_app_and_the_tray_opens_it_again() {
    let (mut app, _rt, _) = with_file("a.txt", true);
    app.window_state.tray.up = Some(true);
    app.window_state.focused = true;
    let main = app.window_state.main.expect("booted with its window");
    let _ = app.update(Message::Closing(window::Id::unique()));
    assert_eq!(
        app.window_state.main,
        Some(main),
        "another window's close is not ours"
    );
    let closed = app.update(Message::Closing(main));
    assert!(!exits(closed), "the app stays");
    assert_eq!(app.window_state.main, None);
    assert!(!app.window_state.focused);
    assert!(
        app.window_state.quit.is_none(),
        "unsaved files stay open in the app: nothing to ask"
    );
    let _ = app.update(Message::Chord(
        Chord::ctrl(Key::Char('w')),
        iced::event::Status::Ignored,
    ));
    let _ = app.update(Message::Focus(main, true));
    assert!(
        !app.window_state.focused,
        "keys and focus of the popup are not the window's"
    );
    let placed = Placement {
        size: SIZE,
        maximized: false,
    };
    let _ = app.update(Message::Placed(main, placed));
    let _ = app.update(Message::Tray(TrayEvent::Open));
    let again = app.window_state.main.expect("the tray opens the window");
    assert_ne!(again, main, "a new window");
    let _ = app.update(Message::Tray(TrayEvent::Open));
    assert_eq!(
        app.window_state.main,
        Some(again),
        "an open window is only raised"
    );
}

#[test]
fn closing_to_the_tray_lets_go_of_held_keys_and_a_dragged_splitter() {
    let (mut app, _rt) = app();
    app.window_state.tray.up = Some(true);
    let _ = app.update(Message::Modifiers(keyboard::Modifiers::SHIFT));
    let _ = app.update(Message::SplitterPressed);
    assert!(app.sides.splitter.dragging());
    let _ = app.update(Message::CloseRequested);
    assert_eq!(app.window_state.main, None);
    assert_eq!(app.window_state.modifiers, keyboard::Modifiers::default());
    assert!(!app.sides.splitter.dragging(), "no drag is left listening");
}

const SIZE: iced::Size = iced::Size::new(900.0, 700.0);
const FIRST: iced::Size = iced::Size::new(1280.0, 800.0);

fn closed_as(app: &mut App, size: iced::Size, maximized: bool) -> window::Id {
    let main = app.window_state.main.expect("the window is open");
    let seen = asked(app.update(Message::CloseRequested), size, maximized);
    assert_eq!(
        (seen.sizes, seen.maximized),
        (1, 1),
        "the window is measured"
    );
    assert!(seen.closed.is_empty(), "and closed only once it was");
    let Some(Message::Placed(id, placed)) = seen.outputs.into_iter().next() else {
        panic!("the measurements are handed to the app");
    };
    assert_eq!((id, placed), (main, Placement { size, maximized }));
    let done = asked(app.update(Message::Placed(id, placed)), size, maximized);
    assert_eq!(done.closed, [main]);
    main
}

#[test]
fn the_window_opens_again_with_the_size_it_had() {
    let (mut app, _rt) = app();
    app.window_state.tray.up = Some(true);
    let first = app.main_settings();
    assert_eq!(first.size, FIRST);
    assert!(matches!(first.position, window::Position::Default));
    assert!(!first.maximized);
    let main = closed_as(&mut app, SIZE, false);
    assert_eq!(app.window_state.main, None);
    let again = app.main_settings();
    assert_eq!(again.size, SIZE);
    assert!(!again.maximized);
    assert!(
        matches!(again.position, window::Position::Default),
        "the position is the system's: a saved one may be on a monitor that is gone"
    );
    assert_eq!(again.min_size, first.min_size, "the rest stays as it was");
    let _ = app.update(Message::Tray(TrayEvent::Open));
    assert_ne!(app.window_state.main, Some(main), "a window of its own");
}

#[test]
fn a_maximized_window_comes_back_maximized_at_the_size_it_had_before() {
    let (mut app, _rt) = app();
    app.window_state.tray.up = Some(true);
    let screen = iced::Size::new(2560.0, 1400.0);
    let _ = closed_as(&mut app, screen, true);
    let again = app.main_settings();
    assert!(again.maximized);
    assert_eq!(
        again.size, FIRST,
        "the screen is not the size to restore to"
    );
    let _ = app.update(Message::Tray(TrayEvent::Open));
    let _ = closed_as(&mut app, SIZE, false);
    let _ = app.update(Message::Tray(TrayEvent::Open));
    let _ = closed_as(&mut app, screen, true);
    let again = app.main_settings();
    assert!(again.maximized);
    assert_eq!(again.size, SIZE, "the last size it had when it was not");
}

#[test]
fn an_open_request_before_the_measurements_keeps_the_window() {
    let (mut app, _rt) = app();
    app.window_state.tray.up = Some(true);
    let main = app.window_state.main.expect("the window is open");
    let seen = asked(app.update(Message::CloseRequested), SIZE, false);
    let Some(Message::Placed(id, placed)) = seen.outputs.into_iter().next() else {
        panic!("the measurements are handed to the app");
    };
    assert_eq!(
        app.window_state.main, None,
        "closing: keys and clicks are not the window's"
    );
    let _ = app.update(Message::Tray(TrayEvent::Open));
    assert_eq!(
        app.window_state.main,
        Some(main),
        "the window still open is the one shown"
    );
    let late = asked(app.update(Message::Placed(id, placed)), SIZE, false);
    assert!(
        late.closed.is_empty(),
        "the window that was asked for stays"
    );
    assert_eq!(app.window_state.main, Some(main));
    assert_eq!(
        app.main_settings().size,
        FIRST,
        "its measurements are not kept for a window that did not close"
    );
    let _ = closed_as(&mut app, SIZE, false);
    assert_eq!(
        app.window_state.main, None,
        "it closes as before when asked again"
    );
}

#[test]
fn quit_from_the_tray_asks_about_unsaved_files_in_the_window() {
    let (mut app, _rt, _) = with_file("a.txt", true);
    app.window_state.tray.up = Some(true);
    let _ = app.update(Message::CloseRequested);
    assert_eq!(app.window_state.main, None);
    let _ = app.update(Message::Tray(TrayEvent::Quit));
    assert!(
        app.window_state.main.is_some(),
        "the question needs the window"
    );
    assert_eq!(app.window_state.quit, Some(false));
    assert!(found(&app, "Save changes to a.txt?"));
    let _ = app.update(Message::CloseRequested);
    assert!(
        app.window_state.main.is_some(),
        "the question is answered first"
    );
    let msgs = clicked(&app, "Cancel");
    apply(&mut app, msgs);
    assert!(app.window_state.quit.is_none());
    let _ = app.update(Message::CloseRequested);
    assert_eq!(
        app.window_state.main, None,
        "after Cancel the window closes to the tray again"
    );
}

#[test]
fn quit_from_the_tray_with_nothing_unsaved_quits_with_the_window_closed() {
    let (mut app, _rt) = app();
    app.window_state.tray.up = Some(true);
    let _ = app.update(Message::CloseRequested);
    assert_eq!(app.window_state.main, None);
    let quits = app.update(Message::Tray(TrayEvent::Quit));
    assert!(
        app.window_state.main.is_none(),
        "nothing to ask: no window needed"
    );
    assert!(exits(quits));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_wake_runs_the_update_that_takes_a_queued_click_and_opens_the_window() {
    let (mut app, _rt, ids, target) = asking_closed();
    crate::notify::queue_click(target);
    let _ = app.update(Message::Tray(TrayEvent::Wake));
    assert!(
        app.window_state.main.is_some(),
        "the click opens the closed window"
    );
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    assert!(app.window_state.popup.is_none(), "which shows the ask now");
}

#[test]
fn a_wake_alone_changes_nothing() {
    let (mut app, _rt) = app();
    app.window_state.tray.up = Some(true);
    let _ = closed_as(&mut app, SIZE, false);
    let _ = app.update(Message::Tray(TrayEvent::Wake));
    assert_eq!(app.window_state.main, None, "the window stays closed");
    assert!(app.window_state.popup.is_none());
}

#[test]
fn a_click_on_a_project_that_is_gone_still_opens_the_window() {
    let (mut app, _rt, ids, target) = asking_closed();
    app.projects.remove(&ids[1]);
    let _ = app.update(Message::Alert(AlertMsg::Toast(target)));
    assert!(app.window_state.main.is_some());
}

#[test]
fn a_tray_that_went_away_brings_the_window_back_and_leaves_an_open_one_alone() {
    let (mut app, _rt) = app();
    app.window_state.tray.up = Some(true);
    let first = closed_as(&mut app, SIZE, false);
    let _ = app.update(Message::Tray(TrayEvent::Lost));
    let again = app
        .window_state
        .main
        .expect("without the tray the window has to be there");
    assert_ne!(again, first);
    let _ = app.update(Message::Tray(TrayEvent::Lost));
    assert_eq!(
        app.window_state.main,
        Some(again),
        "an open window is left as it is"
    );
}

#[test]
fn a_late_focus_loss_of_the_popup_is_not_the_windows() {
    let (mut app, _rt, _, _) = asking_closed();
    let (popup, _) = app.window_state.popup.expect("the ask opens the popup");
    let _ = app.update(Message::Tray(TrayEvent::Open));
    let main = app.window_state.main.expect("the window is open");
    let _ = app.update(Message::Focus(main, true));
    assert!(app.window_state.focused);
    let _ = app.update(Message::Focus(popup, false));
    assert!(
        app.window_state.focused,
        "the popup closing says nothing of the window"
    );
    let _ = app.update(Message::Focus(main, false));
    assert!(!app.window_state.focused);
}

#[test]
fn the_icon_counts_working_and_asking_agents() {
    let (mut app, _rt, ids, _) = asking();
    let status = app.tray_status();
    assert_eq!((status.working, status.asking), (0, 1));
    let _ = seat(&mut app, ids[1], Vec::new());
    let _ = seat(&mut app, ids[0], Vec::new());
    let status = app.tray_status();
    assert_eq!(
        (status.working, status.asking),
        (2, 1),
        "a started agent works until it asks or ends"
    );
}

#[test]
fn what_an_agent_asks_while_the_window_is_closed_comes_up_in_the_popup() {
    let (mut app, _rt, ids, target) = asking();
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[0]).into()));
    assert!(
        app.window_state.popup.is_none(),
        "the window is open: its own cards show it"
    );
    let _ = app.update(Message::CloseRequested);
    assert_eq!(app.window_state.main, None);
    let (id, cards) = app.window_state.popup.expect("the ask opens the popup");
    assert_eq!(cards, 1);
    assert!(app.window_state.is_popup(id));
    assert!(
        popup(&app).find("beta").is_ok(),
        "the card names the project"
    );
    let permit = permit_from_popup(&app, ALLOW, target);
    assert!(matches!(
        permit,
        Message::Alert(AlertMsg::Permit(_, _, _, true))
    ));
    arm(&mut app, target);
    let _ = app.update(permit);
    assert!(
        app.window_state.popup.is_none(),
        "answered: the popup closes"
    );
    assert_eq!(app.window_state.main, None, "and the app stays in the tray");
}

#[test]
fn deny_from_the_popup_answers_the_request() {
    let (mut app, _rt, _, target) = asking_closed();
    let deny = permit_from_popup(&app, DENY, target);
    assert!(matches!(
        deny,
        Message::Alert(AlertMsg::Permit(_, _, _, false))
    ));
    arm(&mut app, target);
    let _ = app.update(deny);
    assert!(app.toasts().is_empty(), "the request is answered");
    assert!(app.window_state.popup.is_none());
    assert_eq!(app.window_state.main, None);
}

#[test]
fn the_popup_follows_the_number_of_cards() {
    let (mut app, _rt, ids, first) = asking();
    let second = seat(&mut app, ids[1], vec![permission_ask()]);
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[0]).into()));
    let _ = app.update(Message::CloseRequested);
    let (two, cards) = app.window_state.popup.expect("the asks open the popup");
    assert_eq!(cards, 2);
    let allow = permit_from_popup(&app, ALLOW, first);
    arm(&mut app, first);
    let _ = app.update(allow);
    let (one, cards) = app.window_state.popup.expect("one ask is left");
    assert_eq!(cards, 1);
    assert_ne!(one, two, "a popup of another size is another window");
    let allow = permit_from_popup(&app, ALLOW, second);
    arm(&mut app, second);
    let _ = app.update(allow);
    assert!(app.window_state.popup.is_none());
}

#[test]
fn a_dismissed_popup_stays_closed_until_something_new_is_asked() {
    let (mut app, _rt, ids, _) = asking_closed();
    let (id, _) = app.window_state.popup.expect("the ask opens the popup");
    let mut ui = popup(&app);
    ui.click(DISMISS).unwrap();
    let dismiss = ui
        .into_messages()
        .find(|m| matches!(m, Message::Closing(w) if *w == id))
        .expect("the popup has its own way to close");
    let _ = app.update(dismiss);
    assert!(app.window_state.popup.is_none(), "dismissed");
    let _ = app.update(Message::Tray(TrayEvent::Wake));
    assert!(
        app.window_state.popup.is_none(),
        "the same request does not bring it back"
    );
    let _ = seat(&mut app, ids[1], vec![permission_ask()]);
    let _ = app.update(Message::Tray(TrayEvent::Wake));
    let (again, cards) = app
        .window_state
        .popup
        .expect("a new request opens it again");
    assert_ne!(again, id);
    assert_eq!(cards, 2, "with everything that is asked");
    let _ = app.update(Message::Closing(again));
    assert!(
        app.window_state.popup.is_none(),
        "the window's own close request dismisses it"
    );
}

#[test]
fn a_question_card_opens_the_session_and_offers_no_answer() {
    let (mut app, _rt, ids) = with_projects(&["acme", "beta"]);
    let _ = app.update(Message::Rail(projects::Msg::Open(ids[1])));
    let events = QUESTION
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .collect();
    let target = seat(&mut app, ids[1], events);
    app.window_state.tray.up = Some(true);
    let _ = app.update(Message::Rail(projects::model::Msg::Select(ids[0]).into()));
    let _ = app.update(Message::CloseRequested);
    assert!(app.window_state.popup.is_some(), "the question comes up");
    let mut ui = popup(&app);
    assert!(ui.find("Question").is_ok());
    assert!(
        ui.find(ALLOW).is_err(),
        "a question is answered in the session"
    );
    assert!(ui.find(DENY).is_err());
    ui.click(OPEN).unwrap();
    let open = ui
        .into_messages()
        .find(|m| matches!(m, Message::Alert(AlertMsg::Toast(t)) if *t == target))
        .expect("Open leads to the session");
    let _ = app.update(open);
    assert!(app.window_state.main.is_some(), "the window opens");
    assert!(app.window_state.popup.is_none());
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
    assert!(matches!(app.active_tab(), Some(Tab::Session)));
    let Target::Session { tab, .. } = target else {
        unreachable!()
    };
    assert!(project(&mut app, ids[1]).session_page.model.shown(tab));
}

#[test]
fn opening_the_card_brings_the_window_back_on_the_session() {
    let (mut app, _rt, ids, target) = asking_closed();
    assert!(app.window_state.popup.is_some());
    let _ = app.update(Message::Alert(AlertMsg::Toast(target)));
    assert!(app.window_state.main.is_some(), "the card opens the window");
    assert!(
        app.window_state.popup.is_none(),
        "the window shows the ask now"
    );
    assert_eq!(app.rail.model.selected(), Some(ids[1]));
}

#[test]
fn a_second_start_brings_back_the_window_closed_to_the_tray() {
    let (mut app, _rt) = app();
    app.window_state.tray.up = Some(true);
    let main = app.window_state.main.expect("booted with its window");
    let _ = app.update(Message::Closing(main));
    assert_eq!(app.window_state.main, None, "closed to the tray");
    let _ = app.update(Message::Bus(mono_core::events::Event::Show));
    assert!(app.window_state.main.is_some(), "the window is open again");
}
