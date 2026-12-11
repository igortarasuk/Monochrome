use iced::keyboard::Modifiers;
use iced_test::simulator::{self, Simulator};

use super::*;
use crate::views::session::grid::Run;
use crate::views::session::model::Scrolled;

const SIZE: Size = Size::new(400.0, 200.0);

fn snap() -> GridSnap {
    let row = |t: &str| {
        vec![Run {
            col: 0,
            cols: 2,
            text: t.into(),
            fg: theme::TEXT,
            bg: Some(theme::REMOVED),
            bold: true,
        }]
    };
    GridSnap {
        cols: 4,
        rows: 2,
        runs: vec![row("ab"), row("cd")],
        cells: vec!["ab  ".chars().collect(), "cd  ".chars().collect()],
        cursor: Some((0, 2)),
        app_cursor: false,
        mouse: None,
        bracketed: false,
        exited: None,
        offset: 0,
        history: 0,
    }
}

fn ui(s: &GridSnap, focused: bool) -> Simulator<'_, Msg> {
    let el: Element<'_, Msg> = TermGrid::new(3, s, focused, Look::DEFAULT).into();
    Simulator::with_size(crate::testing::settings(), SIZE, el)
}

fn mouse(e: mouse::Event) -> Event {
    Event::Mouse(e)
}

#[test]
fn cells_follow_the_monospace_size() {
    use iced::advanced::text::Paragraph as _;
    type P = <Renderer as iced::advanced::text::Renderer>::Paragraph;
    for mono in [13.0, 16.0] {
        let p = P::with_text(Text {
            content: "0000",
            bounds: Size::INFINITE,
            size: Pixels(mono),
            line_height: LineHeight::default(),
            font: theme::mono_font(),
            align_x: Alignment::Left,
            align_y: iced::alignment::Vertical::Top,
            shaping: Shaping::Basic,
            wrapping: Wrapping::None,
        });
        let look = Look {
            mono,
            ..Look::DEFAULT
        };
        let (w, h) = cell(look);
        assert!((w - p.min_width() / 4.0).abs() < 0.01, "{mono}: {w}");
        assert!((h - p.min_bounds().height).abs() < 0.01, "{mono}: {h}");
        assert_eq!(cell(look), (w, h), "cached");
        assert!(w > mono * 0.4 && h >= mono, "{mono}: a plausible cell");
    }
}

#[test]
fn cell_at_clamps_to_the_grid() {
    let s = snap();
    assert_eq!(cell_at(Point::new(0.0, 0.0), (10.0, 20.0), &s), (0, 0));
    assert_eq!(cell_at(Point::new(25.0, 21.0), (10.0, 20.0), &s), (1, 2));
    assert_eq!(cell_at(Point::new(-5.0, 999.0), (10.0, 20.0), &s), (1, 0));
    assert_eq!(cell_at(Point::new(999.0, 0.0), (0.0, 0.0), &s), (0, 3));
}

#[test]
fn the_app_keeps_ctrl_w_and_ctrl_shift_enter() {
    let w = Key::Character("w".into());
    assert!(app_keeps(&w, Modifiers::COMMAND));
    assert!(!app_keeps(&w, Modifiers::COMMAND | Modifiers::SHIFT));
    assert!(!app_keeps(&w, Modifiers::empty()));
    let enter = Key::Named(Named::Enter);
    assert!(app_keeps(&enter, Modifiers::COMMAND | Modifiers::SHIFT));
    assert!(!app_keeps(&enter, Modifiers::COMMAND));
    assert!(!app_keeps(&Key::Named(Named::Tab), Modifiers::COMMAND));
    assert!(app_keeps(&Key::Character("j".into()), Modifiers::COMMAND));
}

#[test]
fn a_press_focuses_and_the_pane_asks_for_its_size() {
    let s = snap();
    let mut u = ui(&s, false);
    u.point_at(Point::new(5.0, 5.0));
    let _ = u.simulate(simulator::click());
    let got: Vec<Msg> = u.into_messages().collect();
    assert!(
        got.iter()
            .any(|m| matches!(m, Msg::Focus(Focus::Terminal(3))))
    );
    let want = fit(SIZE.width, SIZE.height, cell(Look::DEFAULT));
    let resizes: Vec<_> = got
        .iter()
        .filter_map(|m| match m {
            Msg::Resize(3, c) => Some(*c),
            _ => None,
        })
        .collect();
    assert_eq!(resizes, [want], "asked once");
}

