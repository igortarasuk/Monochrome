use super::*;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, NativeCode, Physical};
use iced_test::Simulator;

const TEXT: &str = "fn main() {\n    let x = (1, 2);\n}\n";

fn model() -> EditorModel {
    crate::testing::editor_model("a.rs", TEXT)
}

fn sim(e: Editor<'_, EditorInput>) -> Simulator<'_, EditorInput> {
    Simulator::with_size(
        crate::testing::settings(),
        Size::new(600.0, 300.0),
        Element::from(e),
    )
}

fn editor(m: &EditorModel) -> Editor<'_, EditorInput> {
    crate::testing::load_fonts();
    Editor::new(widget::Id::from("ed"), m, (0, 0), Look::DEFAULT, 1, |i| i)
}

fn inputs(ui: Simulator<'_, EditorInput>) -> Vec<Input> {
    ui.into_messages().map(|e| e.input).collect()
}

fn key(k: keyboard::Key, physical: Physical, modifiers: Modifiers, text: Option<&str>) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: k.clone(),
        modified_key: k,
        physical_key: physical,
        location: keyboard::Location::Standard,
        modifiers,
        repeat: false,
        text: text.map(Into::into),
    })
}

fn named(n: Named, modifiers: Modifiers) -> Event {
    key(
        keyboard::Key::Named(n),
        Physical::Unidentified(NativeCode::Unidentified),
        modifiers,
        None,
    )
}

fn ctrl(c: &str, code: Code, shift: bool) -> Event {
    let mut m = Modifiers::COMMAND;
    if shift {
        m |= Modifiers::SHIFT;
    }
    key(
        keyboard::Key::Character(c.into()),
        Physical::Code(code),
        m,
        Some(c),
    )
}

const PRESS: Event = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
const RELEASE: Event = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));

fn gutter(row: f32) -> Point {
    let h = line_height(Look::DEFAULT.mono);
    Point::new(4.0, row * h + h / 2.0)
}

#[test]
fn sizes_and_hit_testing_follow_the_metrics() {
    assert!((line_height(12.0) - 18.0).abs() < f32::EPSILON);
    assert!((line_height(14.0) - 21.0).abs() < f32::EPSILON);
    assert!((line_height(0.1) - 1.0).abs() < f32::EPSILON);
    assert_eq!(number_digits(0), 4);
    assert_eq!(number_digits(123_456), 6);
    let m = Metrics::new(12.0, 7.0, 10);
    assert!((m.gutter - (PAD + 28.0 + GAP + m.lint_w() + CHEVRON_W + BAR_W + GAP)).abs() < 1e-3);
    assert_eq!(m.fit(Size::new(m.gutter + 70.0, 36.0)), (2, 10));
    assert_eq!(
        m.hit(Point::new(1.0, 20.0), 5, 3),
        (6, 0),
        "the gutter is column 0"
    );
    assert_eq!(m.hit(Point::new(m.gutter + 7.0 * 2.4, 0.0), 0, 3), (0, 5));
    assert!((m.x_of(5, 3) - (m.gutter + 14.0)).abs() < 1e-3);
    let doc = model();
    assert_eq!(pos_at(&doc, 1, 4), 16, "line 1, past its indent");
    assert_eq!(pos_at(&doc, 99, 0), doc.doc().text().len_chars(), "clamped");
}

#[test]
fn scrolling_is_clamped_to_the_document() {
    assert_eq!(scrolled(0, 0, 10, 3, 0), (3, 0));
    assert_eq!(scrolled(2, 4, 10, -5, -9), (0, 0));
    assert_eq!(
        scrolled(8, 0, 10, 5, 2),
        (9, 2),
        "the last line at the top at most"
    );
    assert_eq!(scrolled(0, 0, 0, 5, 0), (0, 0));
}

#[test]
fn keys_map_to_commands_and_leave_the_apps_chords_alone() {
    use Command as C;
    type Row<'a> = (
        keyboard::Key,
        Physical,
        Modifiers,
        Option<&'a str>,
        Option<KeyAction>,
    );
    let none = Modifiers::empty();
    let shift = Modifiers::SHIFT;
    let ctrl = Modifiers::CTRL;
    let cmd = Modifiers::COMMAND;
    let n = |k| keyboard::Key::Named(k);
    let unid = Physical::Unidentified(NativeCode::Unidentified);
    let table: Vec<Row<'_>> = vec![
        (
            n(Named::Enter),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Newline)),
        ),
        (
            n(Named::Tab),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Indent)),
        ),
        (
            n(Named::Tab),
            unid,
            shift,
            None,
            Some(KeyAction::Command(C::Outdent)),
        ),
        (
            n(Named::Backspace),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Backspace)),
        ),
        (
            n(Named::Delete),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Delete)),
        ),
        (
            n(Named::ArrowLeft),
            unid,
            shift,
            None,
            Some(KeyAction::Command(C::Move(Motion::Left, true))),
        ),
        (
            n(Named::ArrowRight),
            unid,
            ctrl,
            None,
            Some(KeyAction::Command(C::Move(Motion::WordRight, false))),
        ),
        (
            n(Named::ArrowLeft),
            unid,
            ctrl,
            None,
            Some(KeyAction::Command(C::Move(Motion::WordLeft, false))),
        ),
        (
            n(Named::ArrowRight),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Move(Motion::Right, false))),
        ),
        (
            n(Named::ArrowUp),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Move(Motion::Up, false))),
        ),
        (
            n(Named::ArrowDown),
            unid,
            shift,
            None,
            Some(KeyAction::Command(C::Move(Motion::Down, true))),
        ),
        (
            n(Named::Home),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Move(Motion::Home, false))),
        ),
        (
            n(Named::End),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Move(Motion::End, false))),
        ),
        (
            n(Named::Home),
            unid,
            ctrl,
            None,
            Some(KeyAction::Command(C::Move(Motion::DocStart, false))),
        ),
        (
            n(Named::End),
            unid,
            ctrl,
            None,
            Some(KeyAction::Command(C::Move(Motion::DocEnd, false))),
        ),
        (
            n(Named::PageUp),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Move(Motion::PageUp(7), false))),
        ),
        (
            n(Named::PageDown),
            unid,
            none,
            None,
            Some(KeyAction::Command(C::Move(Motion::PageDown(7), false))),
        ),
        (
            n(Named::Space),
            unid,
            none,
            Some(" "),
            Some(KeyAction::Command(C::Type(" ".into()))),
        ),
        (n(Named::Escape), unid, none, None, None),
        (n(Named::ArrowLeft), unid, cmd | shift, None, None),
        (n(Named::ArrowUp), unid, cmd | Modifiers::ALT, None, None),
        (
            keyboard::Key::Character("ž".into()),
            unid,
            none,
            Some("ž"),
            Some(KeyAction::Command(C::Type("ž".into()))),
        ),
        (
            keyboard::Key::Character("σ".into()),
            Physical::Code(Code::KeyS),
            cmd,
            None,
            Some(KeyAction::Save),
        ),
        (
            keyboard::Key::Character("ζ".into()),
            Physical::Code(Code::KeyZ),
            cmd,
            None,
            Some(KeyAction::Command(C::Undo)),
        ),
        (
            keyboard::Key::Character("z".into()),
            Physical::Code(Code::KeyZ),
            cmd | shift,
            None,
            Some(KeyAction::Command(C::Redo)),
        ),
        (
            keyboard::Key::Character("y".into()),
            Physical::Code(Code::KeyY),
            cmd,
            None,
            Some(KeyAction::Command(C::Redo)),
        ),
        (
            keyboard::Key::Character("a".into()),
            Physical::Code(Code::KeyA),
            cmd,
            None,
            Some(KeyAction::Command(C::SelectAll)),
        ),
        (
            keyboard::Key::Character("c".into()),
            Physical::Code(Code::KeyC),
            cmd,
            None,
            Some(KeyAction::Copy),
        ),
        (
            keyboard::Key::Character("x".into()),
            Physical::Code(Code::KeyX),
            cmd,
            None,
            Some(KeyAction::Cut),
        ),
        (
            keyboard::Key::Character("v".into()),
            Physical::Code(Code::KeyV),
            cmd,
            None,
            Some(KeyAction::Paste),
        ),
        (
            keyboard::Key::Character("k".into()),
            Physical::Code(Code::KeyK),
            cmd,
            None,
            None,
        ),
        (
            keyboard::Key::Character("\u{7f}".into()),
            unid,
            none,
            None,
            None,
        ),
        (keyboard::Key::Unidentified, unid, none, None, None),
    ];
    for (k, p, m, text, want) in table {
        assert_eq!(key_action(&k, p, m, text, 7), want, "{k:?} {m:?}");
    }
}

#[test]
fn a_click_focuses_then_typing_and_chords_reach_the_app() {
    let m = model();
    let mut ui = sim(editor(&m));
    ui.typewrite("q");
    ui.point_at(gutter(1.0));
    ui.simulate([PRESS, RELEASE]);
    ui.typewrite("až");
    ui.simulate([
        named(Named::Enter, Modifiers::empty()),
        ctrl("s", Code::KeyS, false),
        ctrl("z", Code::KeyZ, false),
        ctrl("z", Code::KeyZ, true),
        ctrl("c", Code::KeyC, false),
        ctrl("v", Code::KeyV, false),
        Event::InputMethod(input_method::Event::Commit("ðřýŵíť".into())),
    ]);
    assert_eq!(
        inputs(ui),
        [
            Input::Command(Command::Click(12, false)),
            Input::Command(Command::Type("a".into())),
            Input::Command(Command::Type("ž".into())),
            Input::Command(Command::Newline),
            Input::Save,
            Input::Command(Command::Undo),
            Input::Command(Command::Redo),
            Input::Command(Command::Type("ðřýŵíť".into())),
        ]
    );
}

#[test]
fn a_press_outside_unfocuses_and_an_inactive_editor_takes_no_keys() {
    let m = model();
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(0.0));
    ui.simulate([PRESS, RELEASE]);
    ui.point_at(Point::new(-50.0, -50.0));
    ui.simulate([PRESS, RELEASE]);
    ui.typewrite("x");
    assert_eq!(inputs(ui), [Input::Command(Command::Click(0, false))]);
    let mut off = sim(editor(&m).active(false));
    off.point_at(gutter(0.0));
    off.simulate([PRESS, RELEASE]);
    off.typewrite("x");
    off.simulate([Event::InputMethod(input_method::Event::Commit("y".into()))]);
    assert_eq!(inputs(off), [Input::Command(Command::Click(0, false))]);
}

