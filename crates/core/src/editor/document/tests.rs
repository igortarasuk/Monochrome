use super::*;

fn doc(text: &str, at: usize) -> Document {
    let mut d = Document::new(text);
    d.set_cursor(at, false);
    d
}

fn s(d: &Document) -> String {
    d.text().to_string()
}

#[test]
fn consecutive_typing_is_one_undo_step() {
    let mut d = doc("", 0);
    for c in ["h", "e", "l", "l", "o"] {
        d.type_text(c);
    }
    assert_eq!(s(&d), "hello");
    assert_eq!(d.undo.len(), 1);
    d.undo();
    assert_eq!(s(&d), "");
    assert_eq!(d.selection(), Selection::cursor(0));
    d.redo();
    assert_eq!(s(&d), "hello");
    assert_eq!(d.selection(), Selection::cursor(5));
}

#[test]
fn a_save_is_a_boundary_typing_never_crosses() {
    let mut d = doc("", 0);
    d.type_text("a");
    d.type_text("b");
    let saved = d.step_id();
    d.seal();
    d.type_text("c");
    d.type_text("d");
    assert_eq!(d.undo.len(), 2);
    assert_ne!(d.step_id(), saved);
    d.undo();
    assert_eq!(s(&d), "ab");
    assert_eq!(d.step_id(), saved, "back at the saved step");
}

#[test]
fn coalescing_stops_at_a_jump_another_kind_or_a_gap() {
    let mut d = doc("xyz", 3);
    d.type_text("1");
    d.set_cursor(0, false);
    d.type_text("2");
    assert_eq!(d.undo.len(), 2, "a cursor jump seals");
    d.backspace();
    d.type_text("3");
    assert_eq!(d.undo.len(), 4, "typing after deleting is a new step");
    d.newline();
    d.type_text("4");
    assert_eq!(d.undo.len(), 6, "Enter is a step of its own");
    let mut e = doc("abcdef", 6);
    e.backspace();
    e.backspace();
    e.backspace();
    assert_eq!(s(&e), "abc");
    assert_eq!(e.undo.len(), 1, "backspacing on is one step");
    e.undo();
    assert_eq!(s(&e), "abcdef");
    assert_eq!(e.selection(), Selection::cursor(6));
    let mut f = doc("abcdef", 1);
    f.delete_forward();
    f.delete_forward();
    assert_eq!(s(&f), "adef");
    assert_eq!(f.undo.len(), 1, "deleting forward on is one step");
    f.undo();
    assert_eq!(s(&f), "abcdef");
}

#[test]
fn typing_replaces_the_selection_and_undo_restores_it() {
    let mut d = doc("hello world", 0);
    d.select(Selection {
        anchor: 6,
        head: 11,
    });
    d.type_text("ŋ");
    d.type_text("ýř");
    assert_eq!(s(&d), "hello ŋýř");
    assert_eq!(d.undo.len(), 1);
    d.undo();
    assert_eq!(s(&d), "hello world");
    assert_eq!(
        d.selection(),
        Selection {
            anchor: 6,
            head: 11
        }
    );
    assert!(d.type_text("").is_empty());
}

#[test]
fn a_new_edit_drops_the_redo_steps() {
    let mut d = doc("", 0);
    d.type_text("a");
    d.undo();
    assert!(d.can_redo());
    d.type_text("b");
    assert!(!d.can_redo());
    assert!(d.redo().is_empty());
    assert!(d.can_undo());
    d.undo();
    assert!(d.undo().is_empty(), "nothing left to undo");
}

#[test]
fn enter_keeps_the_indent_up_to_the_cursor() {
    let mut d = doc("    let x = 1;", 14);
    d.newline();
    assert_eq!(s(&d), "    let x = 1;\n    ");
    assert_eq!(d.selection(), Selection::cursor(19));
    let mut t = doc("\tfoo", 1);
    t.newline();
    assert_eq!(s(&t), "\t\n\tfoo", "only the whitespace before the cursor");
}

#[test]
fn paste_normalises_line_endings_and_is_its_own_step() {
    let mut d = doc("ab", 1);
    d.type_text("x");
    d.paste("1\r\n2");
    assert_eq!(s(&d), "ax1\n2b");
    assert_eq!(d.undo.len(), 2);
    assert!(d.paste("").is_empty());
}

#[test]
fn cut_removes_the_selection_only() {
    let mut d = doc("abc", 1);
    assert!(d.delete_selection().is_empty());
    d.select(Selection { anchor: 2, head: 0 });
    assert_eq!(d.selected_text(), "ab");
    d.delete_selection();
    assert_eq!(s(&d), "c");
}

