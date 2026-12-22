use super::*;

#[test]
fn ctrl_j_shows_the_pane_under_the_main_pane_and_ctrl_w_closes_its_shell() {
    let (mut app, _rt, id) = with_explorer();
    let main = app.active_tab().cloned();
    chord(&mut app, Chord::ctrl(Key::Char('j')));
    assert!(project(&mut app, id).term.terminal_open());
    assert!(found(&app, "SHELL is not set"), "the pane's shell");
    assert_eq!(app.active_tab().cloned(), main, "the main tab stays");
    let v = project(&mut app, id);
    let tab = v.term_page.model.active.unwrap();
    let frame = std::sync::Arc::new(session::grid::GridSnap::default());
    let _ = v.update(repo::Msg::Term(session::Msg::Frame(tab, frame)));
    assert!(v.bottom_keys());
    chord(&mut app, Chord::ctrl(Key::Char('w')));
    assert!(project(&mut app, id).term_page.model.tabs.is_empty());
    assert_eq!(
        app.active_tab().cloned(),
        main,
        "Ctrl+W took the shell only"
    );
    assert!(
        !project(&mut app, id).term.terminal_open(),
        "the last shell took the pane with it"
    );
    assert!(!found(&app, "SHELL is not set"));
    chord(&mut app, Chord::ctrl(Key::Char('j')));
    let v = project(&mut app, id);
    assert!(
        v.term.terminal_open() && v.term_page.model.tabs.len() == 1,
        "a fresh shell"
    );
}

#[test]
fn a_bottom_shell_keeps_its_keys_while_a_page_is_shown() {
    let (mut app, _rt, id) = with_explorer();
    let _ = app.update(Message::Run(Action::OpenPage(Page::Board)));
    assert!(app.page_covers());
    chord(&mut app, Chord::ctrl(Key::Char('j')));
    let v = project(&mut app, id);
    let tab = v.term_page.model.active.unwrap();
    let frame = std::sync::Arc::new(session::grid::GridSnap::default());
    let _ = v.update(repo::Msg::Term(session::Msg::Frame(tab, frame)));
    assert!(v.bottom_keys());
    let captured = iced::event::Status::Captured;
    let palette = Chord::ctrl_shift(Key::Char('p'));
    let _ = app.update(Message::Chord(palette, captured));
    assert_eq!(app.overlay, None, "the shell took Ctrl+Shift+P");
}