#[test]
fn double_click_selects_a_word_and_a_drag_extends() {
    let m = model();
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(1.0));
    ui.simulate([PRESS, RELEASE, PRESS, RELEASE]);
    let h = line_height(Look::DEFAULT.mono);
    ui.point_at(gutter(0.0));
    ui.simulate([PRESS]);
    ui.simulate([Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(4.0, 2.0 * h + 1.0),
    })]);
    ui.simulate([RELEASE]);
    ui.simulate([Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(4.0, 1.0),
    })]);
    let got = inputs(ui);
    assert_eq!(got[0], Input::Command(Command::Click(12, false)));
    assert_eq!(got[1], Input::Command(Command::Word(12)));
    assert_eq!(got[2], Input::Command(Command::Click(0, false)));
    assert_eq!(
        got[3],
        Input::Command(Command::Click(32, true)),
        "dragged to line 2"
    );
    assert_eq!(got.len(), 4, "no drag after the release");
}

#[test]
fn the_wheel_scrolls_by_lines_and_shift_scrolls_sideways() {
    let m = crate::testing::editor_model("a.txt", &"x\n".repeat(100));
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(1.0));
    ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    })]);
    ui.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(
        Modifiers::SHIFT,
    ))]);
    ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -2.0 },
    })]);
    ui.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(
        Modifiers::empty(),
    ))]);
    let h = line_height(Look::DEFAULT.mono);
    for _ in 0..2 {
        ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels {
                x: 0.0,
                y: -h * 0.6,
            },
        })]);
    }
    ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
    })]);
    assert_eq!(
        inputs(ui),
        [
            Input::Scroll { top: 3, left: 0 },
            Input::Scroll { top: 0, left: 6 },
            Input::Scroll { top: 1, left: 0 },
        ]
    );
}

#[test]
fn every_input_carries_the_size_of_the_text_area() {
    let m = model();
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(0.0));
    ui.simulate([PRESS]);
    let e = ui.into_messages().next().unwrap();
    assert_eq!(e.rows, rows_for(300.0));
    assert!(e.cols > 10);
}

fn rows_for(h: f32) -> usize {
    crate::widgets::virtual_list::rows_in(h, line_height(Look::DEFAULT.mono), f32::floor)
}

#[test]
fn the_focus_state_is_what_focus_operations_set() {
    use iced::advanced::widget::operation::Focusable;
    let mut s = State {
        dragging: true,
        preedit: Some(input_method::Preedit::default()),
        ..State::default()
    };
    assert!(!s.is_focused());
    s.focus();
    assert!(s.is_focused());
    s.unfocus();
    assert!(!s.is_focused() && !s.dragging && s.preedit.is_none());
}

#[test]
fn an_input_method_preedit_is_shown_until_its_commit() {
    let m = model();
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(0.0));
    ui.simulate([PRESS, RELEASE]);
    ui.simulate([
        Event::InputMethod(input_method::Event::Opened),
        Event::InputMethod(input_method::Event::Preedit("ni".into(), Some(0..2))),
        Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        )),
        Event::InputMethod(input_method::Event::Preedit(String::new(), None)),
        Event::InputMethod(input_method::Event::Commit("你".into())),
        Event::InputMethod(input_method::Event::Closed),
    ]);
    assert_eq!(
        inputs(ui),
        [
            Input::Command(Command::Click(0, false)),
            Input::Command(Command::Type("你".into())),
        ]
    );
}

#[test]
fn operations_see_the_editor_as_focusable() {
    let m = model();
    let mut ui = sim(editor(&m));
    assert!(ui.find("fn main() {").is_err());
}

#[test]
fn the_editor_draws_every_overlay() {
    let mut m = crate::testing::editor_model("a.rs", TEXT);
    m.set_base(1, Some("fn main() {\n}\n".into()));
    if let Some(job) = m.hunk_job() {
        m.hunks_done(job.run());
    }
    m.command(Command::Click(23, false));
    m.command(Command::Move(Motion::Right, true));
    m.command(Command::Move(Motion::Right, true));
    assert!(m.brackets().is_some() || m.doc().selection().range().len() == 2);
    let mut ui = sim(Editor::new(
        widget::Id::from("ed"),
        &m,
        (0, 1),
        Look::DEFAULT,
        9,
        |i| i,
    ));
    ui.point_at(gutter(1.0));
    ui.simulate([PRESS, RELEASE]);
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
}

#[test]
fn slow_editor_opens_and_scrolls_a_50k_line_file() {
    use std::fmt::Write as _;
    use std::time::Instant;
    let mut source = String::new();
    let mut n = 0;
    while n < 50_000 {
        let _ = writeln!(
            source,
            "/// Item {n}.\npub fn item_{n}(x: u32) -> u32 {{\n    let y = x + {n};\n    if y > 10 {{\n        y * 2\n    }} else {{\n        y\n    }}\n}}\n"
        );
        n += 10;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.rs");
    crate::testing::put(&path, &source);
    let size = Size::new(900.0, 700.0);
    let t = Instant::now();
    let mut m = EditorModel::load(&path, "big.rs").unwrap();
    let load = t.elapsed();
    let lines = m.doc().text().len_lines();
    assert!(lines > 50_000);
    let rows = rows_for(size.height);
    let t = Instant::now();
    let job = m.parse_job(0..rows).unwrap();
    m.parsed(job.run());
    let first_highlight = t.elapsed();
    let mut state = State::default();
    let ed = Editor::new(widget::Id::from("big"), &m, (0, 0), Look::DEFAULT, 1, |i| i);
    let t = Instant::now();
    ed.prepare(&mut state, size);
    let first_lines = t.elapsed();
    let t = Instant::now();
    ed.prepare(&mut state, size);
    let same_lines = t.elapsed();
    drop(ed);
    let t = Instant::now();
    let mut ui = Simulator::with_size(
        crate::testing::settings(),
        size,
        Element::from(Editor::new(
            widget::Id::from("big"),
            &m,
            (0, 0),
            Look::DEFAULT,
            1,
            |i| i,
        )),
    );
    let first_layout = t.elapsed();
    let t = Instant::now();
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    let first_draw = t.elapsed();
    drop(ui);
    let t = Instant::now();
    m.command(Command::Type("x".into()));
    let keystroke = t.elapsed();
    let t = Instant::now();
    let job = m.parse_job(0..rows).unwrap();
    m.parsed(job.run());
    let reparse = t.elapsed();
    let top = lines - rows;
    let t = Instant::now();
    let job = m.parse_job(top..top + rows).unwrap();
    m.parsed(job.run());
    let end_highlight = t.elapsed();
    let ed = Editor::new(
        widget::Id::from("big"),
        &m,
        (top, 0),
        Look::DEFAULT,
        1,
        |i| i,
    );
    let t = Instant::now();
    ed.prepare(&mut state, size);
    let end_lines = t.elapsed();
    drop(ed);
    let t = Instant::now();
    let mut ui = Simulator::with_size(
        crate::testing::settings(),
        size,
        Element::from(Editor::new(
            widget::Id::from("big"),
            &m,
            (top, 0),
            Look::DEFAULT,
            1,
            |i| i,
        )),
    );
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    let end_frame = t.elapsed();
    drop(ui);
    let mut base = source.clone();
    base.replace_range(0..3, "//!");
    m.set_base(1, Some(base));
    let t = Instant::now();
    let job = m.hunk_job().unwrap();
    m.hunks_done(job.run());
    let hunks = t.elapsed();
    let ms = std::time::Duration::from_millis;
    assert!(keystroke < ms(5), "a keystroke took {keystroke:?}");
    assert!(same_lines < ms(20), "unchanged lines took {same_lines:?}");
    assert!(
        end_lines < ms(100),
        "the lines at the end took {end_lines:?}"
    );
    eprintln!(
        "slow_editor 50k: {lines} lines, {} KiB\n  pool: load+decode+parse {load:?}, first highlight {first_highlight:?}, reparse after a key {reparse:?}, highlight at the end {end_highlight:?}, hunks {hunks:?}\n  UI thread: visible lines shaped {first_lines:?} (unchanged again {same_lines:?}, at the end {end_lines:?}), keystroke {keystroke:?}\n  simulator (incl. its font setup): first layout {first_layout:?}, first draw {first_draw:?}, frame at the end {end_frame:?}",
        source.len() / 1024
    );
}

#[test]
fn bars_mark_each_kind_on_the_rows_shown() {
    use mono_core::editor::hunks::{Hunk, HunkKind as K};
    type Row = (std::ops::Range<usize>, Vec<(usize, K)>);
    let h = |kind, lines| Hunk { kind, lines };
    let hunks = [
        h(K::Added, 2..4),
        h(K::Deleted, 6..6),
        h(K::Modified, 9..12),
        h(K::Added, 40..41),
    ];
    let table: &[Row] = &[
        (
            0..20,
            vec![
                (2, K::Added),
                (3, K::Added),
                (6, K::Deleted),
                (9, K::Modified),
                (10, K::Modified),
                (11, K::Modified),
            ],
        ),
        (3..7, vec![(3, K::Added), (6, K::Deleted)]),
        (7..10, vec![(9, K::Modified)]),
        (12..40, vec![]),
        (40..50, vec![(40, K::Added)]),
        (60..70, vec![]),
    ];
    for (rows, want) in table {
        assert_eq!(bars(&hunks, rows.clone()), *want, "{rows:?}");
    }
    assert!(bars(&[], 0..10).is_empty());
}

fn pixels(el: Element<'_, EditorInput>, size: Size) -> (Vec<u8>, usize) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frame.png");
    let mut ui = Simulator::with_size(crate::testing::settings(), size, el);
    ui.snapshot(&iced::Theme::Dark)
        .unwrap()
        .matches_image(&path)
        .unwrap();
    let written = dir
        .path()
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut reader = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&written).unwrap(),
    ))
    .read_info()
    .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    (buf, info.width as usize)
}

