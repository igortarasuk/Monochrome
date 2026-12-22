use std::sync::Arc;

use iced::{Point, Size};

use super::super::tests::{pixels, view_over};
use super::super::*;
use super::*;
use crate::testing::{ph, simulator};
use crate::views::repo::diff::{HLine, HunkOp};
use crate::views::repo::model::fixtures::{doc, loaded, unstaged_key};
use crate::views::repo::{List, Msg as ViewMsg};
use crate::widgets::virtual_list::Port;

const LONG: &[u8] =
    include_bytes!("../../../../../../../tests/fixtures/git/diff/diff-long-line.txt");

const WIDE: f32 = 1280.0;
const TALL: f32 = 420.0;

fn view_of(
    raw: &[u8],
    l: Look,
    mode: Mode,
    edit: &dyn Fn(&mut HLine),
) -> (RepoView, tokio::runtime::Runtime) {
    let mut d = (*doc(unstaged_key(), raw, HunkOp::Stage)).clone();
    d.lines.iter_mut().for_each(edit);
    let mut m = loaded();
    m.update(model::Msg::Diff(1, unstaged_key(), Ok(Arc::new(d))));
    m.diff_state.diff_tabs.default = mode;
    let (mut v, rt) = view_over(m);
    v.follow(l);
    let port = Port {
        offset: 0.0,
        height: TALL,
        width: WIDE,
        content: 0.0,
    };
    let _ = v.update(ViewMsg::Scrolled(List::Diff, port));
    (v, rt)
}

fn pane(raw: &[u8], l: Look, mode: Mode, edit: &dyn Fn(&mut HLine)) -> (Vec<u8>, usize) {
    let (v, _rt) = view_of(raw, l, mode, edit);
    pixels(
        v.diff_pane(l),
        Size::new(WIDE, TALL),
        Point::new(-50.0, -50.0),
    )
}

fn long_row(raw: &[u8], l: Look, mode: Mode) -> (f32, usize) {
    let (v, _rt) = view_of(raw, l, mode, &|_| ());
    let doc = v.model.diff_state.diff.get().unwrap();
    let ix = doc.lines.iter().position(|h| !h.word.is_empty()).unwrap();
    let r = super::super::tests::row_of(doc, mode, ix);
    let shown = v.model.shown().unwrap();
    let extra = v.diff_extras(&shown);
    let s = crate::widgets::virtual_list::Sparse::new(l.row_h(), &extra);
    let top = bar_h(l) + s.top(shown.position(r).unwrap());
    (top, v.diff_pane.wraps.lines(r))
}

fn per_line(pts: &[(f32, f32)], l: Look, (top, k): (f32, usize)) -> Vec<Vec<(f32, f32)>> {
    let pad = (l.row_h() - line_h(l)) / 2.0;
    (0..k)
        .map(|i| {
            let y0 = top + pad + px(i, line_h(l));
            let line = pts
                .iter()
                .copied()
                .filter(|p| p.1 >= y0 && p.1 < y0 + line_h(l));
            line.collect()
        })
        .collect()
}

fn x_span(pts: &[(f32, f32)]) -> Option<(f32, f32)> {
    let lo = pts.iter().map(|p| p.0).reduce(f32::min)?;
    let hi = pts.iter().map(|p| p.0).reduce(f32::max)?;
    Some((lo, hi + 0.5))
}

#[allow(
    clippy::cast_precision_loss,
    reason = "small pixel coordinates of a test frame"
)]
fn ink(a: &(Vec<u8>, usize), b: &(Vec<u8>, usize)) -> Vec<(f32, f32)> {
    let w = a.1;
    let mut out = Vec::new();
    for (i, (p, q)) in a.0.chunks(4).zip(b.0.chunks(4)).enumerate() {
        if p[..3].iter().zip(&q[..3]).any(|(x, y)| x.abs_diff(*y) > 8) {
            out.push(((i % w) as f32 / 2.0, (i / w) as f32 / 2.0));
        }
    }
    out
}

