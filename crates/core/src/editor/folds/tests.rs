use super::*;
use crate::editor::document::input_edit;
use crate::syntax::FoldKind;
use ropey::Rope;

fn r(start_line: usize, end_line: usize) -> FoldRange {
    FoldRange {
        start_line,
        end_line,
        kind: FoldKind::Block,
    }
}

fn sample() -> Folds {
    let mut f = Folds::default();
    f.set_ranges(vec![r(1, 4), r(2, 3), r(6, 8)], &[]);
    f
}

fn folded(f: &Folds) -> Vec<usize> {
    f.folded.iter().copied().collect()
}

#[test]
fn fold_takes_the_innermost_unfolded_range_holding_the_line() {
    let mut f = sample();
    assert_eq!(f.fold(3), Some(2), "inner first");
    assert_eq!(f.fold(3), Some(1), "then the outer one");
    assert_eq!(f.fold(3), None, "nothing left around line 3");
    assert_eq!(f.fold(6), Some(6), "a header folds its own range");
    assert_eq!(f.fold(0), None, "no range holds line 0");
    assert_eq!(f.fold(5), None);
    assert_eq!(folded(&f), vec![1, 2, 6]);
}

#[test]
fn unfold_opens_the_header_and_every_fold_hiding_the_line() {
    let mut f = sample();
    f.fold_all();
    assert!(f.unfold(3), "line 3 is hidden by 1 and 2");
    assert_eq!(folded(&f), vec![6]);
    assert!(f.unfold(6));
    assert!(!f.unfold(6), "nothing left to unfold");
    assert!(!f.any());
}

#[test]
fn fold_all_and_unfold_all_report_a_change() {
    let mut f = sample();
    assert!(f.fold_all());
    assert!(!f.fold_all());
    assert_eq!(folded(&f), vec![1, 2, 6]);
    assert!(f.unfold_all());
    assert!(!f.unfold_all());
}

#[test]
fn reveal_unfolds_only_the_folds_hiding_the_line() {
    let mut f = sample();
    f.fold_all();
    assert!(!f.reveal(1), "a header is not hidden");
    assert!(f.reveal(7));
    assert_eq!(folded(&f), vec![1, 2]);
    assert!(f.reveal(4), "the last line of a range is hidden");
    assert_eq!(folded(&f), vec![2], "the inner fold does not hide line 4");
}

#[test]
fn hidden_lines_merge_nested_and_touching_folds() {
    let mut f = sample();
    assert!(f.hidden().is_empty());
    f.fold(2);
    assert_eq!(f.hidden(), vec![3..4]);
    f.fold(1);
    assert_eq!(f.hidden(), vec![2..5], "the outer fold covers the inner");
    f.fold(6);
    assert_eq!(f.hidden(), vec![2..5, 7..9]);
    let mut t = Folds::default();
    t.set_ranges(vec![r(0, 2), r(3, 5)], &[]);
    t.fold_all();
    assert_eq!(t.hidden(), vec![1..3, 4..6], "a visible header splits them");
    assert_eq!(f.folded_at(1), Some(r(1, 4)));
    assert_eq!(f.folded_at(0), None);
}

#[test]
fn visible_rows_skip_folded_bodies() {
    let mut f = sample();
    assert_eq!(f.visible_rows(0, 4, 10), vec![0, 1, 2, 3]);
    f.fold(1);
    f.fold(6);
    assert_eq!(f.visible_rows(0, 10, 10), vec![0, 1, 5, 6, 9]);
    assert_eq!(
        f.visible_rows(3, 2, 10),
        vec![1, 5],
        "a hidden top shows its header"
    );
    assert_eq!(f.visible_rows(9, 5, 10), vec![9]);
    assert_eq!(
        f.visible_rows(50, 2, 10),
        vec![9],
        "a top past the end clamps"
    );
    assert!(f.visible_rows(0, 3, 0).is_empty());
    assert_eq!(f.visible_line(8), 6);
    assert_eq!(f.visible_line(5), 5);
}

#[test]
fn steps_and_row_counts_follow_the_visible_rows() {
    let mut f = sample();
    f.fold(1);
    f.fold(6);
    let total = 10;
    assert_eq!(f.step(0, 2, total), 5);
    assert_eq!(f.step(5, 2, total), 9);
    assert_eq!(f.step(5, 9, total), 9, "clamped to the last line");
    assert_eq!(f.step(9, -1, total), 6);
    assert_eq!(f.step(6, -2, total), 1);
    assert_eq!(f.step(1, -5, total), 0);
    assert_eq!(
        f.step(3, 0, total),
        1,
        "a hidden line steps from its header"
    );
    assert_eq!(f.rows_between(0, 10), 5);
    assert_eq!(f.rows_between(1, 6), 2);
    assert_eq!(f.rows_between(6, 1), 0);
    let mut g = Folds::default();
    g.set_ranges(vec![r(7, 9)], &[]);
    g.fold(7);
    assert_eq!(g.step(5, 3, 10), 7, "a fold at the end ends the steps");
}

