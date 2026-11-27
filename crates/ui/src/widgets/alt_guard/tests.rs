use super::*;
use iced::widget::text_input;
use iced::{Event, keyboard};

fn key(modifiers: keyboard::Modifiers) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Character("c".into()),
        modified_key: keyboard::Key::Character("c".into()),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyC),
        location: keyboard::Location::Standard,
        modifiers,
        text: Some("c".into()),
        repeat: false,
    })
}

fn typed(wrap: bool, modifiers: keyboard::Modifiers) -> Vec<String> {
    let input = text_input("hint", "").id("box").on_input(|t| t);
    let el: Element<'_, String> = if wrap { alt_guard(input) } else { input.into() };
    let mut ui = crate::testing::simulator(el);
    ui.click("hint").unwrap();
    ui.simulate([key(modifiers)]);
    ui.into_messages().collect()
}

#[test]
fn only_a_key_pressed_with_alt_held_is_an_alt_key() {
    assert!(is_alt_key(&key(keyboard::Modifiers::ALT)));
    assert!(
        !is_alt_key(&key(keyboard::Modifiers::ALT | keyboard::Modifiers::CTRL)),
        "Ctrl+Alt chords are not letters"
    );
    assert!(!is_alt_key(&key(keyboard::Modifiers::empty())));
    assert!(!is_alt_key(&key(keyboard::Modifiers::CTRL)));
    assert!(!is_alt_key(&Event::Mouse(iced::mouse::Event::CursorLeft)));
}

#[test]
fn a_box_types_a_letter_unless_alt_is_held_and_the_guard_stops_exactly_that() {
    let plain = keyboard::Modifiers::empty();
    assert_eq!(typed(false, plain), ["c"], "an unguarded box types it");
    assert_eq!(
        typed(false, keyboard::Modifiers::ALT),
        ["c"],
        "so Alt+C would"
    );
    assert_eq!(typed(true, plain), ["c"], "the guard leaves plain keys");
    assert!(typed(true, keyboard::Modifiers::ALT).is_empty());
}

#[test]
fn the_guard_follows_its_content_when_the_tree_is_diffed() {
    let el: Element<'_, String> = alt_guard(text_input("hint", "").on_input(|t| t));
    let mut tree = Tree::new(&el);
    let again: Element<'_, String> = alt_guard(text_input("hint", "x").on_input(|t| t));
    again.as_widget().diff(&mut tree);
    assert_eq!(tree.children.len(), el.as_widget().children().len());
}