fn long_text(raw: &[u8], side: usize) -> String {
    let d = doc(unstaged_key(), raw, HunkOp::Stage);
    let mut paired = d.lines.iter().filter(|h| !h.word.is_empty());
    paired.nth(side).unwrap().text.clone()
}

fn side_box(l: Look, side: usize) -> (f32, f32) {
    let half = (WIDE - 1.0) / 2.0;
    let start = if side == 0 { 0.0 } else { half + 1.0 };
    (start + BAR_W + NO_W + code_pad(l), start + half)
}

fn bar_h(l: Look) -> f32 {
    l.ctrl() + kit::line::HAIRLINE
}

#[test]
fn a_long_yaml_line_wraps_under_its_code_column_inside_the_pane() {
    let warm = Look::DEFAULT;
    let _ = pane(LONG, warm, Mode::Mirror, &|_| ());
    for mono in [13.0, 16.0] {
        let l = Look {
            mono,
            ..Look::DEFAULT
        };
        let plain = |h: &mut HLine| h.word.clear();
        let drawn = pane(LONG, l, Mode::Mirror, &plain);
        let blank = pane(LONG, l, Mode::Mirror, &|h| {
            plain(h);
            h.text = " ".repeat(h.text.chars().count());
            h.spans.clear();
        });
        let all = ink(&drawn, &blank);
        let advance = mono_width("0", l.mono);
        let cols = wrap_cols(l, WIDE, Mode::Mirror);
        let (top, k) = long_row(LONG, l, Mode::Mirror);
        assert!(k >= 2, "{mono} px: the long pair wraps");
        for side in [0, 1] {
            let (code_x, edge) = side_box(l, side);
            let text = long_text(LONG, side);
            assert!(text.chars().count() > cols, "{mono} px: the line is longer");
            let from = edge - (WIDE - 1.0) / 2.0;
            let mine: Vec<(f32, f32)> = all
                .iter()
                .copied()
                .filter(|p| p.0 >= from && p.0 < edge)
                .collect();
            let (_, right) = x_span(&mine).unwrap();
            assert!(
                right <= edge - code_pad(l),
                "{mono} px side {side}: ink to {right}, edge {edge}"
            );
            let lines = per_line(&mine, l, (top, k));
            let second: Vec<char> = text.chars().skip(cols).take(cols).collect();
            let lead = second.iter().take_while(|c| **c == ' ').count();
            let want = code_x + px(lead, advance);
            let (got, _) = x_span(&lines[1]).expect("ink on the second line");
            assert!(
                (want - 0.5..want + advance / 2.0).contains(&got),
                "{mono} px side {side}: second line starts at {got}, code at {want}"
            );
            let (first, _) = x_span(&lines[0]).unwrap();
            let lead = text.chars().take_while(|c| *c == ' ').count();
            let want = code_x + px(lead, advance);
            assert!(
                (want - 0.5..want + advance / 2.0).contains(&first),
                "{mono} px side {side}: first line starts at {first}, code at {want}"
            );
            let pad = (l.row_h() - line_h(l)) / 2.0;
            let y0 = top + pad + line_h(l);
            let gutter = (
                code_x - code_pad(l) - NO_W + 1.0,
                code_x - code_pad(l) - 1.0,
            );
            assert!(
                plain_box(&drawn, gutter, (y0, y0 + line_h(l) - 1.0)),
                "{mono} px side {side}: no number on the second line"
            );
        }
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel coordinates of a test frame"
)]
fn plain_box(img: &(Vec<u8>, usize), xs: (f32, f32), ys: (f32, f32)) -> bool {
    let w = img.1;
    let at = |x: f32, y: f32| {
        let i = ((y * 2.0) as usize * w + (x * 2.0) as usize) * 4;
        &img.0[i..i + 3]
    };
    let first = at(xs.0, ys.0);
    let mut y = ys.0;
    while y <= ys.1 {
        let mut x = xs.0;
        while x <= xs.1 {
            if at(x, y).iter().zip(first).any(|(p, q)| p.abs_diff(*q) > 2) {
                return false;
            }
            x += 0.5;
        }
        y += 0.5;
    }
    true
}