fn edit(text: &mut Rope, from: usize, to: usize, with: &str) -> InputEdit {
    let e = input_edit(text, from, to, with);
    text.remove(from..to);
    text.insert(from, with);
    e
}

#[test]
fn folds_move_with_edits_above_and_stay_with_edits_below() {
    let mut text = Rope::from_str("a\nb {\nc\nd\n}\ne\n");
    let mut f = Folds::default();
    f.set_ranges(vec![r(1, 4)], &[]);
    f.fold(1);
    let e = edit(&mut text, 0, 0, "x\ny\n");
    f.shift(&[e], true);
    assert_eq!(folded(&f), vec![3], "two lines above: the fold moves down");
    assert_eq!(f.ranges(), &[r(3, 6)]);
    let at = text.line_to_char(8);
    let e = edit(&mut text, at, at, "z\n");
    f.shift(&[e], true);
    assert_eq!(folded(&f), vec![3], "below: nothing moves");
    let header = text.line_to_char(3);
    let e = edit(&mut text, header, header + 1, "bb");
    f.shift(&[e], true);
    assert_eq!(folded(&f), vec![3], "an edit on the header line keeps it");
    let e = edit(&mut text, header, header, "\n");
    f.shift(&[e], true);
    assert_eq!(folded(&f), vec![4], "a newline before the header moves it");
}

#[test]
fn a_joined_header_moves_up_and_keeps_its_line_when_its_end_goes() {
    let mut text = Rope::from_str("a\nb {\nc\nd\n}\n");
    let mut f = Folds::default();
    f.set_ranges(vec![r(1, 4)], &[]);
    f.fold(1);
    let e = edit(&mut text, 1, 2, "");
    f.shift(&[e], true);
    assert_eq!(folded(&f), vec![0], "the header text is on line 0 now");
    assert_eq!(f.ranges(), &[r(0, 3)]);
    let end = text.line_to_char(1) - 1;
    let e = edit(&mut text, end, end + 1, "");
    f.shift(&[e], true);
    assert_eq!(folded(&f), vec![0], "a header sits at its line's start");
    assert_eq!(f.ranges(), &[r(0, 2)]);
    let mut g = Folds::default();
    g.set_ranges(vec![r(0, 3), r(5, 6)], &[]);
    let mut t = Rope::from_str("a\nb\nc\nd\ne\nf\ng\n");
    let from = t.line_to_char(2);
    let to = t.line_to_char(4);
    let e = edit(&mut t, from, to, "");
    g.shift(&[e], true);
    assert_eq!(
        g.ranges(),
        &[r(0, 2), r(3, 4)],
        "an end inside the edit clamps"
    );
}

#[test]
fn new_ranges_replay_later_edits_and_drop_orphan_folds() {
    let mut text = Rope::from_str("f {\n  a\n}\ng {\n  b\n}\n");
    let mut f = Folds::default();
    f.set_ranges(vec![r(0, 2), r(3, 5)], &[]);
    f.fold(3);
    let e = edit(&mut text, 0, 0, "// x\n");
    f.shift(&[e], true);
    assert_eq!(folded(&f), vec![4]);
    f.set_ranges(vec![r(0, 2), r(3, 5)], &[e]);
    assert_eq!(f.ranges(), &[r(1, 3), r(4, 6)]);
    assert_eq!(folded(&f), vec![4], "the fold kept its range");
    f.set_ranges(vec![r(1, 3)], &[]);
    assert!(folded(&f).is_empty(), "its range disappeared: dropped");
}