#[test]
fn a_grid_of_the_pane_size_asks_nothing() {
    let mut s = snap();
    let want = fit(SIZE.width, SIZE.height, cell(Look::DEFAULT));
    s.cols = want.cols;
    s.rows = want.rows;
    let mut u = ui(&s, true);
    u.point_at(Point::new(5.0, 5.0));
    let _ = u.simulate(simulator::click());
    let got: Vec<Msg> = u.into_messages().collect();
    assert!(!got.iter().any(|m| matches!(m, Msg::Resize(..))));
    assert!(
        !got.iter().any(|m| matches!(m, Msg::Focus(_))),
        "already focused"
    );
}

#[test]
fn a_press_outside_blurs_a_focused_grid() {
    let s = snap();
    let el: Element<'_, Msg> = iced::widget::column![
        iced::widget::container(TermGrid::new(3, &s, true, Look::DEFAULT)).height(100),
        iced::widget::space().height(100),
    ]
    .into();
    let mut u = Simulator::with_size(crate::testing::settings(), SIZE, el);
    u.point_at(Point::new(5.0, 150.0));
    let _ = u.simulate(simulator::click());
    let got: Vec<Msg> = u.into_messages().collect();
    assert!(got.iter().any(|m| matches!(m, Msg::Blur(3))));
}

#[test]
fn a_press_on_one_of_two_grids_focuses_it_and_blurs_only_the_other() {
    use crate::views::session::model::SessionModel;
    let s = snap();
    let el: Element<'_, Msg> = iced::widget::row![
        TermGrid::new(1, &s, false, Look::DEFAULT),
        TermGrid::new(2, &s, true, Look::DEFAULT),
    ]
    .into();
    let mut u = Simulator::with_size(crate::testing::settings(), SIZE, el);
    u.point_at(Point::new(5.0, 5.0));
    let _ = u.simulate(simulator::click());
    let got: Vec<Msg> = u
        .into_messages()
        .filter(|m| matches!(m, Msg::Focus(_) | Msg::Blur(_)))
        .collect();
    assert!(matches!(
        &got[..],
        [Msg::Focus(Focus::Terminal(1)), Msg::Blur(2)]
    ));
    let mut m = SessionModel::new("acme", "sh");
    m.set_focus(Focus::Terminal(2));
    for msg in got {
        match msg {
            Msg::Focus(f) => m.set_focus(f),
            Msg::Blur(id) => m.blur(id),
            _ => {}
        }
    }
    assert_eq!(m.focus, Focus::Terminal(1), "the left grid keeps it");
}

