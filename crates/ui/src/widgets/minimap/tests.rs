use iced::{Element, Event, Length};
use iced_test::Simulator;

use super::*;
use crate::widgets::editor::line_height;

const SIZE: Size = Size::new(WIDTH, 300.0);

fn bars(n: usize) -> Vec<Vec<Bar>> {
    let bar = Bar {
        col: 0,
        len: 4,
        class: Some(0),
    };
    vec![vec![bar]; n]
}

fn sim<'a>(map: Minimap<'a, usize>) -> Simulator<'a, usize> {
    let el: Element<'a, usize> = canvas::Canvas::new(map)
        .width(WIDTH)
        .height(Length::Fill)
        .into();
    Simulator::with_size(crate::testing::settings(), SIZE, el)
}

const HUNKS: [Hunk; 1] = [Hunk {
    kind: HunkKind::Added,
    lines: 3..5,
}];

fn feed(rows: &[Vec<Bar>], version: u64, marks: (u64, u64, u64)) -> Feed<'_> {
    Feed {
        rows,
        version,
        hunks: &HUNKS,
        committed: &[],
        lint: &[],
        marks,
        committed_key: 0,
    }
}

fn map(rows: &[Vec<Bar>], top: usize) -> Minimap<'_, usize> {
    let f = feed(rows, 1, (1, 1, 0));
    Minimap::new(Look::DEFAULT, f, (rows.len(), top, 14), |t| t)
}

#[test]
fn a_short_file_maps_one_to_one_and_a_long_one_slides() {
    assert_eq!(first_line(50, 30, 300.0), 0, "fits: no slide");
    assert_eq!(first_line(1000, 0, 300.0), 0);
    assert_eq!(first_line(1000, 999, 300.0), 900, "the end shows the end");
    assert!((offset(1000, 999, 300.0) - 900.0).abs() < 0.01);
    let mid = first_line(1000, 500, 300.0);
    assert!(mid > 0 && mid < 900, "{mid}");
    assert_eq!(first_line(1, 0, 300.0), 0);
}

#[test]
fn the_viewport_lies_inside_the_map_at_both_font_sizes() {
    for ui in [13.0, 16.0] {
        let look = Look {
            ui,
            ..Look::DEFAULT
        };
        let line_h = line_height(look.mono);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small whole count"
        )]
        let visible = (SIZE.height / line_h).floor() as usize;
        let mut last = -1.0;
        for top in [0, 10, 500, 999] {
            let v = viewport(1000, top, visible, SIZE);
            assert!(
                v.y >= 0.0 && v.y + v.height <= SIZE.height + 0.01,
                "{ui} px, line {top}: {v:?}"
            );
            assert!((v.width - WIDTH).abs() < f32::EPSILON);
            assert!(v.height > 0.0, "{ui} px: a visible viewport");
            assert!(v.y >= last, "{ui} px: it moves down");
            last = v.y;
        }
    }
}

#[test]
fn a_grab_point_maps_back_to_its_top_line() {
    for total in [40, 1000] {
        for top in [0, 7, total / 2, total - 1] {
            let v = viewport(total, top, 10, SIZE);
            let back = top_for(total, SIZE.height, (v.y + 2.0, 2.0));
            assert!(back.abs_diff(top) <= 1, "{total} lines, {top}: {back}");
        }
        assert_eq!(top_for(total, SIZE.height, (-50.0, 0.0)), 0);
        assert_eq!(top_for(total, SIZE.height, (9e9, 0.0)), total - 1);
    }
    assert_eq!(top_for(0, SIZE.height, (10.0, 0.0)), 0);
}

#[test]
fn a_press_jumps_a_drag_scrolls_and_a_release_ends_it() {
    let rows = bars(1000);
    let mut ui = sim(map(&rows, 0));
    ui.point_at(Point::new(50.0, 200.0));
    ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Left,
    ))]);
    let moved = Point::new(50.0, 250.0);
    ui.point_at(moved);
    ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: moved })]);
    ui.simulate([Event::Mouse(mouse::Event::ButtonReleased(
        mouse::Button::Left,
    ))]);
    let after = Point::new(50.0, 290.0);
    ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: after })]);
    let tops: Vec<usize> = ui.into_messages().collect();
    assert_eq!(tops.len(), 2, "press and drag, nothing after: {tops:?}");
    assert!(tops[0] > 0 && tops[1] > tops[0], "{tops:?}");
}

#[test]
fn the_map_draws_rows_marks_and_the_viewport() {
    let rows = bars(1000);
    let mut ui = sim(map(&rows, 400));
    assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
    let empty: Vec<Vec<Bar>> = Vec::new();
    let mut none = sim(map(&empty, 0));
    assert!(none.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
}

#[test]
fn the_cache_key_follows_versions_scroll_and_theme_never_contents() {
    let rows = bars(10);
    let key = |f: Feed<'_>, top, look| Minimap::new(look, f, (10, top, 4), |t: usize| t).key(SIZE);
    let base = key(feed(&rows, 1, (1, 1, 0)), 0, Look::DEFAULT);
    assert_eq!(base, key(feed(&rows, 1, (1, 1, 0)), 0, Look::DEFAULT));
    assert_ne!(
        base,
        key(feed(&rows, 1, (1, 1, 0)), 1, Look::DEFAULT),
        "a scroll"
    );
    assert_ne!(
        base,
        key(feed(&rows, 2, (1, 1, 0)), 0, Look::DEFAULT),
        "bars"
    );
    assert_ne!(
        base,
        key(feed(&rows, 1, (2, 1, 0)), 0, Look::DEFAULT),
        "hunks"
    );
    assert_ne!(
        base,
        key(feed(&rows, 1, (1, 1, 7)), 0, Look::DEFAULT),
        "lint"
    );
    let black = Look {
        theme: mono_core::settings::Theme::Black,
        ..Look::DEFAULT
    };
    assert_ne!(base, key(feed(&rows, 1, (1, 1, 0)), 0, black), "the theme");
    let other = Feed {
        hunks: &[],
        ..feed(&rows, 1, (1, 1, 0))
    };
    assert_eq!(base, key(other, 0, Look::DEFAULT), "contents are not read");
}

#[test]
fn hunks_and_lint_become_ranges_by_start() {
    use mono_core::diagnostics::Severity;
    let hunk = |lines: Range<usize>, kind| Hunk { lines, kind };
    let hunks = [
        hunk(2..40, HunkKind::Added),
        hunk(60..61, HunkKind::Modified),
        hunk(90..90, HunkKind::Deleted),
    ];
    let lint = [LineMark {
        line: 0,
        severity: Severity::Error,
        text: "e".into(),
        ranges: Vec::new(),
    }];
    assert_eq!(
        mark_ranges(&hunks, &lint),
        [
            (0..1, theme::REMOVED),
            (2..40, theme::ADDED),
            (60..61, theme::MODIFIED),
            (90..91, theme::REMOVED)
        ]
    );
}