fn gutter_has(frame: &(Vec<u8>, usize), size: Size, y: f32, c: u32) -> bool {
    let (px, w) = frame;
    #[allow(clippy::cast_precision_loss, reason = "a frame width")]
    let scale = *w as f32 / size.width;
    let [_, r, g, b] = c.to_be_bytes();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small pixel values"
    )]
    let (y0, x1) = (
        ((y - 2.0).max(0.0) * scale) as usize,
        (80.0 * scale) as usize,
    );
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small pixel values"
    )]
    let y1 = ((y + 2.0) * scale) as usize;
    (y0..=y1).any(|yy| {
        (0..x1).any(|x| {
            let i = (yy * w + x) * 4;
            px.get(i..i + 3)
                .is_some_and(|p| p.iter().zip([r, g, b]).all(|(a, b)| a.abs_diff(b) <= 3))
        })
    })
}

#[test]
fn the_change_bars_are_drawn_in_their_colours() {
    let size = Size::new(300.0, 120.0);
    let h = line_height(Look::DEFAULT.mono);
    let mid = |row: f32| row * h + h / 2.0;
    let mut m = crate::testing::editor_model("a.txt", "a\nx\nb\nC\n");
    m.set_base(1, Some("a\nb\nc\n".into()));
    let job = m.hunk_job().unwrap();
    m.hunks_done(job.run());
    let frame = pixels(Element::from(editor(&m)), size);
    assert!(
        gutter_has(&frame, size, mid(1.0), theme::ADDED),
        "x is added"
    );
    assert!(
        gutter_has(&frame, size, mid(3.0), theme::MODIFIED),
        "C is modified"
    );
    assert!(
        !gutter_has(&frame, size, mid(0.0), theme::ADDED),
        "a is not changed"
    );
    assert!(!gutter_has(&frame, size, mid(0.0), theme::MODIFIED));
    let mut d = crate::testing::editor_model("a.txt", "a\nb\n");
    d.set_base(1, Some("a\nz\nb\n".into()));
    let job = d.hunk_job().unwrap();
    d.hunks_done(job.run());
    let frame = pixels(Element::from(editor(&d)), size);
    assert!(
        gutter_has(&frame, size, h, theme::REMOVED),
        "z's removal is marked"
    );
    assert!(!gutter_has(&frame, size, mid(0.0) - 3.0, theme::REMOVED));
}

fn gutter_tinted(frame: &(Vec<u8>, usize), size: Size, y: f32, c: u32) -> bool {
    let (px, w) = frame;
    #[allow(clippy::cast_precision_loss, reason = "a frame width")]
    let scale = *w as f32 / size.width;
    let [_, r, g, b] = c.to_be_bytes();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small pixel values"
    )]
    let (y0, y1, x1) = (
        ((y - 6.0).max(0.0) * scale) as usize,
        ((y + 6.0) * scale) as usize,
        (80.0 * scale) as usize,
    );
    (y0..=y1).any(|yy| {
        (0..x1).any(|x| {
            let i = (yy * w + x) * 4;
            px.get(i..i + 3)
                .is_some_and(|p| p.iter().zip([r, g, b]).all(|(a, b)| a.abs_diff(b) <= 40))
        })
    })
}

#[test]
fn the_lint_marks_are_drawn_in_their_severity_tokens() {
    use crate::views::repo::model::LineMark;
    let size = Size::new(300.0, 160.0);
    let h = line_height(Look::DEFAULT.mono);
    let mid = |row: f32| row * h + h / 2.0;
    let m = crate::testing::editor_model("a.txt", "a\nb\nc\nd\n");
    let mark = |line, severity| LineMark {
        line,
        severity,
        text: String::new(),
        ranges: Vec::new(),
    };
    let marks = vec![
        mark(0, Severity::Error),
        mark(2, Severity::Warning),
        mark(3, Severity::Info),
    ];
    let with = pixels(Element::from(editor(&m).lint(&marks)), size);
    assert!(
        gutter_tinted(&with, size, mid(0.0), theme::REMOVED),
        "error"
    );
    assert!(
        gutter_tinted(&with, size, mid(2.0), theme::MODIFIED),
        "warning"
    );
    assert!(
        !gutter_tinted(&with, size, mid(1.0), theme::REMOVED),
        "no mark"
    );
    assert!(!gutter_tinted(&with, size, mid(1.0), theme::MODIFIED));
    assert!(!gutter_tinted(&with, size, mid(2.0), theme::REMOVED));
    let bare = pixels(Element::from(editor(&m)), size);
    assert!(!gutter_tinted(&bare, size, mid(0.0), theme::REMOVED));
    assert!(!gutter_tinted(&bare, size, mid(2.0), theme::MODIFIED));
}

#[test]
fn the_active_block_is_measured_again_only_when_its_inputs_change() {
    let mut m = model();
    let mut state = State::default();
    let size = Size::new(600.0, 300.0);
    editor(&m).prepare(&mut state, size);
    let first = state.active_for;
    assert!(first.is_some());
    state.active = Some((9, 0..1));
    editor(&m).prepare(&mut state, size);
    assert_eq!(state.active, Some((9, 0..1)));
    m.command(Command::Click(16, false));
    editor(&m).prepare(&mut state, size);
    assert_ne!(state.active_for, first, "the cursor moved to another line");
    assert_eq!(state.active, Some((1, 1..2)));
}

#[test]
fn find_go_to_select_next_and_comment_keys() {
    let none = Modifiers::COMMAND;
    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let (r, r_code, r_mods) = if cfg!(target_os = "macos") {
        ("f", Code::KeyF, none | Modifiers::ALT)
    } else {
        ("h", Code::KeyH, none)
    };
    let char_key = |c: &str| keyboard::Key::Character(c.into());
    let table = [
        ("f", Code::KeyF, none, Some(KeyAction::Bar(BarKind::Find))),
        (r, r_code, r_mods, Some(KeyAction::Bar(BarKind::Replace))),
        ("g", Code::KeyG, none, Some(KeyAction::Bar(BarKind::GoTo))),
        ("γ", Code::KeyG, none, Some(KeyAction::Bar(BarKind::GoTo))),
        (
            "d",
            Code::KeyD,
            none,
            Some(KeyAction::Command(Command::SelectNext)),
        ),
        (
            "/",
            Code::Slash,
            none,
            Some(KeyAction::Command(Command::ToggleComment)),
        ),
        (
            ".",
            Code::Slash,
            none,
            Some(KeyAction::Command(Command::ToggleComment)),
        ),
        ("/", Code::Slash, shift, None),
        ("f", Code::KeyF, shift, None),
    ];
    for (c, code, m, want) in table {
        assert_eq!(
            key_action(&char_key(c), Physical::Code(code), m, Some(c), 5),
            want,
            "{c} {m:?}"
        );
    }
}

#[test]
fn ctrl_f_in_a_focused_editor_asks_for_the_bar() {
    let m = model();
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(0.0));
    ui.simulate([PRESS, RELEASE, ctrl("f", Code::KeyF, false)]);
    assert_eq!(
        inputs(ui),
        [
            Input::Command(Command::Click(0, false)),
            Input::Bar(BarKind::Find)
        ]
    );
}

#[test]
fn find_matches_in_view_are_marked() {
    let size = Size::new(300.0, 80.0);
    let m = crate::testing::editor_model("a.txt", "abc abc\nxyz\n");
    let plain = pixels(Element::from(editor(&m)), size);
    let hits = [0..3, 4..7, 9..10];
    let marked = pixels(Element::from(editor(&m).matches(&hits)), size);
    assert_eq!(plain.1, marked.1);
    let row = |frame: &(Vec<u8>, usize), line: f32| {
        let h = line_height(Look::DEFAULT.mono);
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "small pixel values"
        )]
        let y = ((line * h + h / 2.0) * frame.1 as f32 / size.width) as usize;
        frame.0[y * frame.1 * 4..(y + 1) * frame.1 * 4].to_vec()
    };
    assert_ne!(row(&plain, 0.0), row(&marked, 0.0), "line 1 has matches");
    assert_ne!(row(&plain, 1.0), row(&marked, 1.0), "y on line 2");
}

#[test]
fn fold_keys_are_ctrl_shift_brackets_with_alt_for_all() {
    let k = |code, alt| {
        let mut m = Modifiers::COMMAND | Modifiers::SHIFT;
        if alt {
            m |= Modifiers::ALT;
        }
        let key = keyboard::Key::Character("{".into());
        key_action(&key, Physical::Code(code), m, None, 10)
    };
    assert_eq!(
        k(Code::BracketLeft, false),
        Some(KeyAction::Fold(FoldAct::Fold))
    );
    assert_eq!(
        k(Code::BracketRight, false),
        Some(KeyAction::Fold(FoldAct::Unfold))
    );
    assert_eq!(
        k(Code::BracketLeft, true),
        Some(KeyAction::Fold(FoldAct::FoldAll))
    );
    assert_eq!(
        k(Code::BracketRight, true),
        Some(KeyAction::Fold(FoldAct::UnfoldAll))
    );
    let plain = key_action(
        &keyboard::Key::Character("[".into()),
        Physical::Code(Code::BracketLeft),
        Modifiers::COMMAND,
        Some("["),
        10,
    );
    assert_eq!(plain, None, "Ctrl+[ alone is not a fold key");
    assert_eq!(k(Code::KeyA, false), None, "Ctrl+Shift+A is the app's");
}

#[test]
fn the_chevron_cell_sits_between_the_number_and_the_bar() {
    let m = Metrics::new(12.0, 7.0, 10);
    let x = m.chevron_x();
    assert!((x - (PAD + 28.0 + GAP + m.lint_w())).abs() < 1e-3);
    assert!(m.on_chevron(x) && m.on_chevron(x + CHEVRON_W - 0.5));
    assert!(!m.on_chevron(x - 0.5), "the number");
    assert!(!m.on_chevron(x + CHEVRON_W), "the change bar");
}

