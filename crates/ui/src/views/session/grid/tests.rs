use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::Config;
use alacritty_terminal::vte::ansi::Processor;
use iced::keyboard::key::Named;

use super::*;

fn term(cols: u16, rows: u16, bytes: &[u8]) -> Term<VoidListener> {
    let mut t = Term::new(Config::default(), &Cells { cols, rows }, VoidListener);
    let mut p: Processor = Processor::new();
    p.advance(&mut t, bytes);
    t
}

fn named(n: Named) -> Key {
    Key::Named(n)
}

fn ch(c: &str) -> Key {
    Key::Character(c.into())
}

#[test]
fn fit_counts_whole_cells_and_keeps_a_minimum() {
    assert_eq!(fit(100.0, 40.0, (10.0, 20.0)), Cells { cols: 10, rows: 2 });
    assert_eq!(fit(5.0, 5.0, (10.0, 20.0)), Cells { cols: 2, rows: 1 });
    assert_eq!(
        fit(f32::NAN, -3.0, (10.0, 20.0)),
        Cells { cols: 2, rows: 1 }
    );
    assert_eq!(
        fit(100.0, 40.0, (0.0, 0.0)),
        Cells {
            cols: 100,
            rows: 40
        }
    );
}

#[test]
fn dimensions_report_the_cells() {
    let c = Cells { cols: 7, rows: 3 };
    assert_eq!((c.columns(), c.screen_lines(), c.total_lines()), (7, 3, 3));
}

#[test]
fn xterm_cube_and_greys() {
    assert_eq!(xterm(1), theme::REMOVED);
    assert_eq!(xterm(16), 0x00_0000);
    assert_eq!(xterm(231), 0xff_ffff);
    assert_eq!(xterm(232), 0x08_0808);
    assert_eq!(xterm(255), 0xee_eeee);
}

#[test]
fn every_colour_lands_in_the_house_palette() {
    let allowed: Vec<u32> = ANSI
        .iter()
        .copied()
        .chain([theme::TEXT_FAINT, theme::SURFACE_HI, theme::BORDER_STRONG])
        .collect();
    for i in 0..=255u8 {
        assert!(allowed.contains(&nearest(xterm(i))), "{i}");
    }
    assert_eq!(nearest(0xff_0000), theme::REMOVED);
    assert_eq!(nearest(0x00_0000), theme::BG_BLACK);
    assert_eq!(nearest(0xff_ffff), theme::TEXT_STRONG);
}

#[test]
fn resolve_maps_named_indexed_spec_and_overrides() {
    let mut colors = Colors::default();
    assert_eq!(resolve(Color::Named(NamedColor::Background), &colors), None);
    assert_eq!(
        resolve(Color::Named(NamedColor::Foreground), &colors),
        Some(theme::TEXT)
    );
    assert_eq!(
        resolve(Color::Named(NamedColor::DimForeground), &colors),
        Some(theme::TEXT_MUTED)
    );
    assert_eq!(
        resolve(Color::Named(NamedColor::Red), &colors),
        Some(theme::REMOVED)
    );
    assert_eq!(
        resolve(Color::Named(NamedColor::DimGreen), &colors),
        Some(theme::ADDED)
    );
    assert_eq!(
        resolve(Color::Named(NamedColor::BrightBlack), &colors),
        Some(theme::TEXT_MUTED)
    );
    assert_eq!(resolve(Color::Indexed(2), &colors), Some(theme::ADDED));
    assert_eq!(resolve(Color::Indexed(196), &colors), Some(theme::REMOVED));
    let spec = Rgb {
        r: 110,
        g: 200,
        b: 100,
    };
    assert_eq!(resolve(Color::Spec(spec), &colors), Some(theme::ADDED));
    colors[1] = Some(Rgb {
        r: 255,
        g: 255,
        b: 255,
    });
    assert_eq!(
        resolve(Color::Indexed(1), &colors),
        Some(theme::TEXT_STRONG)
    );
    assert_eq!(
        resolve(Color::Named(NamedColor::Red), &colors),
        Some(theme::TEXT_STRONG)
    );
}