fn only(text: &str, keep: &[std::ops::Range<usize>]) -> String {
    let pick = |(i, ch): (usize, char)| {
        if keep.iter().any(|r| r.contains(&i)) {
            ch
        } else {
            ' '
        }
    };
    text.chars().enumerate().map(pick).collect()
}

#[test]
fn the_tint_of_a_wrapped_token_follows_its_glyphs_on_both_lines() {
    let _ = pane(LONG, Look::DEFAULT, Mode::Mirror, &|_| ());
    for mono in [13.0, 16.0] {
        let l = Look {
            mono,
            ..Look::DEFAULT
        };
        let tinted = pane(LONG, l, Mode::Mirror, &|_| ());
        let plain = pane(LONG, l, Mode::Mirror, &|h| h.word.clear());
        let changed = pane(LONG, l, Mode::Mirror, &|h| {
            let w = std::mem::take(&mut h.word);
            if !w.is_empty() {
                h.text = only(&h.text, &w);
            }
            h.spans.clear();
        });
        let blank = pane(LONG, l, Mode::Mirror, &|h| {
            h.word.clear();
            h.text = " ".repeat(h.text.chars().count());
            h.spans.clear();
        });
        let (tint, glyphs) = (ink(&tinted, &plain), ink(&changed, &blank));
        let bearing = mono_width("0", l.mono) / 2.0;
        for side in [0, 1] {
            let (_, edge) = side_box(l, side);
            let from = edge - (WIDE - 1.0) / 2.0;
            let mine = |pts: &[(f32, f32)]| -> Vec<(f32, f32)> {
                pts.iter()
                    .copied()
                    .filter(|p| p.0 >= from && p.0 < edge)
                    .collect()
            };
            let (tint, glyphs) = (mine(&tint), mine(&glyphs));
            let at = long_row(LONG, l, Mode::Mirror);
            let (tints, inks) = (per_line(&tint, l, at), per_line(&glyphs, l, at));
            let carried: Vec<usize> = (0..at.1).filter(|i| !inks[*i].is_empty()).collect();
            assert!(carried.len() >= 2, "{mono} px side {side}: the token wraps");
            for i in carried {
                let (lo, hi) = x_span(&tints[i]).expect("a tint on each line");
                let (a, b) = x_span(&inks[i]).unwrap();
                assert!(
                    (0.0..bearing).contains(&(a - lo)) && (0.0..bearing).contains(&(hi - b)),
                    "{mono} px side {side} line {i}: tint {lo}..{hi}, ink {a}..{b}"
                );
            }
        }
    }
}

#[test]
fn parts_keep_a_tail_whole_and_count_one_for_nothing() {
    assert_eq!(diff::parts(0, 0, 10), 1);
    assert_eq!(diff::parts(10, 0, 10), 1);
    assert_eq!(diff::parts(11, 0, 10), 2);
    assert_eq!(diff::parts(8, 2, 10), 1, "the tail fits");
    assert_eq!(diff::parts(9, 2, 10), 2, "the tail goes down");
    assert_eq!(diff::parts(20, 3, 10), 3);
    assert_eq!(diff::parts(5, 0, 0), 5, "no room is one char a line");
}

