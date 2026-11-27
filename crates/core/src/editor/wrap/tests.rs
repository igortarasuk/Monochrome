use super::*;
use crate::editor::document::Motion;
use crate::editor::{Command, EditorModel};
use crate::syntax::{FoldKind, FoldRange};

fn spans(text: &str, cols: usize) -> Vec<(usize, usize, usize, usize)> {
    line_rows(&Rope::from_str(text), 0, Wrap::Cols(cols))
        .iter()
        .map(|r| (r.start, r.end, r.start_col, r.indent))
        .collect()
}

#[test]
fn a_line_breaks_at_the_last_blank_before_the_edge() {
    assert_eq!(spans("aaa bbb ccc\n", 8), vec![(0, 8, 0, 0), (8, 11, 8, 0)]);
    assert_eq!(spans("aa bb cc dd", 5), vec![(0, 6, 0, 0), (6, 11, 6, 0)]);
}

#[test]
fn a_line_exactly_as_wide_as_the_area_is_one_row() {
    assert_eq!(spans("abcdefgh\n", 8), vec![(0, 8, 0, 0)]);
    let rows = line_rows(&Rope::from_str("abcdefgh"), 0, Wrap::Cols(8));
    assert!(rows[0].last && rows[0].holds(8), "the end stays on it");
}

#[test]
fn an_empty_line_is_one_empty_row() {
    assert_eq!(spans("\n", 8), vec![(0, 0, 0, 0)]);
    assert_eq!(spans("", 8), vec![(0, 0, 0, 0)]);
}

#[test]
fn a_word_wider_than_the_area_breaks_at_the_edge() {
    assert_eq!(
        spans("abcdefghij", 4),
        vec![(0, 4, 0, 0), (4, 8, 4, 0), (8, 10, 8, 0)]
    );
    assert_eq!(
        spans("ab cdefghij", 4),
        vec![(0, 3, 0, 0), (3, 7, 3, 0), (7, 11, 7, 0)]
    );
    assert_eq!(spans("中文", 1), vec![(0, 1, 0, 0), (1, 2, 2, 0)]);
}

#[test]
fn continuation_rows_start_at_the_lines_own_indent() {
    assert_eq!(
        spans("    aaa bbb ccc", 10),
        vec![(0, 8, 0, 0), (8, 12, 8, 4), (12, 15, 12, 4)]
    );
    let rows = line_rows(&Rope::from_str("    aaa bbb ccc"), 0, Wrap::Cols(10));
    assert_eq!(rows[1].left(), 4, "column 8 drawn at area column 4");
    assert_eq!(spans("      ab cd", 10), vec![(0, 9, 0, 0), (9, 11, 9, 0)]);
}

#[test]
fn tabs_take_their_display_width_of_four() {
    assert_eq!(
        spans("\taa bb cc", 8),
        vec![(0, 4, 0, 0), (4, 7, 7, 4), (7, 9, 10, 4)]
    );
    assert_eq!(spans("a\tb c", 6), vec![(0, 4, 0, 0), (4, 5, 6, 0)]);
}

#[test]
fn blanks_past_the_edge_hang_on_the_row() {
    assert_eq!(spans("abcd   ef", 4), vec![(0, 7, 0, 0), (7, 9, 7, 0)]);
}

#[test]
fn without_wrap_a_line_is_one_row_without_its_newline() {
    let rows = line_rows(&Rope::from_str("abc\nd"), 0, Wrap::None);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].start, rows[0].end, rows[0].last), (0, 3, true));
}

#[test]
fn a_cursor_at_a_break_shows_on_the_next_row() {
    let r = Rope::from_str("aaa bbb ccc");
    let w = Wrap::Cols(8);
    assert_eq!(row_of(&r, 0, 7, w).sub, 0);
    assert_eq!(row_of(&r, 0, 8, w).sub, 1, "the break");
    assert_eq!(row_of(&r, 0, 11, w).sub, 1, "the end");
    assert_eq!(row_of(&r, 0, 99, w).sub, 1, "past the end: the last");
    let rows = line_rows(&r, 0, w);
    assert_eq!(rows[0].cursor_end(), 7);
    assert_eq!(rows[1].cursor_end(), 11);
}

const TEXT: &str = "top\naa bb cc\nhead {\nbody\n}\nxx yy\n";

fn sample() -> (Rope, Folds) {
    let mut f = Folds::default();
    let range = FoldRange {
        start_line: 2,
        end_line: 4,
        kind: FoldKind::Block,
    };
    f.set_ranges(vec![range], &[]);
    (Rope::from_str(TEXT), f)
}

fn at(rows: &[Row]) -> Vec<(usize, usize)> {
    rows.iter().map(|r| (r.line, r.sub)).collect()
}

const W: Wrap = Wrap::Cols(3);