#[test]
fn snapshot_reads_text_styles_and_the_cursor() {
    let t = term(10, 3, b"ab\x1b[31mcd\x1b[0m\r\n\x1b[1mB\x1b[7mI");
    let s = snapshot(&t, None);
    assert_eq!((s.cols, s.rows), (10, 3));
    let row0 = &s.runs[0];
    assert_eq!(row0[0].text, "ab");
    assert_eq!(row0[0].fg, theme::TEXT);
    assert_eq!(row0[1].text, "cd");
    assert_eq!(row0[1].fg, theme::REMOVED);
    assert_eq!(row0[1].col, 2);
    let row1 = &s.runs[1];
    assert!(row1[0].bold);
    assert_eq!(row1[1].text, "I");
    assert_eq!(row1[1].bg, Some(theme::TEXT), "inverse swaps");
    assert_eq!(row1[1].fg, theme::BG);
    assert_eq!(s.cells[0][..4], ['a', 'b', 'c', 'd']);
    assert_eq!(s.cursor, Some((1, 2)));
    assert!(!s.app_cursor);
    assert_eq!(s.exited, None);
}

#[test]
fn snapshot_follows_decckm_hidden_cursor_and_exit() {
    let t = term(4, 2, b"\x1b[?1h\x1b[?25l");
    let s = snapshot(&t, Some(Exit(Some(3))));
    assert!(s.app_cursor);
    assert_eq!(s.cursor, None);
    assert_eq!(s.exited, Some(Exit(Some(3))));
}

#[test]
fn a_wide_character_takes_two_cells_and_a_run_of_its_own() {
    let t = term(6, 1, "a界b".as_bytes());
    let s = snapshot(&t, None);
    let runs = &s.runs[0];
    assert_eq!(runs[0].text, "a");
    assert_eq!(
        (runs[1].text.as_str(), runs[1].col, runs[1].cols),
        ("界", 1, 2)
    );
    assert_eq!(
        (runs[2].text.as_str(), runs[2].col),
        ("b", 3),
        "blanks trimmed"
    );
    assert_eq!(s.cells[0][2], SPACER);
    assert_eq!(selected_text(&s.cells, (0, 0), (0, 3)), "a界b");
}

#[test]
fn hidden_text_is_blank() {
    let t = term(4, 1, b"\x1b[8mxy\x1b[0m\x1b[41m ");
    let s = snapshot(&t, None);
    assert_eq!(s.runs[0][0].text, "  ");
    assert_eq!(
        s.runs[0][1].bg,
        Some(theme::REMOVED),
        "a coloured blank stays"
    );
    assert_eq!(s.cells[0][..2], [' ', ' ']);
}

#[test]
fn selection_reads_rows_in_order_either_way() {
    let cells = vec![
        "hello   ".chars().collect::<Vec<_>>(),
        "world   ".chars().collect(),
    ];
    assert_eq!(selected_text(&cells, (0, 2), (1, 2)), "llo\nwor");
    assert_eq!(selected_text(&cells, (1, 2), (0, 2)), "llo\nwor");
    assert_eq!(selected_text(&cells, (0, 0), (0, 0)), "h");
    assert_eq!(selected_text(&cells, (1, 0), (5, 9)), "world");
    assert!(within((0, 5), (0, 2), (1, 2)));
    assert!(within((1, 0), (1, 2), (0, 2)));
    assert!(!within((1, 3), (0, 2), (1, 2)));
}