#[test]
fn backspace_and_delete_at_the_edges_do_nothing() {
    let mut d = doc("a", 0);
    assert!(d.backspace().is_empty());
    d.set_cursor(1, false);
    assert!(d.delete_forward().is_empty());
    d.select(Selection { anchor: 0, head: 1 });
    d.backspace();
    assert_eq!(s(&d), "");
    let mut e = doc("ab", 0);
    e.select(Selection { anchor: 0, head: 2 });
    e.delete_forward();
    assert_eq!(s(&e), "");
}

#[test]
fn tab_inserts_to_the_next_stop_or_indents_lines() {
    let mut d = doc("ab", 1);
    d.indent(Indent::Spaces(4));
    assert_eq!(s(&d), "a   b");
    let mut t = doc("ab", 1);
    t.indent(Indent::Tabs);
    assert_eq!(s(&t), "a\tb");
    let mut m = doc("a\n\nb\nc", 0);
    m.select(Selection { anchor: 0, head: 5 });
    m.indent(Indent::Spaces(2));
    assert_eq!(s(&m), "  a\n\n  b\nc");
    assert_eq!(m.selection(), Selection { anchor: 0, head: 9 });
    assert_eq!(m.undo.len(), 1);
    m.undo();
    assert_eq!(s(&m), "a\n\nb\nc");
    let mut whole = doc("a\nb", 0);
    whole.select(Selection { anchor: 0, head: 2 });
    whole.indent(Indent::Spaces(4));
    assert_eq!(s(&whole), "    a\nb");
    let mut one = doc("abcd", 0);
    one.select(Selection { anchor: 1, head: 3 });
    one.indent(Indent::Spaces(2));
    assert_eq!(s(&one), "a d");
}

#[test]
fn shift_tab_removes_up_to_one_level() {
    let mut d = doc("      a\n\tb\nc\n  d", 0);
    d.select(Selection {
        anchor: 0,
        head: 16,
    });
    d.outdent(Indent::Spaces(4));
    assert_eq!(s(&d), "  a\nb\nc\nd");
    assert_eq!(d.selection(), Selection { anchor: 0, head: 9 });
    d.undo();
    assert_eq!(s(&d), "      a\n\tb\nc\n  d");
    let mut cur = doc("    x", 5);
    cur.outdent(Indent::Tabs);
    assert_eq!(s(&cur), "x");
    assert_eq!(cur.selection(), Selection::cursor(1));
    let mut none = doc("x", 0);
    assert!(none.outdent(Indent::Spaces(4)).is_empty());
}

#[test]
fn motions_table() {
    let text = "ab\n    cdef\n\nxyz";
    let cases: &[(usize, Motion, usize)] = &[
        (1, Motion::Left, 0),
        (0, Motion::Left, 0),
        (1, Motion::Right, 2),
        (16, Motion::Right, 16),
        (8, Motion::Up, 2),
        (0, Motion::Up, 0),
        (1, Motion::Down, 4),
        (13, Motion::Down, 16),
        (9, Motion::Home, 7),
        (7, Motion::Home, 3),
        (3, Motion::Home, 7),
        (4, Motion::End, 11),
        (8, Motion::DocStart, 0),
        (0, Motion::DocEnd, 16),
        (0, Motion::PageDown(2), 12),
        (13, Motion::PageUp(2), 3),
        (0, Motion::PageDown(99), 13),
        (0, Motion::WordRight, 2),
        (11, Motion::WordLeft, 7),
    ];
    for (from, m, want) in cases {
        let mut d = doc(text, *from);
        d.motion(*m, false);
        assert_eq!(d.selection(), Selection::cursor(*want), "{m:?} from {from}");
    }
}

#[test]
fn vertical_motion_keeps_the_goal_column() {
    let mut d = doc("abcdef\nab\nabcdef", 5);
    d.motion(Motion::Down, false);
    assert_eq!(d.selection().head, 9, "clamped to the short line");
    d.motion(Motion::Down, false);
    assert_eq!(d.selection().head, 15, "back to column 5");
    d.motion(Motion::Left, false);
    d.motion(Motion::Up, false);
    assert_eq!(d.selection().head, 9);
}