#[test]
fn rows_in_view_are_the_lines_the_window_meets() {
    let l = Look::DEFAULT;
    let pad = (l.row_h() - line_h(l)) / 2.0;
    assert_eq!(in_view(l, 50, (0.0, f32::INFINITY)), 0..50);
    assert_eq!(in_view(l, 50, (-100.0, -1.0)), 0..0);
    let at = |i: usize| pad + px(i, line_h(l));
    assert_eq!(in_view(l, 50, (at(10), at(20))), 10..20);
    assert_eq!(in_view(l, 50, (at(10) + 1.0, at(20) - 1.0)), 10..20);
    assert_eq!(in_view(l, 5, (at(10), at(20))), 5..5);
    assert!((tall(l, 1) - l.row_h()).abs() < 1e-4);
    assert!((tall(l, 3) - l.row_h() - 2.0 * line_h(l)).abs() < 1e-4);
}

#[test]
fn two_position_lists_merge_in_order() {
    let a = vec![(1, 1.0), (5, 5.0)];
    let b = vec![(0, 0.5), (3, 3.0), (9, 9.0)];
    let got: Vec<usize> = merged(a.clone(), b).iter().map(|e| e.0).collect();
    assert_eq!(got, [0, 1, 3, 5, 9]);
    assert_eq!(merged(a.clone(), Vec::new()), a);
    assert_eq!(merged(Vec::new(), a.clone()), a);
}

#[test]
fn a_cell_wraps_at_the_whole_chars_its_code_room_holds() {
    let l = Look {
        mono: 13.0,
        ..Look::DEFAULT
    };
    let advance = mono_width("0", l.mono);
    for mode in [Mode::Mirror, Mode::Stacked] {
        let cols = wrap_cols(l, WIDE, mode);
        let room = code_width(l, WIDE, mode);
        assert!(px(cols, advance) <= room && px(cols + 1, advance) > room);
    }
    assert_eq!(wrap_cols(l, 10.0, Mode::Mirror), 1, "never none");
}

fn wrapped(l: Look, mode: Mode) -> (RepoView, tokio::runtime::Runtime) {
    view_of(LONG, l, mode, &|_| ())
}

fn send(v: &mut RepoView, m: DiffMsg) {
    let _ = v.update(ViewMsg::Model(model::Msg::DiffView(m)));
}

#[test]
fn the_layout_is_kept_until_the_document_width_or_choice_changes() {
    let l = Look::DEFAULT;
    let (mut v, _rt) = wrapped(l, Mode::Mirror);
    let doc = v.model.diff_state.diff.get().unwrap().clone();
    assert!(v.diff_pane.wraps.of(&doc, Mode::Mirror));
    assert!(!v.diff_pane.wraps.of(&doc, Mode::Stacked));
    let r = (0..doc.len(Mode::Mirror))
        .find(|r| v.diff_pane.wraps.lines(*r) > 1)
        .expect("the long pair wraps");
    assert_eq!(v.diff_pane.wraps.lines(0), 1);
    let rows = v.diff_pane.wraps.rows.clone();
    v.refresh_wraps();
    assert_eq!(v.diff_pane.wraps.rows, rows, "nothing changed");
    let shown = v.model.shown().unwrap();
    let extra = v.wrap_extras(&shown);
    let k = v.diff_pane.wraps.lines(r);
    assert_eq!(extra, [(shown.position(r).unwrap(), tall(l, k))]);
    send(&mut v, DiffMsg::FoldAll);
    let folded = v.model.shown().unwrap();
    assert!(
        v.wrap_extras(&folded).is_empty(),
        "a folded row is not drawn"
    );
    send(&mut v, DiffMsg::FoldAll);
    send(
        &mut v,
        DiffMsg::Wrap {
            on: false,
            top: None,
        },
    );
    assert!(v.diff_pane.wraps.rows.is_empty() && v.wrap_extras(&shown).is_empty());
    assert!(v.diff_frame(l).unwrap().wrap.is_none(), "one line a row");
    let narrow = Port {
        offset: 0.0,
        height: TALL,
        width: 400.0,
        content: 0.0,
    };
    send(
        &mut v,
        DiffMsg::Wrap {
            on: true,
            top: None,
        },
    );
    let _ = v.update(ViewMsg::Scrolled(List::Diff, narrow));
    assert_eq!(v.diff_pane.wraps.cols, wrap_cols(l, 400.0, Mode::Mirror));
    assert!(v.diff_pane.wraps.lines(r) > k, "narrower: more lines");
}