#[test]
fn keys_encode_as_xterm_sends_them() {
    let none = Modifiers::empty();
    let k = |key: Key, mods| key_bytes(&key, None, mods, false).unwrap();
    assert_eq!(k(named(Named::ArrowDown), none), b"\x1b[B");
    assert_eq!(
        key_bytes(&named(Named::ArrowDown), None, none, true).unwrap(),
        b"\x1bOB"
    );
    for (n, want) in [
        (Named::ArrowUp, "\x1b[A"),
        (Named::ArrowRight, "\x1b[C"),
        (Named::ArrowLeft, "\x1b[D"),
        (Named::Home, "\x1b[H"),
        (Named::End, "\x1b[F"),
        (Named::Enter, "\r"),
        (Named::Tab, "\t"),
        (Named::Backspace, "\x7f"),
        (Named::Escape, "\x1b"),
        (Named::Space, " "),
        (Named::PageUp, "\x1b[5~"),
        (Named::PageDown, "\x1b[6~"),
        (Named::Insert, "\x1b[2~"),
        (Named::Delete, "\x1b[3~"),
        (Named::F1, "\x1bOP"),
        (Named::F2, "\x1bOQ"),
        (Named::F3, "\x1bOR"),
        (Named::F4, "\x1bOS"),
        (Named::F5, "\x1b[15~"),
        (Named::F6, "\x1b[17~"),
        (Named::F7, "\x1b[18~"),
        (Named::F8, "\x1b[19~"),
        (Named::F9, "\x1b[20~"),
        (Named::F10, "\x1b[21~"),
        (Named::F11, "\x1b[23~"),
        (Named::F12, "\x1b[24~"),
    ] {
        assert_eq!(k(named(n), none), want.as_bytes(), "{n:?}");
    }
    assert_eq!(k(named(Named::Tab), Modifiers::SHIFT), b"\x1b[Z");
    assert_eq!(k(named(Named::Space), Modifiers::CTRL), [0]);
    assert_eq!(key_bytes(&named(Named::CapsLock), None, none, false), None);
    assert_eq!(key_bytes(&Key::Unidentified, None, none, false), None);
}

#[test]
fn control_alt_and_typed_text() {
    let none = Modifiers::empty();
    assert_eq!(
        key_bytes(&ch("c"), None, Modifiers::CTRL, false).unwrap(),
        [3]
    );
    assert_eq!(
        key_bytes(&ch("C"), None, Modifiers::CTRL, false).unwrap(),
        [3]
    );
    assert_eq!(
        key_bytes(&ch("["), None, Modifiers::CTRL, false).unwrap(),
        [0x1b]
    );
    assert_eq!(key_bytes(&ch("1"), None, Modifiers::CTRL, false), None);
    assert_eq!(key_bytes(&ch("ab"), None, Modifiers::CTRL, false), None);
    assert_eq!(
        key_bytes(&ch("x"), None, Modifiers::ALT, false).unwrap(),
        b"\x1bx"
    );
    assert_eq!(key_bytes(&ch("q"), Some("Q"), none, false).unwrap(), b"Q");
    assert_eq!(
        key_bytes(&ch("ï"), Some("ï"), none, false).unwrap(),
        "ï".as_bytes()
    );
    assert_eq!(control_byte(""), None);
}

#[test]
fn a_paste_never_carries_enter_or_control_bytes() {
    let sent = |t: &str| match paste(t, false) {
        Paste::Send(b) => b,
        Paste::Refuse(n) => panic!("{t:?} refused, {n} lines"),
    };
    assert_eq!(sent("ls -la\n"), b"ls -la");
    assert_eq!(sent("a\x03b\x04c\x15d\u{9b}e\x7f\x1b[201~"), b"abcde[201~");
    assert_eq!(sent("a\tb"), b"a\tb");
    assert_eq!(first_line_bytes("one\ntwo"), b"one");
    assert_eq!(first_line_bytes(""), b"");
    assert_eq!(run_bytes("a\r\nb\n"), b"a\rb\r", "only on the explicit run");
}