#[test]
fn typing_into_a_focused_grid_sends_bytes_and_skips_app_chords() {
    let s = snap();
    let mut u = ui(&s, true);
    let _ = u.typewrite("ls");
    let _ = u.simulate([simulator::press_key(Named::Enter, None)]);
    let ctrl_w = Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character("w".into()),
        modified_key: Key::Character("w".into()),
        physical_key: keyboard::key::Physical::Unidentified(
            keyboard::key::NativeCode::Unidentified,
        ),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::COMMAND,
        text: None,
        repeat: false,
    });
    let _ = u.simulate([ctrl_w]);
    let keys: Vec<Vec<u8>> = u
        .into_messages()
        .filter_map(|m| match m {
            Msg::Key(3, b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(keys, [b"l".to_vec(), b"s".to_vec(), b"\r".to_vec()]);
}

#[test]
fn an_unfocused_grid_ignores_keys() {
    let s = snap();
    let mut u = ui(&s, false);
    let _ = u.typewrite("x");
    assert!(!u.into_messages().any(|m| matches!(m, Msg::Key(..))));
}

#[test]
fn a_drag_copies_the_cells_it_covers() {
    let s = snap();
    let (w, h) = cell(Look::DEFAULT);
    let mut u = ui(&s, true);
    u.point_at(Point::new(1.0, 1.0));
    let _ = u.simulate([
        mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse(mouse::Event::CursorMoved {
            position: Point::new(w + 1.0, h + 1.0),
        }),
        mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
    let copies: Vec<String> = u
        .into_messages()
        .filter_map(|m| match m {
            Msg::Copy(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(copies, ["ab\ncd"]);
}

#[test]
fn a_click_without_a_drag_copies_nothing_and_draws() {
    let s = snap();
    let mut u = ui(&s, false);
    u.point_at(Point::new(1.0, 1.0));
    let _ = u.simulate(simulator::click());
    let _ = u.snapshot(&iced::Theme::Dark);
    assert!(!u.into_messages().any(|m| matches!(m, Msg::Copy(_))));
}

#[test]
fn a_selection_and_both_cursors_are_drawn() {
    let s = snap();
    for focused in [true, false] {
        let mut u = ui(&s, focused);
        u.point_at(Point::new(1.0, 1.0));
        let (w, _) = cell(Look::DEFAULT);
        let _ = u.simulate([
            mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            mouse(mouse::Event::CursorMoved {
                position: Point::new(3.0 * w, 1.0),
            }),
        ]);
        assert!(u.snapshot(&iced::Theme::Dark).is_ok());
    }
}

fn ctrl(c: &str, shift: bool) -> Event {
    let mods = if shift {
        Modifiers::CTRL | Modifiers::SHIFT
    } else {
        Modifiers::CTRL
    };
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character(c.into()),
        modified_key: Key::Character(c.into()),
        physical_key: keyboard::key::Physical::Unidentified(
            keyboard::key::NativeCode::Unidentified,
        ),
        location: keyboard::Location::Standard,
        modifiers: mods,
        text: None,
        repeat: false,
    })
}

#[test]
fn clip_act_reads_the_copy_and_paste_chords() {
    let c = Key::Character("c".into());
    let v = Key::Character("v".into());
    if cfg!(target_os = "macos") {
        let cmd = Modifiers::LOGO;
        assert_eq!(clip_act(&c, cmd, true, true), Some(Clip::Copy));
        assert_eq!(clip_act(&c, cmd, false, true), None, "nothing picked");
        assert_eq!(clip_act(&v, cmd, false, false), Some(Clip::Paste));
        assert_eq!(clip_act(&c, Modifiers::CTRL, true, true), None, "SIGINT");
        assert_eq!(clip_act(&v, Modifiers::CTRL, false, true), None);
        assert_eq!(clip_act(&c, cmd | Modifiers::ALT, true, true), None);
        return;
    }
    let both = Modifiers::CTRL | Modifiers::SHIFT;
    assert_eq!(clip_act(&c, Modifiers::CTRL, true, true), Some(Clip::Copy));
    assert_eq!(clip_act(&c, Modifiers::CTRL, false, true), None, "SIGINT");
    assert_eq!(
        clip_act(&c, Modifiers::CTRL, true, false),
        None,
        "switched off"
    );
    assert_eq!(clip_act(&c, both, false, false), Some(Clip::Copy));
    assert_eq!(
        clip_act(&v, Modifiers::CTRL, false, true),
        Some(Clip::Paste)
    );
    assert_eq!(clip_act(&v, both, false, true), Some(Clip::Paste));
    assert_eq!(clip_act(&v, Modifiers::empty(), false, true), None);
    assert_eq!(
        clip_act(&v, Modifiers::CTRL, false, false),
        None,
        "off: Ctrl+V is the program's"
    );
    assert_eq!(clip_act(&v, both, false, false), Some(Clip::Paste));
    assert_eq!(
        clip_act(&c, Modifiers::CTRL | Modifiers::ALT, true, true),
        None
    );
    assert_eq!(
        clip_act(&Key::Named(Named::Enter), Modifiers::CTRL, true, true),
        None
    );
}

fn cmd(c: &str) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character(c.into()),
        modified_key: Key::Character(c.into()),
        physical_key: keyboard::key::Physical::Unidentified(
            keyboard::key::NativeCode::Unidentified,
        ),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::LOGO,
        text: None,
        repeat: false,
    })
}

fn ctrl_c_after_a_drag(look: Look) -> Vec<Msg> {
    let s = snap();
    let (w, h) = cell(look);
    let el: Element<'_, Msg> = TermGrid::new(3, &s, true, look).into();
    let mut u = Simulator::with_size(crate::testing::settings(), SIZE, el);
    u.point_at(Point::new(1.0, 1.0));
    let _ = u.simulate([
        mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse(mouse::Event::CursorMoved {
            position: Point::new(w + 1.0, h + 1.0),
        }),
        mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ctrl("c", false),
        ctrl("c", false),
    ]);
    u.into_messages()
        .filter(|m| matches!(m, Msg::Copy(_) | Msg::Key(..)))
        .collect()
}

#[test]
fn ctrl_c_copies_a_selection_then_interrupts() {
    let got = ctrl_c_after_a_drag(Look::DEFAULT);
    let shape: Vec<String> = got
        .iter()
        .map(|m| match m {
            Msg::Copy(t) => format!("copy {t}"),
            Msg::Key(_, b) => format!("key {b:?}"),
            _ => unreachable!(),
        })
        .collect();
    let want: &[&str] = if cfg!(target_os = "macos") {
        &["copy ab\ncd", "key [3]", "key [3]"]
    } else {
        &["copy ab\ncd", "copy ab\ncd", "key [3]"]
    };
    assert_eq!(shape, want);
}

#[test]
fn ctrl_c_interrupts_over_a_selection_when_switched_off() {
    let look = Look {
        term_copy: false,
        ..Look::DEFAULT
    };
    let got = ctrl_c_after_a_drag(look);
    let keys = got
        .iter()
        .filter(|m| matches!(m, Msg::Key(_, b) if b == &[3]))
        .count();
    assert_eq!(keys, 2);
}

#[test]
fn ctrl_v_and_ctrl_shift_v_ask_for_the_clipboard_not_a_literal_next() {
    let s = snap();
    let mut u = ui(&s, true);
    let chords = if cfg!(target_os = "macos") {
        vec![cmd("v"), cmd("v"), cmd("c")]
    } else {
        vec![ctrl("v", false), ctrl("v", true), ctrl("c", true)]
    };
    let _ = u.simulate(chords);
    let got: Vec<Msg> = u.into_messages().collect();
    let asks = got
        .iter()
        .filter(|m| matches!(m, Msg::ShellPaste(3)))
        .count();
    assert_eq!(asks, 2);
    assert!(!got.iter().any(|m| matches!(m, Msg::Key(..) | Msg::Copy(_))));
}

#[test]
fn a_typed_key_drops_a_selection_so_ctrl_c_interrupts() {
    let s = snap();
    let (w, h) = cell(Look::DEFAULT);
    let mut u = ui(&s, true);
    u.point_at(Point::new(1.0, 1.0));
    let _ = u.simulate([
        mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse(mouse::Event::CursorMoved {
            position: Point::new(w + 1.0, h + 1.0),
        }),
        mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
    let _ = u.typewrite("x");
    let _ = u.simulate([ctrl("c", false)]);
    let keys: Vec<Vec<u8>> = u
        .into_messages()
        .filter_map(|m| match m {
            Msg::Key(_, b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(keys, [b"x".to_vec(), vec![3]]);
}

fn ctrl_on(c: &str, code: keyboard::key::Code, shift: bool) -> Event {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key,
        modifiers,
        ..
    }) = ctrl(c, shift)
    else {
        unreachable!()
    };
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character(c.into()),
        modified_key,
        physical_key: keyboard::key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    })
}

#[test]
fn ctrl_c_and_ctrl_v_work_on_a_non_latin_layout() {
    use keyboard::key::Code;
    let s = snap();
    let mut u = ui(&s, true);
    let _ = u.simulate([
        ctrl_on("ψ", Code::KeyC, false),
        ctrl_on("ω", Code::KeyV, false),
        ctrl_on("ω", Code::KeyV, true),
        ctrl_on("δ", Code::KeyD, false),
    ]);
    let got: Vec<Msg> = u.into_messages().collect();
    let keys: Vec<&Vec<u8>> = got
        .iter()
        .filter_map(|m| match m {
            Msg::Key(_, b) => Some(b),
            _ => None,
        })
        .collect();
    let asks = got
        .iter()
        .filter(|m| matches!(m, Msg::ShellPaste(3)))
        .count();
    if cfg!(target_os = "macos") {
        assert_eq!(keys, [&vec![3], &vec![22], &vec![22], &vec![4]], "{got:?}");
        assert_eq!(asks, 0);
        let mut u = ui(&s, true);
        let paste = Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Character("ω".into()),
            modified_key: Key::Character("ω".into()),
            physical_key: keyboard::key::Physical::Code(Code::KeyV),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::LOGO,
            text: None,
            repeat: false,
        });
        let _ = u.simulate([paste]);
        let asks = u
            .into_messages()
            .filter(|m| matches!(m, Msg::ShellPaste(3)));
        assert_eq!(asks.count(), 1, "Cmd+V on a non-Latin layout");
        return;
    }
    assert_eq!(keys, [&vec![3], &vec![4]], "^C and ^D: {got:?}");
    assert_eq!(asks, 2);
}

#[test]
fn latin_reads_a_non_latin_letter_under_ctrl_only() {
    use keyboard::key::{Code, Physical};
    let c = Key::Character("ψ".into());
    let on_c = Physical::Code(Code::KeyC);
    assert_eq!(latin(&c, on_c, Modifiers::CTRL), Key::Character("c".into()));
    assert_eq!(latin(&c, on_c, Modifiers::empty()), c, "typed text stays");
    let unknown = Physical::Unidentified(keyboard::key::NativeCode::Unidentified);
    assert_eq!(latin(&c, unknown, Modifiers::CTRL), c);
    let enter = Key::Named(Named::Enter);
    assert_eq!(latin(&enter, on_c, Modifiers::CTRL), enter);
}

fn right() -> Event {
    mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
}

fn menus(u: Simulator<'_, Msg>) -> Vec<(crate::views::session::clip_menu::Pick, bool)> {
    u.into_messages()
        .filter_map(|m| match m {
            Msg::ClipOpen(o) => Some((o.target, o.selected)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_right_press_opens_the_menu_with_the_selection() {
    use crate::views::session::clip_menu::ClipOn;
    let s = snap();
    let (w, h) = cell(Look::DEFAULT);
    let mut u = ui(&s, true);
    u.point_at(Point::new(1.0, 1.0));
    let _ = u.simulate([right()]);
    let _ = u.simulate([
        mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse(mouse::Event::CursorMoved {
            position: Point::new(w + 1.0, h + 1.0),
        }),
        mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        right(),
    ]);
    let got = menus(u);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].0.on, ClipOn::Shell(3));
    assert_eq!((got[0].0.text.as_deref(), got[0].1), (None, false));
    assert_eq!((got[1].0.text.as_deref(), got[1].1), (Some("ab\ncd"), true));
}

#[test]
fn select_all_picks_every_cell_once_per_ask() {
    let picked = |s: &GridSnap, all: u64, tree: &mut Tree| {
        let el: Element<'_, Msg> = TermGrid::new(3, s, true, Look::DEFAULT)
            .select_all(all)
            .into();
        el.as_widget().diff(tree);
        let st = tree.state.downcast_ref::<State>();
        (st.anchor, st.head)
    };
    let s = snap();
    let first: Element<'_, Msg> = TermGrid::new(3, &s, true, Look::DEFAULT).into();
    let mut tree = Tree::new(first.as_widget());
    assert_eq!(picked(&s, 0, &mut tree), (None, None));
    assert_eq!(picked(&s, 1, &mut tree), (Some((0, 0)), Some((1, 3))));
    tree.state.downcast_mut::<State>().anchor = None;
    assert_eq!(picked(&s, 1, &mut tree).0, None, "once per ask");
    let empty = GridSnap {
        rows: 0,
        cols: 0,
        ..snap()
    };
    assert_eq!(picked(&empty, 2, &mut tree).0, None, "an empty grid");
}

#[test]
fn letter_is_one_lower_case_char_or_nothing() {
    assert_eq!(letter(&Key::Character("C".into())), Some('c'));
    assert_eq!(letter(&Key::Character("ab".into())), None);
    assert_eq!(letter(&Key::Character("".into())), None);
    assert_eq!(letter(&Key::Named(Named::Enter)), None);
}

#[test]
fn the_wheel_moves_three_lines_a_notch_and_pixels_by_the_line() {
    let lines = |y| mouse::ScrollDelta::Lines { x: 0.0, y };
    assert_eq!(wheel_lines(lines(1.0), 16.0), 3);
    assert_eq!(wheel_lines(lines(-2.0), 16.0), -6);
    let px = mouse::ScrollDelta::Pixels { x: 0.0, y: 32.0 };
    assert_eq!(wheel_lines(px, 16.0), 2);
    assert_eq!(wheel_lines(px, 0.0), 32, "a zero line counts as one pixel");
}

#[test]
fn the_bar_sits_by_the_offset_and_back_again() {
    let rail = Rectangle::new(Point::new(94.0, 0.0), Size::new(6.0, 100.0));
    assert_eq!(bar(rail, 10, 0, 0), None, "no scrollback, no bar");
    assert_eq!(bar(rail, 0, 5, 0), None);
    let newest = bar(rail, 10, 30, 0).unwrap();
    assert!((newest.height - 25.0).abs() < 0.01);
    assert!((newest.y - 75.0).abs() < 0.01, "at the bottom: {newest:?}");
    let oldest = bar(rail, 10, 30, 30).unwrap();
    assert!(oldest.y.abs() < 0.01);
    assert_eq!(offset_for(rail, 10, 30, (newest.y, 0.0)), 0);
    assert_eq!(offset_for(rail, 10, 30, (0.0, 0.0)), 30);
    assert_eq!(offset_for(rail, 10, 30, (37.5, 0.0)), 15);
    assert_eq!(offset_for(rail, 10, 0, (10.0, 0.0)), 0);
    let tiny = Rectangle::new(Point::ORIGIN, Size::new(6.0, 10.0));
    assert_eq!(offset_for(tiny, 10, 30, (5.0, 0.0)), 0, "no travel");
}

fn scrolled() -> GridSnap {
    GridSnap {
        history: 30,
        offset: 10,
        ..snap()
    }
}

#[test]
fn the_wheel_over_a_grid_scrolls_its_shell() {
    let s = scrolled();
    let mut u = ui(&s, false);
    u.point_at(Point::new(10.0, 10.0));
    let _ = u.simulate([mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
    })]);
    let flat = snap();
    let mut none = ui(&flat, false);
    none.point_at(Point::new(10.0, 10.0));
    let _ = none.simulate([mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
    })]);
    let got: Vec<Msg> = u.into_messages().collect();
    assert!(
        got.iter()
            .any(|m| matches!(m, Msg::Scroll(3, Scrolled::Lines(3)))),
        "{got:?}"
    );
    assert!(!none.into_messages().any(|m| matches!(m, Msg::Scroll(..))));
}