#[test]
fn a_row_shapes_only_its_lines_in_view() {
    let l = Look::DEFAULT;
    let mut d = (*doc(unstaged_key(), LONG, HunkOp::Stage)).clone();
    let ix = d.lines.iter().position(|h| !h.word.is_empty()).unwrap();
    let words: Vec<String> = (0..40).map(|i| format!("w{i:03}")).collect();
    d.lines[ix].text = words.concat();
    d.lines[ix].spans.clear();
    d.lines[ix].word.clear();
    let mut m = loaded();
    m.update(model::Msg::Diff(1, unstaged_key(), Ok(Arc::new(d))));
    let (v, _rt) = view_over(m);
    let wraps = Wraps {
        cols: 20,
        ..Wraps::default()
    };
    let k = Look::WRAP_LINES;
    let draw = |text: bool| {
        let mut d = (**v.model.diff_state.diff.get().unwrap()).clone();
        if !text {
            d.lines[ix].text = " ".repeat(160);
        }
        let c = Ctx {
            doc: &d,
            wrap: Some(&wraps),
            seen: (tall(l, 3), tall(l, 5)),
            ..v.diff_frame(l).unwrap()
        };
        let el = super::code(c, ix, LineKind::Removed, k);
        pixels(el, Size::new(400.0, tall(l, k)), Point::new(-50.0, -50.0))
    };
    let shown = ink(&draw(true), &draw(false));
    let ys = (
        shown.iter().map(|p| p.1).reduce(f32::min).unwrap(),
        shown.iter().map(|p| p.1).reduce(f32::max).unwrap(),
    );
    let pad = (l.row_h() - line_h(l)) / 2.0;
    let from = pad + px(3, line_h(l));
    let to = pad + px(6, line_h(l));
    assert!(
        ys.0 >= from && ys.1 < to,
        "ink {ys:?}, lines in view {from}..{to}"
    );
}

#[test]
fn a_line_past_the_cap_ends_its_last_line_with_the_chars_not_shown() {
    let line = |chars: usize, cut: usize, no_newline: bool| HLine {
        text: "x".repeat(chars),
        spans: Vec::new(),
        no_newline,
        word: Vec::new(),
        paired: false,
        cut,
    };
    let p = plan(&line(30, 0, false), 10, 8);
    assert_eq!((p.lines, p.last, p.tail), (3, 10, None));
    let p = plan(&line(30, 0, true), 10, 8);
    assert_eq!((p.lines, p.last), (4, 0), "the note on a line of its own");
    assert_eq!(p.tail.as_deref(), Some(diff::EOL));
    let p = plan(&line(1000, 0, false), 40, 8);
    let marker = "  … +1000 chars".chars().count();
    assert_eq!((p.lines, p.last), (8, 40 - marker));
    let shown = 7 * 40 + p.last;
    assert_eq!(p.tail, Some(format!("  … +{} chars", 1000 - shown)));
    let p = plan(&line(1000, 500, false), 40, 8);
    assert_eq!(
        p.tail,
        Some(format!("  … +{} chars", 1500 - shown)),
        "the pool's cut too"
    );
    let p = plan(&line(1000, 0, false), 4, 8);
    assert_eq!((p.lines, p.last), (8, 0), "no room: only the marker");
}