#[test]
fn headers_read_at_their_start_and_ends_at_their_end() {
    let text = Rope::from_str("ab\ncd\n");
    let enter_at_end = input_edit(&text, 2, 2, "\n");
    let map =
        |rows: &[usize], e: &InputEdit, a| map_rows(rows, std::slice::from_ref(e), a).unwrap().0;
    assert_eq!(
        map(&[0], &enter_at_end, Anchor::Start),
        vec![Some(0)],
        "the fold stays"
    );
    assert_eq!(
        map(&[0], &enter_at_end, Anchor::End),
        vec![Some(1)],
        "its end moves"
    );
    let join = input_edit(&text, 2, 3, "");
    assert_eq!(map(&[1], &join, Anchor::Start), vec![Some(0)]);
    let typed_over = input_edit(&text, 3, 4, "xy");
    assert_eq!(
        map(&[1], &typed_over, Anchor::Start),
        vec![Some(1)],
        "its own line"
    );
    let lines_gone = input_edit(&text, 0, 6, "");
    assert_eq!(map(&[1], &lines_gone, Anchor::Start), vec![None]);
    assert_eq!(map(&[1], &lines_gone, Anchor::End), vec![Some(0)]);
}

fn ascending(n: usize) -> (Vec<InputEdit>, Vec<InputEdit>) {
    let mut text = Rope::from_str(&"x\n".repeat(2 * n + 1));
    let mut up = Vec::new();
    for k in 0..n {
        let at = text.line_to_char(3 * k);
        up.push(edit(&mut text, at, at, "y\n"));
    }
    let mut down = Vec::new();
    for k in (0..n).rev() {
        let at = text.line_to_char(3 * k);
        down.push(edit(&mut text, at, at + 2, ""));
    }
    (up, down)
}

#[test]
fn a_batch_maps_in_linear_steps() {
    let n = 5_000;
    let (up, down) = ascending(n);
    let rows: Vec<usize> = (0..2 * n).step_by(2).collect();
    let (mapped, steps) = map_rows(&rows, &up, Anchor::Start).unwrap();
    assert!(steps <= up.len() + rows.len(), "{steps} steps");
    assert_eq!(mapped[0], Some(1));
    assert_eq!(mapped[10], Some(31));
    let now: Vec<usize> = mapped.into_iter().flatten().collect();
    let (back, steps) = map_rows(&now, &down, Anchor::Start).unwrap();
    assert!(steps <= down.len() + now.len());
    assert_eq!(back.into_iter().flatten().collect::<Vec<_>>(), rows, "undo");
    let mixed = [up[0], up[2], up[1]];
    assert_eq!(map_rows(&rows, &mixed, Anchor::Start), None, "out of order");
}

#[test]
fn a_large_batch_moves_headers_only_and_they_wait_for_the_parse() {
    let (up, _) = ascending(3);
    let mut f = Folds::default();
    f.set_ranges(vec![r(0, 1), r(4, 5)], &[]);
    f.fold_all();
    f.shift(&up, false);
    assert!(f.ranges().is_empty(), "the ranges wait for the next parse");
    assert_eq!(folded(&f), vec![1, 7]);
    let one = up[0];
    f.shift(&[one], true);
    assert_eq!(folded(&f), vec![2, 8], "kept while waiting");
    f.set_ranges(vec![r(2, 3)], &[]);
    assert_eq!(folded(&f), vec![2], "the parse drops what has no range");
}

#[test]
fn a_header_whose_range_was_removed_goes() {
    let mut text = Rope::from_str("a {\n  b\n}\nc\n");
    let mut f = Folds::default();
    f.set_ranges(vec![r(0, 2)], &[]);
    f.fold(0);
    let to = text.line_to_char(3);
    let e = edit(&mut text, 2, to, "");
    f.shift(&[e], true);
    assert!(f.ranges().is_empty());
    assert!(folded(&f).is_empty());
}

#[test]
fn typing_inside_a_line_moves_nothing_and_costs_nothing() {
    let text = Rope::from_str("a {\n  b\n}\n");
    let mut f = Folds::default();
    f.set_ranges(vec![r(0, 2)], &[]);
    f.fold(0);
    let typed = input_edit(&text, 1, 1, "xy");
    assert_eq!(f.shift(&[typed], true), 0);
    assert_eq!(f.ranges(), &[r(0, 2)]);
    assert_eq!(folded(&f), vec![0]);
}

#[test]
fn edits_out_of_order_are_taken_one_at_a_time() {
    let text = Rope::from_str("f {\n  a\n}\ng {\n  b\n}\nh\ni\n");
    let mut f = Folds::default();
    f.set_ranges(vec![r(0, 2), r(3, 5)], &[]);
    let at = |line: usize| {
        let c = text.line_to_char(line);
        input_edit(&text, c, c, "x\n")
    };
    let steps = f.shift(&[at(6), at(0), at(4)], true);
    assert!(steps > 0, "each edit was applied on its own");
    assert_eq!(f.ranges().len(), 2, "both ranges survive");
}