#[test]
fn dragging_the_bar_scrolls_to_where_it_is_held() {
    let s = scrolled();
    let mut u = ui(&s, false);
    let x = SIZE.width - 2.0;
    u.point_at(Point::new(x, 1.0));
    let _ = u.simulate([
        mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse(mouse::Event::CursorMoved {
            position: Point::new(x, SIZE.height),
        }),
        mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        mouse(mouse::Event::CursorMoved {
            position: Point::new(x, 1.0),
        }),
    ]);
    assert!(u.snapshot(&iced::Theme::Dark).is_ok(), "draws the bar");
    let to: Vec<usize> = u
        .into_messages()
        .filter_map(|m| match m {
            Msg::Scroll(3, Scrolled::To(n)) => Some(n),
            _ => None,
        })
        .collect();
    assert_eq!(to.len(), 2, "press and drag, not after release: {to:?}");
    assert_eq!(to[1], 0, "dragged to the bottom: the newest screen");
    assert!(to[0] > 20, "pressed at the top: far back");
}

fn htop() -> GridSnap {
    GridSnap {
        mouse: Some(crate::views::session::grid::MouseMode {
            drag: true,
            sgr: true,
        }),
        ..snap()
    }
}

fn sent(u: Simulator<'_, Msg>) -> Vec<String> {
    u.into_messages()
        .filter_map(|m| match m {
            Msg::Key(3, b) => Some(String::from_utf8(b).unwrap()),
            _ => None,
        })
        .collect()
}