#[test]
fn the_lint_cell_sits_between_the_number_and_the_chevron() {
    let m = Metrics::new(12.0, 7.0, 10);
    assert!(
        (m.lint_w() - 16.0).abs() < 1e-3,
        "the 14 px icon and a pixel each side"
    );
    assert!((m.lint_x() - (PAD + 28.0 + GAP)).abs() < 1e-3);
    assert!((m.lint_x() + m.lint_w() - m.chevron_x()).abs() < 1e-3);
    let wide = Metrics::new(16.0, 9.6, 10);
    assert!((wide.lint_w() - 20.0).abs() < 1e-3, "two characters wide");
    let narrow = Metrics::new(8.0, 3.0, 10);
    assert!(
        (narrow.lint_w() - (LINT_ICON + 2.0)).abs() < 1e-3,
        "never under the icon"
    );
    let cell = m.lint_cell(2.0 * m.line_h);
    assert!((cell.height - m.line_h).abs() < 1e-3);
    let mid = Point::new(cell.x + cell.width / 2.0, cell.y + 1.0);
    assert_eq!(m.lint_row_at(mid), Some(2));
    assert_eq!(m.lint_row_at(Point::new(m.lint_x() - 0.5, mid.y)), None);
    assert_eq!(m.lint_row_at(Point::new(m.chevron_x(), mid.y)), None);
}

#[test]
fn the_pointer_finds_the_mark_of_the_row_it_is_on() {
    use crate::views::repo::model::LineMark;
    let m = crate::testing::editor_model("a.txt", "a\nb\nc\n");
    let marks = vec![LineMark {
        line: 1,
        severity: Severity::Warning,
        text: "tflint rule: text".into(),
        ranges: Vec::new(),
    }];
    let ed = editor(&m).lint(&marks);
    let mut state = State::default();
    let metrics = ed.metrics(&mut state);
    ed.prepare(&mut state, Size::new(300.0, 120.0));
    let on = |row: f32, dx: f32| {
        let cell = metrics.lint_cell(row * metrics.line_h);
        Point::new(cell.x + dx, cell.y + 1.0)
    };
    let hit = ed
        .lint_under(&state, metrics, on(1.0, 2.0))
        .map(|(row, mark, _)| (row, mark.line, mark.severity));
    assert_eq!(hit, Some((1, 1, Severity::Warning)));
    assert!(
        ed.lint_under(&state, metrics, on(0.0, 2.0)).is_none(),
        "no mark"
    );
    assert!(ed.lint_under(&state, metrics, on(2.0, 2.0)).is_none());
    let beside = Point::new(metrics.gutter + 4.0, on(1.0, 0.0).y);
    assert!(ed.lint_under(&state, metrics, beside).is_none(), "the text");
}

#[test]
fn a_folded_header_shows_the_worst_mark_of_its_range() {
    use crate::views::repo::model::LineMark;
    let m = folded();
    let mark = |line, severity| LineMark {
        line,
        severity,
        text: String::new(),
        ranges: Vec::new(),
    };
    let marks = vec![mark(1, Severity::Warning), mark(2, Severity::Error)];
    let ed = editor(&m).lint(&marks);
    let seen = ed.lint_of(0).map(|x| (x.line, x.severity));
    assert_eq!(seen, Some((2, Severity::Error)), "the worst under the fold");
    assert!(ed.lint_of(4).is_none());
}

#[test]
fn the_fold_chip_follows_the_text_and_its_label() {
    let m = Metrics::new(12.0, 7.0, 10);
    let chip = m.chip(10, 0, 36.0, 50.0);
    assert!(
        (chip.x - m.x_of(11, 0)).abs() < 1e-3,
        "one column after the text"
    );
    assert!((chip.y - 38.0).abs() < 1e-3);
    assert!((chip.width - (50.0 + 2.0 * CHIP_PAD)).abs() < 1e-3);
    assert!((chip.height - (m.line_h - 4.0)).abs() < 1e-3);
    let scrolled = m.chip(10, 4, 0.0, 50.0);
    assert!(
        (chip.x - scrolled.x - 28.0).abs() < 1e-3,
        "moves with the scroll"
    );
    assert_eq!(chip_label(1), "⋯ 1 line");
    assert_eq!(chip_label(12), "⋯ 12 lines");
}

#[test]
fn row_marks_drop_hidden_lines_and_fold_the_worst_onto_the_header() {
    use mono_core::editor::hunks::{Hunk, HunkKind as K};
    let h = |kind, lines| Hunk { kind, lines };
    let hunks = [h(K::Added, 1..2), h(K::Modified, 3..4), h(K::Added, 8..9)];
    let folded = |l: usize| (l == 0).then_some(4);
    let rows = [0, 5, 6, 7, 8];
    assert_eq!(
        row_marks(&hunks, &rows, folded),
        vec![Some(K::Modified), None, None, None, Some(K::Added)]
    );
    let deleted = [h(K::Added, 1..2), h(K::Deleted, 2..2)];
    assert_eq!(row_marks(&deleted, &[0], folded), vec![Some(K::Deleted)]);
    assert!(row_marks(&hunks, &[], folded).is_empty());
    assert_eq!(runs(&[0, 1, 5, 6, 9]), vec![0..2, 5..7, 9..10]);
}

#[test]
fn a_tip_goes_below_its_anchor_or_above_and_stays_inside() {
    let area = Size::new(300.0, 100.0);
    let anchor = Rectangle::new(Point::new(200.0, 20.0), Size::new(60.0, 20.0));
    let size = Size::new(150.0, 40.0);
    let below = tip_rect(anchor, size, area);
    assert_eq!(below.position(), Point::new(150.0, 40.0), "clamped left");
    let low = Rectangle::new(Point::new(10.0, 70.0), Size::new(60.0, 20.0));
    assert_eq!(tip_rect(low, size, area).position(), Point::new(10.0, 30.0));
    let wide = tip_rect(low, Size::new(400.0, 40.0), area);
    assert!(wide.x.abs() < f32::EPSILON, "never left of the widget");
}

#[test]
fn a_button_tip_sits_below_the_card_or_above_it_never_over_text() {
    let area = Size::new(800.0, 600.0);
    let card = Rectangle::new(Point::new(100.0, 100.0), Size::new(300.0, 90.0));
    let button = Rectangle::new(Point::new(320.0, 160.0), Size::new(70.0, 20.0));
    let tip = button_tip(button, card, 150.0, area);
    assert_eq!(tip.position(), Point::new(240.0, 194.0), "below the card");
    assert_eq!(tip.size(), Size::new(150.0, 20.0));
    let low = Rectangle::new(Point::new(100.0, 500.0), Size::new(300.0, 90.0));
    let button = Rectangle::new(Point::new(320.0, 560.0), Size::new(70.0, 20.0));
    let tip = button_tip(button, low, 150.0, area);
    assert_eq!(tip.position(), Point::new(240.0, 476.0), "above the card");
    let wide = button_tip(button, low, 600.0, area);
    assert!(
        (wide.x - low.x).abs() < f32::EPSILON,
        "never left of the card"
    );
}

fn card_at_line(look: Look, line: usize) -> CardLayout {
    let m = crate::testing::editor_model("a.rs", &"x\n".repeat(30));
    let area = Size::new(700.0, 300.0);
    let mut state = State::default();
    let mut blame = carded();
    blame.line = line;
    let ed = Editor::new(widget::Id::from("ed"), &m, (0, 0), look, 1, |i| i).blame(Some(blame));
    ed.prepare(&mut state, area);
    let mt = ed.metrics(&mut state);
    ed.card_at(&state, mt, area).expect("the card is open")
}

#[test]
fn a_card_button_tip_never_covers_the_card_at_either_font() {
    use crate::testing::geometry::{disjoint, inside};
    let area = Rectangle::new(Point::ORIGIN, Size::new(700.0, 300.0));
    for ui in [13.0, 16.0] {
        let look = Look {
            ui,
            mono: ui + 1.0,
            ..Look::DEFAULT
        };
        for line in [0, 8] {
            let card = card_at_line(look, line);
            for button in [card.short, card.copy] {
                let tip = button_tip(button, card.rect, 150.0, area.size());
                assert!(
                    disjoint(tip, card.rect),
                    "{ui} px, line {line}: {tip:?} covers {:?}",
                    card.rect
                );
                assert!(inside(tip, area), "{ui} px, line {line}: {tip:?}");
            }
        }
    }
}

const FOLDED: &str = "fn a() {\n    x;\n    y;\n}\nfn b() {}\n";

fn folded() -> EditorModel {
    let mut m = crate::testing::editor_model("a.rs", FOLDED);
    assert!(m.fold(0));
    m
}

fn at_row(x: f32, row: f32) -> Point {
    let h = line_height(Look::DEFAULT.mono);
    Point::new(x, row * h + h / 2.0)
}

fn chevron_x(state_char_w: f32) -> f32 {
    Metrics::new(Look::DEFAULT.mono, state_char_w, 5).chevron_x() + CHEVRON_W / 2.0
}

#[test]
fn a_chevron_or_chip_press_toggles_and_rows_skip_folded_bodies() {
    let m = folded();
    let mut ui = sim(editor(&m));
    let char_w = {
        let mut state = State::default();
        editor(&m).char_width(&mut state)
    };
    ui.point_at(at_row(chevron_x(char_w), 0.0));
    ui.simulate([PRESS, RELEASE]);
    ui.point_at(at_row(chevron_x(char_w), 1.0));
    ui.simulate([PRESS, RELEASE]);
    let metrics = Metrics::new(Look::DEFAULT.mono, char_w, 5);
    let chip = metrics.chip(8, 0, 0.0, 10.0);
    ui.point_at(Point::new(chip.x + 2.0, chip.y + 2.0));
    ui.simulate([PRESS, RELEASE]);
    let got = inputs(ui);
    assert_eq!(
        got[0],
        Input::Fold(FoldAct::Toggle(0)),
        "the header's chevron"
    );
    let line4 = m.doc().text().line_to_char(4);
    assert_eq!(
        got[1],
        Input::Command(Command::Click(line4, false)),
        "no range there"
    );
    assert_eq!(got[2], Input::Fold(FoldAct::Toggle(0)), "the chip");
    assert_eq!(got.len(), 3);
}

#[test]
fn the_wheel_steps_over_folded_bodies() {
    let m = folded();
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(1.0));
    ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    })]);
    assert_eq!(inputs(ui), [Input::Scroll { top: 5, left: 0 }], "0, 4, 5");
}

