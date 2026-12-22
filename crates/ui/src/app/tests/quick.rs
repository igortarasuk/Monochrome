use super::*;
use crate::views::quick::{Msg as QuickMsg, model as quick_model};
use mono_core::domain::MonoId;

#[test]
fn ctrl_space_and_the_bus_open_it_and_esc_closes() {
    let (mut app, _rt) = app();
    let _ = app.update(Message::Chord(
        Chord::ctrl_shift(Key::Char(' ')),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, Some(Overlay::Quick));
    assert!(found(&app, "Ask a Mono"));
    let _ = app.update(Message::Chord(
        Chord::plain(Key::Escape),
        iced::event::Status::Ignored,
    ));
    assert_eq!(app.overlay, None);
    let _ = app.update(Message::Bus(Event::Quick(Some("proxies?".into()))));
    assert_eq!(app.overlay, Some(Overlay::Quick));
    assert_eq!(app.quick.model.text, "proxies?");
}

#[test]
fn a_sent_line_starts_its_run_and_other_messages_reach_the_model() {
    let (mut app, _rt) = app();
    let a = MonoId::new();
    let list = Ok(vec![(a, "Laya".to_owned())]);
    let _ = app.update(Message::Quick(QuickMsg::Model(quick_model::Msg::Loaded(
        list,
    ))));
    assert_eq!(app.quick.model.picked, Some(a));
    let _ = app.update(Message::Quick(QuickMsg::Start(99)));
    assert!(app.carried.mono_handoff.is_none());
}