#[test]
fn a_one_line_minified_file_wraps_to_the_cap_and_no_further() {
    let l = Look::DEFAULT;
    let mut d = (*doc(unstaged_key(), LONG, HunkOp::Stage)).clone();
    let ix = d.lines.iter().position(|h| !h.word.is_empty()).unwrap();
    d.lines[ix].text = "a{b:c}".repeat(2000);
    d.lines[ix].word.clear();
    d.lines[ix].spans.clear();
    let wraps = Wraps {
        cols: 50,
        ..Wraps::default()
    };
    let mut m = loaded();
    m.update(model::Msg::Diff(1, unstaged_key(), Ok(Arc::new(d))));
    let (v, _rt) = view_over(m);
    let c = Ctx {
        wrap: Some(&wraps),
        ..v.diff_frame(l).unwrap()
    };
    let p = plan(&c.doc.lines[ix], 50, Look::WRAP_LINES);
    assert_eq!(p.lines, Look::WRAP_LINES);
    let d = part(c, ix, LineKind::Removed, p.lines - 1, &p);
    assert_eq!(d.text.chars().count(), p.last);
    assert!(d.tail.unwrap().ends_with(" chars"));
    let full = part(c, ix, LineKind::Removed, 0, &p);
    assert_eq!((full.text.chars().count(), full.tail), (50, None));
}

#[test]
fn the_wrap_tool_flips_the_choice_and_keeps_the_top_row() {
    let l = Look::DEFAULT;
    let (v, _rt) = wrapped(l, Mode::Mirror);
    let c = v.diff_frame(l).unwrap();
    let mut ui = simulator(toolbar(c, false, 3, None));
    ui.click(ph(Ui::ArrowUDownLeft).as_str()).unwrap();
    let got: Vec<String> = ui.into_messages().map(|m| format!("{m:?}")).collect();
    let off = DiffMsg::Wrap {
        on: false,
        top: Some(3),
    };
    assert_eq!(got.len(), 1);
    assert!(got[0].contains(&format!("{off:?}")), "{got:?}");
    let mut m = v.model;
    let n = m.diff_rows();
    let fx = m.update(model::Msg::DiffView(off.clone()));
    assert!(!m.diff_state.wraps());
    assert!(matches!(fx[..], [model::Effect::ScrollDiff(3, k)] if k == n));
    let again = m.update(model::Msg::DiffView(off));
    assert!(again.is_empty(), "no change, no scroll");
    let on = DiffMsg::Wrap {
        on: true,
        top: None,
    };
    assert!(m.update(model::Msg::DiffView(on)).is_empty() && m.diff_state.wraps());
}

#[test]
fn a_wrapped_rows_number_still_opens_its_file_and_rows_keep_positions() {
    let l = Look::DEFAULT;
    let (mut v, _rt) = wrapped(l, Mode::Mirror);
    let doc = v.model.diff_state.diff.get().unwrap().clone();
    let r = (0..doc.len(Mode::Mirror))
        .find(|r| v.diff_pane.wraps.lines(*r) > 1)
        .unwrap();
    let k = v.diff_pane.wraps.lines(r);
    let c = v.diff_frame(l).unwrap();
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        Size::new(WIDE, tall(l, k)),
        row_view(c, r),
    );
    let (code_x, _) = side_box(l, 1);
    ui.point_at(Point::new(
        code_x - code_pad(l) - NO_W / 2.0,
        l.row_h() / 2.0,
    ));
    let _ = ui.simulate(iced_test::simulator::click());
    let opened = ui
        .into_messages()
        .any(|m| matches!(m, ViewMsg::Model(model::Msg::OpenFromDiff { line: 7, .. })));
    assert!(opened, "the new side's number opens line 7");
    let shown = v.model.shown().unwrap();
    let n = shown.count();
    let below = shown.position(r).unwrap() + 1;
    let _ = v.effect(model::Effect::ScrollDiff(below, n));
    let extra = v.diff_extras(&shown);
    let s = crate::widgets::virtual_list::Sparse::new(l.row_h(), &extra);
    let want = s.top(below).min((s.top(n) - TALL).max(0.0));
    assert!(
        (v.lists.diff.offset() - want).abs() < 0.01,
        "pixels of rows above"
    );
}
