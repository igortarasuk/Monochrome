use iced::keyboard::Key;
use iced::keyboard::key::{Code, NativeCode, Physical};

use super::*;

fn shape(rows: &[Item<Act, ()>]) -> Vec<String> {
    rows.iter()
        .map(|r| match r {
            Item::Act {
                label,
                act,
                enabled,
                ..
            } => format!("{label} {act:?} {enabled}"),
            Item::Sep => "-".to_owned(),
            _ => "other".to_owned(),
        })
        .collect()
}

#[test]
fn the_terminal_offers_copy_paste_and_select_all() {
    let rows = items(Surface::Terminal { plain: true }, true);
    assert_eq!(
        shape(&rows),
        [
            "Copy Copy true",
            "Paste Paste true",
            "-",
            "Select all SelectAll true"
        ]
    );
}

#[test]
fn the_terminal_hints_the_shift_chords_when_plain_keys_are_off() {
    let hint = |plain| match &items(Surface::Terminal { plain }, true)[0] {
        Item::Act { hint, .. } => hint.clone(),
        _ => None,
    };
    if cfg!(target_os = "macos") {
        assert_eq!(hint(true).as_deref(), Some("Cmd+C"));
        assert_eq!(hint(false).as_deref(), Some("Cmd+C"));
        return;
    }
    assert_eq!(hint(true).as_deref(), Some("Ctrl+C"));
    assert_eq!(hint(false).as_deref(), Some("Ctrl+Shift+C"));
}

#[test]
fn the_editor_offers_copy_paste_and_select_all() {
    let rows = items(Surface::Editor, false);
    assert_eq!(
        shape(&rows),
        [
            "Copy Copy false",
            "Paste Paste true",
            "-",
            "Select all SelectAll true"
        ]
    );
}

#[test]
fn read_only_text_offers_copy_and_select_all() {
    let rows = items(Surface::Text, true);
    assert_eq!(
        shape(&rows),
        ["Copy Copy true", "Select all SelectAll true"]
    );
    let Item::Act { hint, .. } = &items(Surface::Text, false)[0] else {
        unreachable!()
    };
    assert_eq!(hint.as_deref(), Some(NOTHING));
}

#[test]
fn a_press_returns_the_act_a_hover_moves_a_dismiss_closes() {
    let at = Point::new(4.0, 5.0);
    let mut open = Some(Open::new(7, Surface::Text, at, true));
    assert_eq!(step(&mut open, menu::Msg::Hover(vec![1])), None);
    assert_eq!(open.as_ref().map(|o| o.nav.path().to_vec()), Some(vec![1]));
    assert_eq!(step(&mut open, menu::Msg::Open(vec![0])), None);
    assert_eq!(
        step(&mut open, menu::Msg::Act(Act::Copy)),
        Some((7, Act::Copy))
    );
    assert!(open.is_none());
    assert_eq!(step(&mut open, menu::Msg::Act(Act::Copy)), None);
    assert_eq!(step(&mut open, menu::Msg::Hover(vec![0])), None);
    let mut open = Some(Open::new(7, Surface::Text, at, true));
    assert_eq!(step(&mut open, menu::Msg::Dismiss), None);
    assert!(open.is_none());
}

#[test]
fn the_menu_draws_its_rows_and_a_press_sends_the_act() {
    let open = Open::new(
        (),
        Surface::Terminal { plain: true },
        Point::new(10.0, 10.0),
        true,
    );
    let mut ui = crate::testing::simulator(open.view(Look::DEFAULT));
    assert!(ui.find("Select all").is_ok());
    let _ = ui.click("Paste");
    let got: Vec<_> = ui.into_messages().collect();
    assert!(got.contains(&menu::Msg::Act(Act::Paste)), "{got:?}");
}

#[test]
fn a_letter_is_read_on_any_layout() {
    let unknown = Physical::Unidentified(NativeCode::Unidentified);
    assert!(is_letter(&Key::Character("c".into()), unknown, 'c'));
    assert!(is_letter(&Key::Character("C".into()), unknown, 'c'));
    assert!(is_letter(
        &Key::Character("ψ".into()),
        Physical::Code(Code::KeyC),
        'c'
    ));
    assert!(!is_letter(
        &Key::Character("ω".into()),
        Physical::Code(Code::KeyV),
        'c'
    ));
    assert!(!is_letter(&Key::Character("ψ".into()), unknown, 'c'));
}