#[test]
fn shift_motions_extend_and_plain_ones_collapse() {
    let mut d = doc("abcd", 1);
    d.motion(Motion::Right, true);
    d.motion(Motion::Right, true);
    assert_eq!(d.selection(), Selection { anchor: 1, head: 3 });
    assert_eq!(d.selected_text(), "bc");
    let mut l = d.clone();
    l.motion(Motion::Left, false);
    assert_eq!(l.selection(), Selection::cursor(1));
    d.motion(Motion::Right, false);
    assert_eq!(d.selection(), Selection::cursor(3));
    d.set_cursor(0, true);
    assert_eq!(d.selection(), Selection { anchor: 3, head: 0 });
}

#[test]
fn selection_helpers() {
    let mut d = doc("one two", 0);
    d.select_word(5);
    assert_eq!(d.selection(), Selection { anchor: 4, head: 7 });
    d.select_all();
    assert_eq!(d.selection().range(), 0..7);
    d.select(Selection {
        anchor: 99,
        head: 2,
    });
    assert_eq!(d.selection(), Selection { anchor: 7, head: 2 });
    assert!(!d.selection().is_empty());
    assert_eq!(d.line_col(99), (0, 7));
    assert_eq!(d.pos(5, 99), 7);
    let two = doc("ab\ncd", 0);
    assert_eq!(two.pos(1, 1), 4);
    assert_eq!(two.line_col(4), (1, 1));
}

#[test]
fn edits_name_their_bytes_and_points_for_tree_sitter() {
    let mut d = doc("až\nb", 2);
    let e = d.type_text("x\nyz");
    assert_eq!(e.len(), 1);
    let e = e[0];
    assert_eq!((e.start_byte, e.old_end_byte, e.new_end_byte), (3, 3, 7));
    assert_eq!(e.start_position, Point::new(0, 3));
    assert_eq!(e.new_end_position, Point::new(1, 2));
    let mut r = doc("ab\ncd", 0);
    r.select(Selection { anchor: 1, head: 4 });
    let e = r.backspace()[0];
    assert_eq!((e.start_byte, e.old_end_byte, e.new_end_byte), (1, 4, 1));
    assert_eq!(e.old_end_position, Point::new(1, 1));
    let v = r.version();
    r.undo();
    assert_eq!(r.version(), v + 1);
}

#[test]
fn incremental_parses_through_the_document_equal_full_parses() {
    use crate::syntax::{Lang, parse, tests::Rng};
    let mut d = Document::new(include_str!("../../events.rs"));
    let mut tree = parse(Lang::Rust, d.text(), None).unwrap();
    let mut rng = Rng(0x00c0_ffee_1234);
    let words = ["šľóŵó", "ģáńóķ", " í ", "žúķ"];
    let mut done = 0;
    let mut tries = 0;
    while done < 250 {
        tries += 1;
        assert!(tries < 20_000, "too few valid steps");
        let text = d.text().clone();
        let lines = text.len_lines();
        let line = rng.below(lines.saturating_sub(1));
        let start = text.line_to_char(line);
        let content: String = text.line(line).chars().filter(|c| *c != '\n').collect();
        let edits = match rng.below(6) {
            0 => {
                let Some(at) = content.find("// ") else {
                    continue;
                };
                let col = content[..at + 3].chars().count();
                d.set_cursor(start + col, false);
                let mut e = Vec::new();
                for w in words.iter().take(1 + rng.below(3)) {
                    e.extend(d.type_text(w));
                }
                e
            }
            1 => {
                d.set_cursor(start, false);
                d.newline()
            }
            2 => {
                if !content.trim().is_empty() || line + 1 >= lines {
                    continue;
                }
                d.select(Selection {
                    anchor: start,
                    head: start + 1,
                });
                d.backspace()
            }
            3 => {
                let end = text.line_to_char((line + 1 + rng.below(4)).min(lines - 1));
                d.select(Selection {
                    anchor: start,
                    head: end,
                });
                let mut e = d.indent(Indent::Spaces(4));
                if rng.below(2) == 0 {
                    e.extend(d.outdent(Indent::Spaces(4)));
                }
                e
            }
            4 => d.undo(),
            _ => d.redo(),
        };
        if edits.is_empty() {
            continue;
        }
        for e in &edits {
            tree.edit(e);
        }
        tree = parse(Lang::Rust, d.text(), Some(&tree)).unwrap();
        let full = parse(Lang::Rust, d.text(), None).unwrap();
        assert!(
            !full.root_node().has_error(),
            "step {done} broke the source:\n{}",
            d.text()
        );
        assert_eq!(
            tree.root_node().to_sexp(),
            full.root_node().to_sexp(),
            "step {done}"
        );
        done += 1;
    }
}