fn box_has(frame: &(Vec<u8>, usize), size: Size, r: Rectangle, c: u32) -> bool {
    let (px, w) = frame;
    #[allow(clippy::cast_precision_loss, reason = "a frame width")]
    let scale = *w as f32 / size.width;
    let [_, cr, cg, cb] = c.to_be_bytes();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small pixel values"
    )]
    let span = |a: f32, b: f32| (a * scale) as usize..(b * scale) as usize;
    span(r.y, r.y + r.height).any(|y| {
        span(r.x, r.x + r.width).any(|x| {
            let i = (y * w + x) * 4;
            px.get(i..i + 3)
                .is_some_and(|p| p.iter().zip([cr, cg, cb]).all(|(a, b)| a.abs_diff(b) <= 3))
        })
    })
}

fn box_has_run(frame: &(Vec<u8>, usize), size: Size, r: Rectangle, c: u32, run: usize) -> bool {
    let (px, w) = frame;
    #[allow(clippy::cast_precision_loss, reason = "a frame width")]
    let scale = *w as f32 / size.width;
    let [_, cr, cg, cb] = c.to_be_bytes();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small pixel values"
    )]
    let span = |a: f32, b: f32| (a * scale) as usize..(b * scale) as usize;
    span(r.y, r.y + r.height).any(|y| {
        let mut n = 0;
        span(r.x, r.x + r.width).any(|x| {
            let i = (y * w + x) * 4;
            let hit = px
                .get(i..i + 3)
                .is_some_and(|p| p.iter().zip([cr, cg, cb]).all(|(a, b)| a.abs_diff(b) <= 1));
            n = if hit { n + 1 } else { 0 };
            n >= run
        })
    })
}

#[test]
fn a_folded_header_draws_its_chip_and_chevron_and_the_blame_follows_the_line() {
    let size = Size::new(600.0, 120.0);
    let h = line_height(Look::DEFAULT.mono);
    let m = folded();
    let blame = InlineBlame {
        line: 0,
        text: "Ann, 3 days ago".into(),
        card: None,
    };
    let ed = editor(&m).blame(Some(blame));
    let frame = pixels(Element::from(ed), size);
    let raised = Look::DEFAULT.raised();
    let row0 = Rectangle::new(Point::new(0.0, 0.0), Size::new(size.width, h));
    assert!(
        box_has_run(&frame, size, row0, raised, 12),
        "the chip's surface"
    );
    let row1 = Rectangle::new(Point::new(0.0, h), Size::new(size.width, h));
    assert!(
        !box_has_run(&frame, size, row1, raised, 12),
        "no chip on an open line"
    );
    let gutter_box = Rectangle::new(Point::new(40.0, 0.0), Size::new(30.0, h));
    assert!(
        box_has(&frame, size, gutter_box, theme::TEXT_MUTED),
        "the folded chevron is drawn"
    );
    let right = Rectangle::new(Point::new(260.0, 0.0), Size::new(300.0, h));
    assert!(box_has(&frame, size, right, theme::TEXT_FAINT), "the blame");
    let plain = pixels(Element::from(editor(&m)), size);
    assert!(
        !box_has(&plain, size, right, theme::TEXT_FAINT),
        "nothing there without blame"
    );
}

const OID: &str = "c0ffee0000000000000000000000000000000001";

fn carded() -> InlineBlame {
    InlineBlame {
        line: 0,
        text: "Ann, 3 days ago".into(),
        card: Some(BlameCard {
            author: "Ann".into(),
            email: "ann@example.com".into(),
            message: "Fix the parser\n\nA longer body.".into(),
            date: "13/10/2026 09:00".into(),
            oid: OID.into(),
        }),
    }
}

fn card_geometry(m: &EditorModel, size: Size) -> (Rectangle, CardLayout) {
    let mut state = State::default();
    let ed = editor(m).blame(Some(carded()));
    ed.prepare(&mut state, size);
    let mt = ed.metrics(&mut state);
    (
        ed.blame_rect(&state, mt).unwrap(),
        ed.card_at(&state, mt, size).unwrap(),
    )
}

#[test]
fn hovering_the_blame_opens_its_card_and_the_card_buttons_act() {
    let size = Size::new(700.0, 300.0);
    let m = crate::testing::editor_model("a.rs", "x\ny\n");
    let (rect, card) = card_geometry(&m, size);
    assert!(card.rect.y >= rect.y + rect.height - 0.5, "below the blame");
    let mut ui = Simulator::with_size(
        crate::testing::settings(),
        size,
        Element::from(editor(&m).blame(Some(carded()))),
    );
    let mv = |ui: &mut Simulator<'_, EditorInput>, p: Point| {
        ui.point_at(p);
        ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: p })]);
    };
    let middle = |r: Rectangle| Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0);
    mv(
        &mut ui,
        Point::new(rect.x + 4.0, rect.y + rect.height / 2.0),
    );
    mv(&mut ui, middle(card.message));
    mv(&mut ui, middle(card.short));
    ui.simulate([PRESS, RELEASE]);
    mv(&mut ui, middle(card.copy));
    ui.simulate([PRESS, RELEASE]);
    mv(&mut ui, Point::new(rect.x + 4.0, size.height - 5.0));
    mv(&mut ui, middle(card.copy));
    ui.simulate([PRESS, RELEASE]);
    let got = inputs(ui);
    assert_eq!(got[0], Input::BlameCard(OID.into()), "opened once");
    assert_eq!(got[1], Input::OpenCommit(OID.into()));
    assert_eq!(got[2], Input::CopySha(OID.into()));
    assert!(
        matches!(got[3], Input::Command(Command::Click(..))),
        "{got:?}"
    );
    assert_eq!(got.len(), 4);
}

#[test]
fn an_open_card_draws_its_border_and_a_line_without_a_card_has_none() {
    let size = Size::new(700.0, 300.0);
    let m = crate::testing::editor_model("a.rs", "x\ny\n");
    let (rect, card) = card_geometry(&m, size);
    let mut ui = Simulator::with_size(
        crate::testing::settings(),
        size,
        Element::from(editor(&m).blame(Some(carded()))),
    );
    let over = Point::new(rect.x + 4.0, rect.y + rect.height / 2.0);
    ui.point_at(over);
    ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: over })]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("card.png");
    ui.snapshot(&iced::Theme::Dark)
        .unwrap()
        .matches_image(&path)
        .unwrap();
    let written = dir
        .path()
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut reader = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&written).unwrap(),
    ))
    .read_info()
    .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let frame = (buf, info.width as usize);
    let edge = Rectangle::new(card.rect.position(), Size::new(card.rect.width, 3.0));
    assert!(
        box_has(&frame, size, edge, theme::BORDER_STRONG),
        "the card's border"
    );
    let mut plain = carded();
    plain.card = None;
    let mut state = State::default();
    let ed = editor(&m).blame(Some(plain));
    ed.prepare(&mut state, size);
    let mt = ed.metrics(&mut state);
    assert!(ed.card_at(&state, mt, size).is_none(), "no card to open");
}

#[test]
fn the_card_layout_stacks_header_message_and_footer() {
    let anchor = Rectangle::new(Point::new(100.0, 20.0), Size::new(80.0, 20.0));
    let sizes = CardSizes {
        line_h: 20.0,
        header_w: 150.0,
        message: Size::new(300.0, 60.0),
        date_w: 100.0,
        short_w: 60.0,
        copy_w: 60.0,
    };
    let c = card_layout(anchor, sizes, Size::new(800.0, 600.0));
    assert_eq!(c.rect.position(), Point::new(100.0, 40.0));
    assert!((c.rect.width - (300.0 + 2.0 * CARD_PAD)).abs() < 1e-3);
    let h = CARD_PAD + 20.0 + CARD_GAP + 60.0 + CARD_GAP + 20.0 + CARD_PAD;
    assert!((c.rect.height - h).abs() < 1e-3);
    assert!(c.message.y > c.avatar.y + 19.0 && c.footer_y > c.message.y + 59.0);
    assert!((c.copy.x + c.copy.width - (c.rect.x + c.rect.width - CARD_PAD)).abs() < 1e-3);
    assert!(
        c.short.x + c.short.width <= c.copy.x,
        "short id left of the button"
    );
    let long = CardSizes {
        message: Size::new(900.0, 2_000.0),
        ..sizes
    };
    let c = card_layout(anchor, long, Size::new(800.0, 600.0));
    assert!((c.rect.width - CARD_W.1).abs() < 1e-3, "at most the widest");
    assert!(
        (c.message.height - CARD_LINES * 20.0).abs() < 1e-3,
        "clipped"
    );
}

#[test]
fn the_pointer_is_a_hand_over_a_fold_target() {
    let m = folded();
    let mut state = State::default();
    let ed = editor(&m);
    ed.prepare(&mut state, Size::new(600.0, 300.0));
    let mt = ed.metrics(&mut state);
    let x = mt.chevron_x() + 1.0;
    assert_eq!(ed.fold_press(&state, mt, Point::new(x, 2.0), 0), Some(0));
    assert_eq!(
        ed.fold_press(&state, mt, Point::new(x, 2.0), 1),
        None,
        "line 4"
    );
    assert_eq!(
        ed.fold_press(&state, mt, Point::new(x, 2.0), 9),
        None,
        "no row"
    );
    assert_eq!(
        ed.fold_press(&state, mt, Point::new(mt.gutter + 2.0, 2.0), 0),
        None
    );
}

fn long_words() -> EditorModel {
    let text = format!("{}\nend\n", "word ".repeat(60).trim_end());
    crate::testing::editor_model("a.txt", &text)
}

fn char_w_of(m: &EditorModel) -> f32 {
    let mut state = State::default();
    editor(m).char_width(&mut state)
}