#[test]
fn a_paste_refuses_many_lines_without_brackets() {
    assert_eq!(paste("a\nb", false), Paste::Refuse(2));
    assert_eq!(
        paste("a\rb", false),
        Paste::Refuse(2),
        "a bare CR is a line"
    );
    assert_eq!(paste("a\r\nb\nc\n\n", false), Paste::Refuse(3));
    let inside = paste("a\nb\n", true);
    assert_eq!(inside, Paste::Send(b"\x1b[200~a\rb\x1b[201~".to_vec()));
    assert_eq!(paste("", true), Paste::Send(b"\x1b[200~\x1b[201~".to_vec()));
}

#[test]
fn a_snapshot_says_when_the_shell_asks_for_bracketed_paste() {
    assert!(!snapshot(&term(4, 2, b""), None).bracketed);
    assert!(snapshot(&term(4, 2, b"\x1b[?2004h"), None).bracketed);
}

#[test]
fn a_view_scrolled_back_shows_older_lines_and_hides_the_cursor() {
    use alacritty_terminal::grid::Scroll;
    let mut t = term(6, 2, b"one\r\ntwo\r\nthree\r\nfour");
    let now = snapshot(&t, None);
    assert_eq!((now.offset, now.history), (0, 2));
    assert_eq!(now.cells[0].iter().collect::<String>().trim(), "three");
    assert!(now.cursor.is_some());
    t.scroll_display(Scroll::Delta(2));
    let back = snapshot(&t, None);
    assert_eq!(back.offset, 2);
    let rows: Vec<String> = back
        .cells
        .iter()
        .map(|r| r.iter().collect::<String>().trim().to_owned())
        .collect();
    assert_eq!(rows, ["one", "two"]);
    assert_eq!(back.cursor, None, "the cursor is below the view");
}

#[test]
fn snapshot_follows_the_mouse_modes_an_app_asks_for() {
    let mode = |bytes: &[u8]| snapshot(&term(4, 2, bytes), None).mouse;
    assert_eq!(mode(b""), None);
    let click = MouseMode {
        drag: false,
        sgr: false,
    };
    assert_eq!(mode(b"\x1b[?1000h"), Some(click));
    assert_eq!(
        mode(b"\x1b[?1002h\x1b[?1006h"),
        Some(MouseMode {
            drag: true,
            sgr: true
        })
    );
    assert_eq!(mode(b"\x1b[?1003h").map(|m| m.drag), Some(true));
    assert_eq!(mode(b"\x1b[?1000h\x1b[?1000l"), None);
}

#[test]
fn mouse_bytes_encode_sgr_and_x10() {
    let none = Modifiers::empty();
    let sgr = |p, at, m| String::from_utf8(mouse_bytes(p, at, m, true).unwrap()).unwrap();
    assert_eq!(sgr(Press::Down(0), (4, 9), none), "\x1b[<0;10;5M");
    assert_eq!(sgr(Press::Up(0), (4, 9), none), "\x1b[<0;10;5m");
    assert_eq!(sgr(Press::Drag(0), (0, 0), none), "\x1b[<32;1;1M");
    assert_eq!(
        sgr(Press::Wheel { up: true }, (0, 0), none),
        "\x1b[<64;1;1M"
    );
    assert_eq!(
        sgr(Press::Wheel { up: false }, (0, 0), none),
        "\x1b[<65;1;1M"
    );
    assert_eq!(
        sgr(Press::Down(0), (0, 0), Modifiers::CTRL),
        "\x1b[<16;1;1M"
    );
    assert_eq!(
        sgr(Press::Down(2), (0, 300), Modifiers::ALT),
        "\x1b[<10;301;1M",
        "SGR has no column limit"
    );
    let x10 = |p, at| mouse_bytes(p, at, none, false);
    assert_eq!(
        x10(Press::Down(0), (4, 9)),
        Some(b"\x1b[M\x20\x2a\x25".to_vec())
    );
    assert_eq!(
        x10(Press::Up(0), (0, 0)),
        Some(b"\x1b[M\x23\x21\x21".to_vec())
    );
    assert_eq!(
        x10(Press::Down(0), (0, 300)),
        None,
        "past what one byte holds"
    );
}