fn drag_over(u: &mut Simulator<'_, Msg>) {
    let (w, h) = cell(Look::DEFAULT);
    u.point_at(Point::new(1.0, 1.0));
    let _ = u.simulate([
        mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        mouse(mouse::Event::CursorMoved {
            position: Point::new(w + 1.0, h + 1.0),
        }),
        mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
}

#[test]
fn an_app_that_asks_for_the_mouse_gets_clicks_drags_and_the_wheel() {
    let s = htop();
    let mut u = ui(&s, true);
    drag_over(&mut u);
    let (w, h) = cell(Look::DEFAULT);
    u.point_at(Point::new(w + 1.0, h + 1.0));
    let _ = u.simulate([mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    })]);
    let mut wheel = vec!["\x1b[<65;2;2M".to_owned(); 3];
    let mut want = vec![
        "\x1b[<0;1;1M".to_owned(),
        "\x1b[<32;2;2M".to_owned(),
        "\x1b[<0;1;1m".to_owned(),
    ];
    want.append(&mut wheel);
    let got = sent(u);
    assert_eq!(got, want);
}

#[test]
fn shift_an_unfocused_grid_or_capture_off_keep_the_mouse_for_selection() {
    let s = htop();
    let copied = |u: Simulator<'_, Msg>| {
        let got: Vec<Msg> = u.into_messages().collect();
        assert!(!got.iter().any(|m| matches!(m, Msg::Key(..))), "{got:?}");
        got.iter().any(|m| matches!(m, Msg::Copy(_)))
    };
    let mut shift = ui(&s, true);
    let _ = shift.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(
        Modifiers::SHIFT,
    ))]);
    drag_over(&mut shift);
    assert!(copied(shift), "Shift selects");
    let mut idle = ui(&s, false);
    drag_over(&mut idle);
    assert!(copied(idle), "an unfocused grid selects and takes focus");
    let el: Element<'_, Msg> = TermGrid::new(3, &s, true, Look::DEFAULT)
        .capture(false)
        .into();
    let mut off = Simulator::with_size(crate::testing::settings(), SIZE, el);
    drag_over(&mut off);
    assert!(copied(off), "capture turned off");
}