#[test]
fn a_wrapped_line_is_shaped_per_row_and_numbered_once() {
    let m = long_words();
    let metrics = Metrics::new(Look::DEFAULT.mono, char_w_of(&m), 3);
    let size = Size::new(metrics.gutter + 20.0 * metrics.char_w, 200.0);
    let mut state = State::default();
    editor(&m).wrap(true, 0).prepare(&mut state, size);
    let rows: Vec<(usize, usize)> = state.rows.iter().map(|r| (r.line, r.sub)).collect();
    assert_eq!(rows[..3], [(0, 0), (0, 1), (0, 2)]);
    assert!(state.rows.iter().all(|r| r.end - r.start <= 20));
    assert_eq!(state.lines.len(), state.rows.len(), "a paragraph per row");
    let numbered: Vec<bool> = state.numbers.iter().map(Option::is_some).collect();
    let firsts: Vec<bool> = state.rows.iter().map(|r| r.sub == 0).collect();
    assert_eq!(numbered, firsts, "numbers on first rows only");
    editor(&m).wrap(true, 1).prepare(&mut state, size);
    assert_eq!((state.rows[0].line, state.rows[0].sub), (0, 1));
    editor(&m).prepare(&mut state, size);
    assert_eq!(state.rows.len(), 3, "two lines and the empty last");
    assert!(state.numbers.iter().all(Option::is_some));
}

#[test]
fn a_press_on_a_continuation_row_lands_in_that_rows_text() {
    let m = long_words();
    let char_w = char_w_of(&m);
    let metrics = Metrics::new(Look::DEFAULT.mono, char_w, 3);
    let cols = metrics.fit(Size::new(600.0, 300.0)).1;
    let row1 = m.rows((0, 0), 2, Wrap::Cols(cols))[1];
    let mut ui = sim(editor(&m).wrap(true, 0));
    ui.point_at(at_row(metrics.gutter + 3.0 * char_w + 1.0, 1.0));
    ui.simulate([PRESS, RELEASE]);
    ui.point_at(at_row(590.0, 0.0));
    ui.simulate([PRESS, RELEASE]);
    let got = inputs(ui);
    assert_eq!(
        got[0],
        Input::Command(Command::Click(row1.start + 3, false))
    );
    assert_eq!(
        got[1],
        Input::Command(Command::Click(row1.start - 1, false))
    );
}

#[test]
fn the_wheel_scrolls_wrapped_rows_and_never_sideways() {
    let m = long_words();
    let mut ui = sim(editor(&m).wrap(true, 0));
    ui.point_at(gutter(1.0));
    let wheel = |x, y| {
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x, y },
        })
    };
    ui.simulate([wheel(0.0, -1.0), wheel(-1.0, 0.0)]);
    let got = inputs(ui);
    assert_eq!(
        got,
        [Input::ScrollRows { top: 0, sub: 3 }],
        "rows, not lines"
    );
}

#[test]
fn alt_z_toggles_the_wrap() {
    let z = |m| {
        key(
            keyboard::Key::Character("z".into()),
            Physical::Code(Code::KeyZ),
            m,
            None,
        )
    };
    let m = model();
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(0.0));
    ui.simulate([PRESS, RELEASE, z(Modifiers::ALT)]);
    let got = inputs(ui);
    assert_eq!(got.last(), Some(&Input::ToggleWrap));
    let act = |m: Modifiers| {
        let k = keyboard::Key::Character("z".into());
        key_action(&k, Physical::Code(Code::KeyZ), m, None, 10)
    };
    assert_eq!(act(Modifiers::ALT), Some(KeyAction::ToggleWrap));
    assert_ne!(
        act(Modifiers::ALT | Modifiers::SHIFT),
        Some(KeyAction::ToggleWrap)
    );
    assert_eq!(
        act(Modifiers::COMMAND),
        Some(KeyAction::Command(Command::Undo))
    );
}

#[test]
fn a_wrapped_line_has_its_bar_on_the_first_row_and_blame_after_the_last() {
    let size = Size::new(300.0, 120.0);
    let h = line_height(Look::DEFAULT.mono);
    let mid = |row: f32| row * h + h / 2.0;
    let text = format!("{}\nend\n", "word ".repeat(12).trim_end());
    let mut m = crate::testing::editor_model("a.txt", &text);
    m.set_base(1, Some("x\nend\n".into()));
    let job = m.hunk_job().unwrap();
    m.hunks_done(job.run());
    let ed = editor(&m).wrap(true, 0).blame(Some(blame_of_0()));
    let frame = pixels(Element::from(ed), size);
    assert!(gutter_has(&frame, size, mid(0.0), theme::MODIFIED));
    assert!(
        !gutter_has(&frame, size, mid(1.0), theme::MODIFIED),
        "no bar on a continuation row"
    );
    let numbers = Metrics::new(Look::DEFAULT.mono, char_w_of(&m), 3).chevron_x();
    #[allow(clippy::cast_precision_loss, reason = "a few rows")]
    let cell = |row: usize| Rectangle::new(Point::new(0.0, row as f32 * h), Size::new(numbers, h));
    assert!(box_has(&frame, size, cell(0), theme::TEXT), "the number");
    assert!(
        !box_has(&frame, size, cell(1), theme::TEXT),
        "no number on a continuation row"
    );
    let last = m.rows((0, 0), 99, Wrap::Cols(m_cols(&m, size)));
    let last_row = last.iter().position(|r| r.last).unwrap();
    assert!(last_row > 0, "the line wraps");
    #[allow(clippy::cast_precision_loss, reason = "a few rows")]
    let band =
        |row: usize| Rectangle::new(Point::new(0.0, row as f32 * h), Size::new(size.width, h));
    assert!(
        box_has(&frame, size, band(last_row), theme::TEXT_FAINT),
        "the blame"
    );
    let mut state = State::default();
    let ed = editor(&m).wrap(true, 0).blame(Some(blame_of_0()));
    ed.prepare(&mut state, size);
    let metrics = ed.metrics(&mut state);
    let rect = ed.blame_rect(&state, metrics).unwrap();
    #[allow(clippy::cast_precision_loss, reason = "a few rows")]
    let want = last_row as f32 * h;
    assert!((rect.y - want).abs() < 1e-3, "after the last row");
}

fn m_cols(m: &EditorModel, size: Size) -> usize {
    Metrics::new(Look::DEFAULT.mono, char_w_of(m), 3)
        .fit(size)
        .1
}

fn blame_of_0() -> InlineBlame {
    InlineBlame {
        line: 0,
        text: "Ann, 3 days ago".into(),
        card: None,
    }
}

#[test]
fn a_second_frame_reuses_the_broken_lines() {
    let text = format!("{}\n", "{\"k\": 1}, ".repeat(5_000));
    let m = crate::testing::editor_model("a.json", &text);
    let size = Size::new(400.0, 200.0);
    let mut state = State::default();
    editor(&m).wrap(true, 0).prepare(&mut state, size);
    let first = state.row_cache.misses();
    assert!(first > 0 && state.rows.len() > 2, "the line wraps");
    editor(&m).wrap(true, 3).prepare(&mut state, size);
    assert_eq!(state.row_cache.misses(), first, "nothing broken again");
    editor(&m)
        .wrap(true, 0)
        .prepare(&mut state, Size::new(500.0, 200.0));
    assert!(state.row_cache.misses() > first, "a new width breaks again");
}

#[test]
fn two_files_through_one_state_keep_their_own_breaks() {
    let a = crate::testing::editor_model("a.md", &"aa ".repeat(40));
    let b = crate::testing::editor_model("b.md", &"bbbbb ".repeat(40));
    let size = Size::new(400.0, 200.0);
    let mut state = State::default();
    let rows = |state: &State| -> Vec<(usize, usize)> {
        state.rows.iter().map(|r| (r.start, r.end)).collect()
    };
    editor(&a).wrap(true, 0).prepare(&mut state, size);
    editor(&b).wrap(true, 0).prepare(&mut state, size);
    let shared = rows(&state);
    let mut fresh = State::default();
    editor(&b).wrap(true, 0).prepare(&mut fresh, size);
    assert_eq!(shared, rows(&fresh), "b's own breaks");
    let other = Editor::new(widget::Id::from("ed"), &a, (0, 0), Look::DEFAULT, 2, |i| i);
    other.wrap(true, 0).prepare(&mut state, size);
    assert_eq!(state.row_cache.misses(), 1, "only a's line, broken anew");
}

#[test]
fn a_lint_tip_wraps_inside_a_narrow_editor_and_is_shaped_once() {
    use crate::views::repo::model::LineMark;
    assert!((lint_tip_room(2000.0, 7.0) - (CARD_W.1 - 2.0 * CARD_PAD)).abs() < 1e-3);
    assert!((lint_tip_room(100.0, 7.0) - (100.0 - 2.0 * CARD_GAP)).abs() < 1e-3);
    assert!((lint_tip_room(4.0, 7.0) - 7.0).abs() < 1e-3, "never zero");
    let m = crate::testing::editor_model("a.txt", "a\nb\n");
    let long = "tflint rule: a message long enough to wrap in a narrow editor";
    let marks = vec![LineMark {
        line: 1,
        severity: Severity::Warning,
        text: long.into(),
        ranges: Vec::new(),
    }];
    let ed = editor(&m).lint(&marks);
    let mut state = State::default();
    let metrics = ed.metrics(&mut state);
    ed.prepare(&mut state, Size::new(160.0, 120.0));
    let cell = metrics.lint_cell(metrics.line_h);
    let on = Some(Point::new(cell.x + 2.0, cell.y + 1.0));
    let tip = ed.lint_tip_for(&state, metrics, on, 160.0).unwrap();
    assert_eq!(tip.anchor, cell, "the tip points at the cell");
    assert!(tip.text.min_width() <= 160.0 - 2.0 * CARD_GAP + 0.5);
    state.lint_tip = Some(tip);
    let key = state.lint_tip.as_ref().unwrap().key;
    let again = ed.lint_tip_for(&state, metrics, on, 160.0).unwrap();
    assert_eq!(again.key, key, "same message, size and room: kept");
    let wider = ed.lint_tip_for(&state, metrics, on, 600.0).unwrap();
    assert_ne!(wider.key, key, "another room: shaped again");
    assert!(ed.lint_tip_for(&state, metrics, None, 160.0).is_none());
}

