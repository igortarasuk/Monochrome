use super::*;
use crate::views::audit::doc;
use crate::views::audit::shape::{Block, Section};

const L: Look = Look::DEFAULT;

fn facts(sent: &str) -> Facts {
    Facts {
        section: Section::Gateway,
        sent: Block::json(sent, &[]),
        ..Facts::default()
    }
    .shaped()
}

#[test]
fn segments_cut_whole_chars_and_keep_every_byte() {
    assert_eq!(segments("abcdé", Some(2)), [0..2, 2..4, 4..6]);
    for (text, cols) in [("abc", None), ("", Some(4)), ("abcd", Some(4))] {
        let one = segments(text, cols);
        assert_eq!((one.len(), one[0].clone()), (1, 0..text.len()), "{text:?}");
    }
}

#[test]
fn a_row_wraps_to_its_width_less_its_indent() {
    let d = facts(r#"{"k":"v"}"#);
    let doc = d.doc(Pane::Sent);
    let adv = mono_width("0", L.mono);
    let unknown = Geo::new(L, None, doc, false);
    assert_eq!(unknown.cols(0), None, "no width yet: no wrap");
    let row = |depth, chars| Row {
        depth,
        chars,
        ..Row::default()
    };
    assert_eq!(unknown.lines(&row(0, 5000)), 1);
    let width = SCROLLBAR + 2.0 * ROW_INSET + 40.0 * adv + 0.5;
    let g = Geo::new(L, Some(width), doc, false);
    assert_eq!(g.cols(0), Some(40));
    assert_eq!(g.cols(1), Some(40 - INDENT_EMS));
    assert_eq!(g.lines(&row(0, 40)), 1);
    assert_eq!(g.lines(&row(0, 81)), 3);
    assert_eq!(g.cols(500), g.cols(DEPTH_MAX), "deep rows stop indenting");
    let narrow = Geo::new(L, Some(10.0), doc, true);
    assert_eq!(narrow.cols(0), Some(MIN_COLS));
    let changed = Geo::new(L, Some(width), &doc::Doc::default(), true);
    assert!(
        changed.cols(0) < Some(40 + INDENT_EMS),
        "the gutter takes room"
    );
}

#[test]
fn a_layout_lists_shown_rows_and_the_heights_of_wrapped_ones() {
    let long = "w".repeat(100);
    let f = facts(&format!(r#"{{"a":{{"b":"{long}"}},"c":1}}"#));
    let adv = mono_width("0", L.mono);
    let width = SCROLLBAR + 2.0 * ROW_INSET + L.icon() + adv + 40.0 * adv + 0.5;
    let laid = lay(L, &f, &BTreeSet::new(), Pane::Sent, Some(width));
    assert_eq!(laid.shown, [0, 1, 2]);
    assert_eq!(laid.extra, [(1, tall(L, 3))]);
    let closed = lay(L, &f, &BTreeSet::from([0]), Pane::Sent, Some(width));
    assert_eq!(closed.shown, [0, 2]);
    assert!(closed.extra.is_empty());
    assert!((tall(L, 1) - L.row_h()).abs() < 0.01);
    assert!((tall(L, 2) - L.row_h() - line_h(L)).abs() < 0.01);
}

#[test]
fn a_layout_is_kept_until_its_rows_folds_or_width_change() {
    let f = facts(r#"{"a":{"b":1}}"#);
    let mut s = Selected {
        id: 1,
        generation: 0,
        detail: None,
        commit: None,
        facts: Some(Ok(f)),
        picked: None,
        draft: None,
        folded: Default::default(),
        folds: 0,
        full: None,
    };
    let mut laid = Laid::default();
    laid.refresh(L, Some(&s), Pane::Sent, Some(400.0));
    assert_eq!(laid.shown, [0, 1]);
    let before = laid.key;
    laid.refresh(L, Some(&s), Pane::Sent, Some(400.0));
    assert_eq!(laid.key, before, "the same input lays nothing");
    laid.refresh(L, Some(&s), Pane::Sent, Some(300.0));
    assert_ne!(laid.key, before, "a new width lays again");
    s.folded[Pane::Sent.ix()].insert(0);
    s.folds += 1;
    laid.refresh(L, Some(&s), Pane::Sent, Some(300.0));
    assert_eq!(laid.shown, [0], "a fold lays again");
    laid.refresh(L, None, Pane::Sent, Some(300.0));
    assert!(laid.shown.is_empty() && laid.key.is_none());
}