#[test]
fn scrolled_back_the_wheel_and_clicks_stay_with_the_history() {
    let s = GridSnap {
        history: 40,
        offset: 5,
        ..htop()
    };
    let mut u = ui(&s, true);
    drag_over(&mut u);
    u.point_at(Point::new(1.0, 1.0));
    let _ = u.simulate([mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    })]);
    let got: Vec<Msg> = u.into_messages().collect();
    assert!(!got.iter().any(|m| matches!(m, Msg::Key(..))), "{got:?}");
    assert!(
        got.iter()
            .any(|m| matches!(m, Msg::Scroll(3, Scrolled::Lines(l)) if *l < 0)),
        "the wheel scrolls toward the live screen: {got:?}"
    );
}

#[test]
fn shift_insert_pastes_into_the_shell_instead_of_sending_insert() {
    let insert = Key::Named(Named::Insert);
    assert!(!app_keeps(&insert, Modifiers::SHIFT));
    for (selected, plain) in [(false, false), (true, true)] {
        let got = clip_act(&insert, Modifiers::SHIFT, selected, plain);
        assert_eq!(got, Some(Clip::Paste));
    }
    assert_eq!(clip_act(&insert, Modifiers::empty(), false, true), None);
    let both = Modifiers::CTRL | Modifiers::SHIFT;
    assert_eq!(clip_act(&insert, both, false, true), None);
}