#[test]
fn a_hovered_mark_draws_its_message_and_a_quiet_move_in_its_row_keeps_it() {
    use crate::views::repo::model::LineMark;
    let m = crate::testing::editor_model("a.txt", "a\nb\nc\n");
    let marks = vec![LineMark {
        line: 1,
        severity: Severity::Warning,
        text: "tflint rule: text".into(),
        ranges: Vec::new(),
    }];
    let mut state = State::default();
    let ed = editor(&m).lint(&marks);
    let metrics = ed.metrics(&mut state);
    let cell = metrics.lint_cell(metrics.line_h);
    let mut ui = Simulator::with_size(
        crate::testing::settings(),
        Size::new(300.0, 120.0),
        Element::from(editor(&m).lint(&marks)),
    );
    for dx in [2.0, 3.0] {
        let at = Point::new(cell.x + dx, cell.y + 1.0);
        ui.point_at(at);
        ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved {
            position: at,
        })]);
    }
    assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
}

fn long() -> EditorModel {
    crate::testing::editor_model("a.txt", &"x\n".repeat(200))
}

fn thumb_at(look: Look, size: Size, top: usize) -> Option<Rectangle> {
    use crate::views::repo::chrome::mono_width;
    let m = long();
    let e = Editor::new(
        widget::Id::from("ed"),
        &m,
        (top, 0),
        look,
        1,
        |i: EditorInput| i,
    );
    let metrics = Metrics::new(look.mono, mono_width("0", look.mono), 200);
    e.scrollbar_thumb(size, metrics)
}

#[test]
fn the_scrollbar_thumb_lies_inside_the_editor_at_both_font_sizes() {
    let size = Size::new(600.0, 300.0);
    for ui in [13.0, 16.0] {
        let look = Look {
            ui,
            mono: ui + 1.0,
            ..Look::DEFAULT
        };
        let line_h = line_height(look.mono);
        let whole = Rectangle::new(Point::ORIGIN, size);
        let mut last_y = -1.0;
        for top in [0, 60, 199] {
            let t = thumb_at(look, size, top).expect("a long document has a thumb");
            assert!(
                t.x >= whole.x
                    && t.y >= whole.y
                    && t.x + t.width <= size.width + 0.01
                    && t.y + t.height <= size.height + 0.01,
                "{ui} px, line {top}: {t:?}"
            );
            assert!(t.height >= line_h, "{ui} px: {t:?} is under a line");
            assert!(t.y > last_y, "{ui} px: the thumb moves down with the text");
            last_y = t.y;
        }
        let short = crate::testing::editor_model("a.txt", "x\n");
        let e = Editor::new(
            widget::Id::from("ed"),
            &short,
            (0, 0),
            look,
            1,
            |i: EditorInput| i,
        );
        assert_eq!(
            e.scrollbar_thumb(size, Metrics::new(look.mono, 8.0, 1)),
            None
        );
    }
}

#[test]
fn dragging_the_thumb_scrolls_to_the_lines_under_it_and_a_release_ends_it() {
    let m = long();
    let mut ui = sim(editor(&m));
    let size = Size::new(600.0, 300.0);
    let metrics = Metrics::new(
        Look::DEFAULT.mono,
        crate::views::repo::chrome::mono_width("0", Look::DEFAULT.mono),
        200,
    );
    let thumb = editor(&m).scrollbar_thumb(size, metrics).unwrap();
    let grab = Point::new(thumb.x + 4.0, thumb.y + thumb.height / 2.0);
    ui.point_at(grab);
    ui.simulate([PRESS]);
    ui.point_at(Point::new(grab.x, grab.y + 100.0));
    ui.simulate([Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(grab.x, grab.y + 100.0),
    })]);
    ui.simulate([RELEASE]);
    ui.simulate([Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(grab.x, grab.y + 200.0),
    })]);
    let got = inputs(ui);
    let tops: Vec<usize> = got
        .iter()
        .filter_map(|i| match i {
            Input::Scroll { top, left: 0 } => Some(*top),
            _ => None,
        })
        .collect();
    assert!(
        tops.last().is_some_and(|t| (60..140).contains(t)),
        "{got:?}"
    );
    assert!(
        !got.iter().any(|i| matches!(i, Input::Command(_))),
        "a thumb press selects nothing: {got:?}"
    );
}

#[test]
fn a_press_on_the_rail_off_the_thumb_jumps_there_and_the_wheel_still_works() {
    let m = long();
    let mut ui = sim(editor(&m));
    ui.point_at(Point::new(595.0, 250.0));
    ui.simulate([PRESS]);
    ui.simulate([RELEASE]);
    ui.point_at(gutter(1.0));
    ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    })]);
    let got = inputs(ui);
    assert!(
        matches!(got.first(), Some(Input::Scroll { top, .. }) if *top > 100),
        "{got:?}"
    );
    assert!(
        matches!(got.last(), Some(Input::Scroll { top: 3, .. })),
        "{got:?}"
    );
}

#[test]
fn a_wrapped_editor_scrolls_by_rows_from_the_thumb() {
    let m = long();
    let mut ui = sim(editor(&m).wrap(true, 0));
    ui.point_at(Point::new(595.0, 250.0));
    ui.simulate([PRESS]);
    let got = inputs(ui);
    assert!(
        matches!(got.first(), Some(Input::ScrollRows { top, sub: 0 }) if *top > 100),
        "{got:?}"
    );
}

#[test]
fn the_editor_with_a_scrollbar_draws_both_hot_and_idle() {
    let m = long();
    let mut idle = sim(editor(&m));
    assert!(idle.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
    let mut hot = sim(editor(&m));
    hot.point_at(Point::new(595.0, 10.0));
    hot.simulate([Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(595.0, 10.0),
    })]);
    assert!(hot.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
}

#[test]
fn change_marks_are_two_pixel_bars_and_a_removal_marks_the_boundary() {
    let bar = change_mark(HunkKind::Added, 50.0, 100.0, 21.0);
    assert_eq!(
        bar,
        Rectangle::new(Point::new(50.0, 100.0), Size::new(2.0, 21.0))
    );
    assert_eq!(change_mark(HunkKind::Modified, 50.0, 100.0, 21.0), bar);
    let cut = change_mark(HunkKind::Deleted, 50.0, 100.0, 21.0);
    assert!((cut.height - 2.0).abs() < f32::EPSILON, "{cut:?}");
    assert!(
        cut.y < 100.0 && cut.y + cut.height > 100.0,
        "on the boundary"
    );
    let tones = [HunkKind::Added, HunkKind::Modified, HunkKind::Deleted].map(change_tone);
    assert_eq!(tones, [theme::ADDED, theme::MODIFIED, theme::REMOVED]);
}

#[test]
fn without_its_scrollbar_the_rail_is_text_and_there_is_no_thumb() {
    let m = long();
    let size = Size::new(600.0, 300.0);
    let metrics = Metrics::new(
        Look::DEFAULT.mono,
        crate::views::repo::chrome::mono_width("0", Look::DEFAULT.mono),
        200,
    );
    assert!(
        editor(&m)
            .scrollbar(false)
            .scrollbar_thumb(size, metrics)
            .is_none()
    );
    let mut ui = sim(editor(&m).scrollbar(false));
    ui.point_at(Point::new(595.0, 250.0));
    ui.simulate([PRESS]);
    let got = inputs(ui);
    assert!(
        matches!(got.first(), Some(Input::Command(Command::Click(..)))),
        "a press there places the cursor: {got:?}"
    );
}

const ANSIBLE_RUN: &[u8] =
    include_bytes!("../../../../../tests/fixtures/lint/ansible_lint_file.json");
const ANSIBLE_INPUT: &str =
    include_str!("../../../../../tests/fixtures/lint/ansible_lint_file_input.yml");
const INFO_BLUE: u32 = theme::INFO;

fn ansible_marks() -> Vec<crate::views::repo::model::LineMark> {
    use crate::views::repo::jobs::lint_testing::{Replay, bin_dir};
    use mono_core::diagnostics::Tool;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("roles/web/tasks/main.yml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    crate::testing::put(file, ANSIBLE_INPUT);
    let bins = bin_dir(&["ansible-lint"]);
    let runner = Replay::new(|_| mono_agents::lint::Raw {
        code: Some(2),
        stdout: ANSIBLE_RUN.to_vec(),
        stderr: String::new(),
    });
    let path = bins.path().as_os_str();
    let report = mono_agents::lint::scan(dir.path(), &[Tool::AnsibleLint], &*runner, path, None);
    let found: Vec<&_> = report.diagnostics.iter().collect();
    assert_eq!(found.len(), 3, "{found:?}");
    crate::views::repo::model::line_marks(&found)
}

fn rows_with(frame: &(Vec<u8>, usize), size: Size, r: Rectangle, c: u32) -> Vec<usize> {
    let (px, w) = frame;
    #[allow(clippy::cast_precision_loss, reason = "a frame width")]
    let scale = *w as f32 / size.width;
    let [_, cr, cg, cb] = c.to_be_bytes();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small pixel values"
    )]
    let span = |a: f32, b: f32| (a * scale) as usize..(b * scale) as usize;
    span(r.y, r.y + r.height)
        .filter(|y| {
            span(r.x, r.x + r.width).any(|x| {
                let i = (y * w + x) * 4;
                px.get(i..i + 3)
                    .is_some_and(|p| p.iter().zip([cr, cg, cb]).all(|(a, b)| a.abs_diff(b) <= 3))
            })
        })
        .collect()
}