#[test]
fn rows_from_a_top_row_skip_its_line_rows_above_and_folded_bodies() {
    let (r, mut f) = sample();
    let all = rows_from(&r, &f, (0, 0), 20, W);
    let want = [(0, 0), (1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (3, 0)];
    assert_eq!(at(&all)[..7], want);
    assert_eq!(
        at(&rows_from(&r, &f, (1, 1), 3, W)),
        [(1, 1), (1, 2), (2, 0)]
    );
    assert_eq!(at(&rows_from(&r, &f, (1, 9), 1, W)), [(1, 2)], "clamped");
    f.fold(3);
    let folded = rows_from(&r, &f, (1, 2), 4, W);
    assert_eq!(at(&folded), [(1, 2), (2, 0), (2, 1), (5, 0)]);
    assert_eq!(
        at(&rows_from(&r, &f, (3, 5), 1, W)),
        [(2, 0)],
        "a hidden top"
    );
}

#[test]
fn steps_walk_rows_and_stop_at_the_ends() {
    let (r, mut f) = sample();
    assert_eq!(step(&r, &f, (0, 0), 2, W), (1, 1));
    assert_eq!(step(&r, &f, (1, 1), -2, W), (0, 0));
    assert_eq!(step(&r, &f, (1, 0), -5, W), (0, 0), "the top");
    assert_eq!(step(&r, &f, (2, 1), -1, W), (2, 0));
    assert_eq!(step(&r, &f, (2, 0), -1, W), (1, 2), "the line above's last");
    let end = step(&r, &f, (0, 0), 99, W);
    assert_eq!(end, (6, 0), "the empty last line");
    f.fold(3);
    assert_eq!(step(&r, &f, (2, 1), 1, W), (5, 0), "over the body");
    assert_eq!(step(&r, &f, (5, 0), -1, W), (2, 1));
}

#[test]
fn rows_between_counts_rows_and_stops_at_the_cap() {
    let (r, mut f) = sample();
    assert_eq!(rows_between(&r, &f, (0, 0), (1, 2), W, 99), 3);
    assert_eq!(rows_between(&r, &f, (1, 1), (1, 2), W, 99), 1);
    assert_eq!(rows_between(&r, &f, (1, 2), (1, 1), W, 99), 0, "backwards");
    assert_eq!(rows_between(&r, &f, (0, 0), (5, 0), W, 99), 9);
    assert_eq!(rows_between(&r, &f, (0, 0), (5, 0), W, 2), 4, "stops early");
    f.fold(3);
    assert_eq!(rows_between(&r, &f, (0, 0), (5, 0), W, 99), 6);
    assert_eq!(rows_between(&r, &f, (0, 0), (3, 0), W, 99), 6, "hidden");
}

fn model(text: &str) -> EditorModel {
    EditorModel::from_bytes(text.as_bytes(), "a.txt").unwrap()
}

fn head(m: &EditorModel) -> usize {
    m.doc().selection().head
}

fn mv(m: &mut EditorModel, motion: Motion, w: Wrap) {
    m.command_in(Command::Move(motion, false), w);
}

#[test]
fn up_and_down_move_by_rows_keeping_the_column() {
    let mut m = model("aaaa bbbb cc\ndddddd\n");
    let w = Wrap::Cols(6);
    m.go_to(0, 2);
    mv(&mut m, Motion::Down, w);
    assert_eq!(head(&m), 7, "row 1, column 2");
    mv(&mut m, Motion::Down, w);
    assert_eq!(head(&m), 12, "row 2 is short: its end");
    mv(&mut m, Motion::Down, w);
    assert_eq!(head(&m), 15, "the goal column comes back");
    mv(&mut m, Motion::Up, w);
    mv(&mut m, Motion::Up, w);
    assert_eq!(head(&m), 7);
    mv(&mut m, Motion::PageUp(5), w);
    assert_eq!(head(&m), 2, "the top row");
    mv(&mut m, Motion::Up, w);
    assert_eq!(head(&m), 0, "then the start");
    mv(&mut m, Motion::PageDown(2), w);
    assert_eq!(m.cursor_row(w).sub, 2);
    m.go_to(0, 2);
    mv(&mut m, Motion::Down, Wrap::None);
    assert_eq!(m.doc().line_col(head(&m)), (1, 2));
}

#[test]
fn home_and_end_go_to_the_rows_ends_then_the_lines() {
    let mut m = model("  aaaa bbbb cc\n");
    let w = Wrap::Cols(8);
    m.go_to(0, 9);
    mv(&mut m, Motion::Home, w);
    assert_eq!(head(&m), 7, "the row's start");
    mv(&mut m, Motion::Home, w);
    assert_eq!(head(&m), 2, "then the line's first char");
    mv(&mut m, Motion::End, w);
    assert_eq!(head(&m), 6, "the first row's last char");
    mv(&mut m, Motion::End, w);
    assert_eq!(head(&m), 14, "then the line's end");
    mv(&mut m, Motion::End, w);
    assert_eq!(head(&m), 14, "the last row ends there too");
}

#[test]
fn row_moves_report_no_edit_and_the_model_forwards_the_walks() {
    let mut m = model("aaaa bbbb\n");
    assert!(!m.command_in(Command::Move(Motion::Down, false), Wrap::Cols(5)));
    assert_eq!(head(&m), 5);
    assert!(
        m.command_in(Command::Type("x".into()), Wrap::Cols(5)),
        "edits pass"
    );
    assert_eq!(m.rows((0, 0), 9, Wrap::Cols(5)).len(), 3);
    let row = m.row_of(0, 6, Wrap::Cols(5));
    assert_eq!((row.sub, row.start), (1, 5));
    assert_eq!(m.step_wrapped((0, 0), 1, Wrap::Cols(5)), (0, 1));
    assert_eq!(m.rows_between_wrapped((0, 0), (1, 0), Wrap::Cols(5), 9), 2);
}

#[test]
fn a_cache_breaks_each_line_once_per_version_and_width() {
    let (r, f) = sample();
    let mut cache = RowCache::default();
    let first = cache.rows_from(&r, &f, (1, 1), (0, 0), 20, W);
    let broken = cache.misses();
    assert_eq!(broken, 7, "every line once");
    assert_eq!(cache.rows_from(&r, &f, (1, 1), (1, 1), 20, W), first[2..]);
    assert_eq!(cache.misses(), broken, "a second frame reuses them");
    cache.rows_from(&r, &f, (1, 2), (0, 0), 20, W);
    assert_eq!(cache.misses(), 2 * broken, "a new version breaks again");
    let wide = cache.rows_from(&r, &f, (1, 2), (0, 0), 20, Wrap::Cols(80));
    assert_eq!(cache.misses(), 3 * broken, "so does a new width");
    assert_eq!(wide, rows_from(&r, &f, (0, 0), 20, Wrap::Cols(80)));
}

#[test]
fn the_model_keeps_broken_lines_in_the_callers_cache() {
    let mut m = model("aaaa bbbb\ncc\n");
    let mut cache = RowCache::default();
    let w = Wrap::Cols(5);
    let rows = m.rows_cached(&mut cache, (0, 0), 9, w);
    assert_eq!(rows, m.rows((0, 0), 9, w));
    let misses = cache.misses();
    m.rows_cached(&mut cache, (0, 0), 9, w);
    assert_eq!(cache.misses(), misses);
    m.command(Command::Type("x".into()));
    m.rows_cached(&mut cache, (0, 0), 9, w);
    assert!(cache.misses() > misses, "an edit is a new version");
}

#[test]
fn a_cache_tells_two_models_at_the_same_version_apart() {
    let w = Wrap::Cols(5);
    let a = model("aaaa bbbb\n");
    let b = model("cc dd ee ff gg\n");
    assert_eq!(a.version(), b.version(), "both untouched");
    let mut cache = RowCache::default();
    assert_eq!(
        a.rows_cached(&mut cache, (0, 0), 9, w),
        a.rows((0, 0), 9, w)
    );
    assert_eq!(
        b.rows_cached(&mut cache, (0, 0), 9, w),
        b.rows((0, 0), 9, w)
    );
}

#[test]
fn a_cached_step_walks_like_the_plain_one_and_reuses_lines() {
    let (r, f) = sample();
    let mut cache = RowCache::default();
    for (at, d) in [((0, 0), 2), ((2, 0), -1), ((0, 0), 99), ((1, 2), -9)] {
        assert_eq!(cache.step(&r, &f, (1, 1), at, d, W), step(&r, &f, at, d, W));
    }
    let broken = cache.misses();
    cache.step(&r, &f, (1, 1), (0, 0), 99, W);
    assert_eq!(cache.misses(), broken, "nothing broken again");
    let m = model("aaaa bbbb\n");
    let mut c = RowCache::default();
    let w = Wrap::Cols(5);
    assert_eq!(
        m.step_cached(&mut c, (0, 0), 1, w),
        m.step_wrapped((0, 0), 1, w)
    );
}

#[test]
fn down_on_a_fold_that_runs_to_the_end_keeps_it_folded() {
    let mut m = EditorModel::from_bytes(b"fn a() {\n    x;\n}", "a.rs").unwrap();
    assert!(m.fold(0));
    m.go_to(0, 0);
    mv(&mut m, Motion::Down, Wrap::Cols(40));
    assert_eq!(head(&m), 8, "the header's end");
    assert!(m.folded_at(0).is_some(), "the body stays hidden");
}