#[test]
fn lint_findings_draw_a_wavy_underline_and_a_severity_icon_at_13_and_16_px() {
    let marks = ansible_marks();
    let m = crate::testing::editor_model("main.yml", ANSIBLE_INPUT);
    let size = Size::new(700.0, 400.0);
    let warning = severity_tone(Severity::Warning);
    for mono in [13.0, 16.0] {
        crate::testing::load_fonts();
        let look = Look {
            mono,
            ..Look::DEFAULT
        };
        let ed = || Editor::new(widget::Id::from("ed"), &m, (0, 0), look, 1, |i| i);
        let metrics = ed().metrics(&mut State::default());
        let h = metrics.line_h;
        let x = |col: usize| metrics.x_of(col, 0);
        #[allow(clippy::cast_precision_loss, reason = "rows on screen")]
        let band = |row: usize, from: f32, to: f32| {
            Rectangle::new(
                Point::new(from, row as f32 * h + h - 4.0),
                Size::new(to - from, 4.0),
            )
        };
        let with = pixels(Element::from(ed().lint(&marks)), size);
        let bare = pixels(Element::from(ed()), size);
        let word = band(1, x(8) + 1.0, x(15) - 1.0);
        let under = rows_with(&with, size, word, warning);
        assert!(
            under.len() >= 2,
            "{mono}: wavy, on two pixel rows at least: {under:?}"
        );
        assert!(
            rows_with(&with, size, band(1, x(2), x(7)), warning).is_empty(),
            "{mono}"
        );
        let whole = rows_with(&with, size, band(9, x(4) + 1.0, x(60)), warning);
        assert!(!whole.is_empty(), "{mono}: whole line");
        assert!(rows_with(&with, size, band(9, x(0), x(4) - 1.0), warning).is_empty());
        let info = band(14, x(9) + 1.0, x(23) - 1.0);
        assert!(
            !rows_with(&with, size, info, INFO_BLUE).is_empty(),
            "{mono}: info"
        );
        assert!(
            rows_with(&bare, size, info, INFO_BLUE).is_empty(),
            "{mono}: bare"
        );
        assert!(
            rows_with(&bare, size, word, warning).is_empty(),
            "{mono}: bare"
        );
        let mid = |row: f32| row * h + h / 2.0;
        assert!(gutter_tinted(&with, size, mid(1.0), warning), "{mono}");
        assert!(gutter_tinted(&with, size, mid(14.0), INFO_BLUE), "{mono}");
        assert!(!gutter_tinted(&bare, size, mid(14.0), INFO_BLUE), "{mono}");
    }
}

#[test]
fn an_underline_runs_from_the_column_to_the_words_end_or_over_the_line() {
    assert_eq!(squiggle_chars("- name: install it\n", Some(8)), 8..15);
    assert_eq!(
        squiggle_chars("    msg: x\n", None),
        4..10,
        "past the indent"
    );
    assert_eq!(
        squiggle_chars("abc  \r\n", None),
        0..3,
        "trailing blanks left out"
    );
    assert_eq!(
        squiggle_chars("abc\n", Some(9)),
        3..4,
        "past the end: one cell"
    );
    assert_eq!(
        squiggle_chars("a b\n", Some(1)),
        1..2,
        "on a blank: one cell"
    );
    assert_eq!(squiggle_chars("\n", None), 0..1, "an empty line: one cell");
}

#[test]
fn the_wave_is_one_pixel_squares_rising_two_pixels_every_four() {
    let px = wave(10.2, 18.0, 30.0);
    assert_eq!(px.len(), 8);
    let ys: Vec<f32> = px.iter().map(|r| r.y).collect();
    assert_eq!(ys, [29.0, 28.0, 27.0, 28.0, 29.0, 28.0, 27.0, 28.0]);
    let one = |v: f32| (v - 1.0).abs() < f32::EPSILON;
    assert!(px.iter().all(|r| one(r.width) && one(r.height)));
    assert!((px[0].x - 10.0).abs() < f32::EPSILON, "whole pixels");
    assert!(wave(5.0, 4.0, 10.0).is_empty());
}

#[test]
fn the_pointer_on_underlined_text_finds_its_mark_and_points_the_tip_there() {
    use crate::views::repo::model::{LineMark, MarkRange};
    let m = crate::testing::editor_model("a.txt", "a\nlet value = 1;\nc\n");
    let marks = vec![LineMark {
        line: 1,
        severity: Severity::Warning,
        text: "golangci-lint unused: value".into(),
        ranges: vec![MarkRange {
            col: Some(4),
            severity: Severity::Warning,
        }],
    }];
    let ed = editor(&m).lint(&marks);
    let mut state = State::default();
    let metrics = ed.metrics(&mut state);
    ed.prepare(&mut state, Size::new(400.0, 120.0));
    let spans = ed.squiggles(&state, metrics, 1);
    assert_eq!(spans.len(), 1);
    let (x0, x1, _) = spans[0];
    assert!((x0 - metrics.x_of(4, 0)).abs() < 1e-3 && (x1 - metrics.x_of(9, 0)).abs() < 1e-3);
    let y = metrics.line_h * 1.5;
    let hit = ed.lint_under(&state, metrics, Point::new(x0 + 2.0, y));
    let (row, mark, anchor) = hit.expect("on the word");
    assert_eq!((row, mark.line), (1, 1));
    assert!((anchor.x - x0).abs() < 1e-3 && (anchor.width - (x1 - x0)).abs() < 1e-3);
    assert!(
        ed.lint_under(&state, metrics, Point::new(metrics.x_of(1, 0), y))
            .is_none(),
        "`let`"
    );
    assert!(
        ed.lint_under(&state, metrics, Point::new(x0 + 2.0, 2.5 * metrics.line_h))
            .is_none()
    );
    let tip = ed.lint_tip_for(&state, metrics, Some(Point::new(x0 + 2.0, y)), 400.0);
    assert_eq!(tip.map(|t| t.anchor), Some(anchor));
}

#[test]
fn a_wrapped_line_underlines_each_row_its_range_crosses() {
    use crate::views::repo::model::{LineMark, MarkRange};
    let text = format!("{}\n", "word ".repeat(30));
    let m = crate::testing::editor_model("a.txt", &text);
    let marks = vec![LineMark {
        line: 0,
        severity: Severity::Error,
        text: "e".into(),
        ranges: vec![MarkRange {
            col: None,
            severity: Severity::Error,
        }],
    }];
    let ed = editor(&m).lint(&marks).wrap(true, 0);
    let mut state = State::default();
    let metrics = ed.metrics(&mut state);
    ed.prepare(&mut state, Size::new(300.0, 200.0));
    let rows = state.rows.iter().take_while(|r| r.line == 0).count();
    assert!(rows > 1, "the line wraps");
    for row in 0..rows {
        assert_eq!(ed.squiggles(&state, metrics, row).len(), 1, "row {row}");
    }
}

#[test]
fn a_right_press_asks_for_the_menu_where_it_landed_and_takes_keys() {
    let m = model();
    let right = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right));
    let mut ui = sim(editor(&m));
    ui.point_at(gutter(1.0));
    ui.simulate([right.clone()]);
    ui.typewrite("x");
    let got = inputs(ui);
    assert_eq!(got.first(), Some(&Input::Menu(gutter(1.0))));
    assert!(got.contains(&Input::Command(Command::Type("x".into()))));
    let mut off = sim(editor(&m).active(false));
    off.point_at(gutter(1.0));
    off.simulate([right]);
    assert!(inputs(off).is_empty(), "an inactive editor has no menu");
}

fn key_of(chord: &crate::keymap::Chord) -> keyboard::Key {
    use crate::keymap::Key as K;
    use keyboard::key::Named;
    match chord.key {
        K::Char(' ') => keyboard::Key::Named(Named::Space),
        K::Char(c) => keyboard::Key::Character(c.to_string().into()),
        K::Escape => keyboard::Key::Named(Named::Escape),
        K::Enter => keyboard::Key::Named(Named::Enter),
        K::Up => keyboard::Key::Named(Named::ArrowUp),
        K::Down => keyboard::Key::Named(Named::ArrowDown),
        K::Left => keyboard::Key::Named(Named::ArrowLeft),
        K::Right => keyboard::Key::Named(Named::ArrowRight),
        K::F(12) => keyboard::Key::Named(Named::F12),
        K::F(_) => keyboard::Key::Unidentified,
        K::Delete => keyboard::Key::Named(Named::Delete),
    }
}

fn modifiers_of(chord: &crate::keymap::Chord) -> Modifiers {
    let mut m = Modifiers::empty();
    m.set(Modifiers::COMMAND, chord.ctrl);
    m.set(Modifiers::SHIFT, chord.shift);
    m.set(Modifiers::ALT, chord.alt);
    m
}

#[test]
fn no_app_chord_is_also_taken_by_the_focused_editor_unless_it_is_listed() {
    let unid = Physical::Unidentified(NativeCode::Unidentified);
    let mut chords: Vec<crate::keymap::Chord> = crate::keymap::bindings()
        .into_iter()
        .filter_map(|(_, c)| c)
        .collect();
    // The quick overlay's chord lives with the app, outside the table.
    chords.push(crate::keymap::Chord::ctrl_shift(crate::keymap::Key::Char(
        ' ',
    )));
    chords.push(crate::keymap::Chord::ctrl(crate::keymap::Key::Char('`')));
    for chord in chords {
        let got = key_action(&key_of(&chord), unid, modifiers_of(&chord), None, 10);
        assert!(
            got.is_none() || crate::keymap::editor_takes(&chord),
            "{} is the app's and the editor's ({got:?})",
            chord.label()
        );
    }
}

#[test]
fn plain_enter_and_space_type_and_modified_ones_are_left_to_the_app() {
    use keyboard::key::Named;
    let unid = Physical::Unidentified(NativeCode::Unidentified);
    let act = |named, m| key_action(&keyboard::Key::Named(named), unid, m, None, 10);
    assert!(act(Named::Enter, Modifiers::empty()).is_some());
    assert!(act(Named::Enter, Modifiers::SHIFT).is_some());
    assert!(act(Named::Space, Modifiers::empty()).is_some());
    assert!(act(Named::Space, Modifiers::SHIFT).is_some());
    for m in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
        assert_eq!(act(Named::Enter, m), None, "{m:?}");
        assert_eq!(act(Named::Space, m), None, "{m:?}");
    }
    let g = keyboard::Key::Character("g".into());
    let alt = Modifiers::COMMAND | Modifiers::ALT;
    assert_eq!(
        key_action(&g, unid, alt, None, 10),
        None,
        "Branches, not GoTo"
    );
    assert!(key_action(&g, unid, Modifiers::COMMAND, None, 10).is_some());
}

#[test]
fn shift_insert_pastes_like_ctrl_v_and_bare_insert_does_nothing() {
    use iced::keyboard::key::Named;
    let insert = keyboard::Key::Named(Named::Insert);
    let unid = Physical::Unidentified(NativeCode::Unidentified);
    let paste = key_action(&insert, unid, Modifiers::SHIFT, None, 7);
    assert_eq!(paste, Some(KeyAction::Paste));
    assert_eq!(key_action(&insert, unid, Modifiers::empty(), None, 7), None);
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    assert_eq!(key_action(&insert, unid, ctrl_shift, None, 7), None);
}
