use std::ops::Range;

use ropey::Rope;
use tree_sitter::InputEdit;

use super::{Change, Document, Kind, Selection};
use crate::editor::layout::{is_word, word_at};
use crate::syntax::Comment;

pub(crate) const SCAN: usize = 1 << 20;

fn map_pos(p: usize, edits: &[(Range<usize>, String)], stay: bool) -> usize {
    let mut shift: isize = 0;
    for (r, ins) in edits {
        let n = ins.chars().count().cast_signed();
        let removed = r.len().cast_signed();
        if r.end < p || (r.end == p && !(r.is_empty() && stay)) {
            shift += n - removed;
        } else if r.start < p {
            return (r.start.cast_signed() + shift).cast_unsigned();
        } else {
            break;
        }
    }
    (p.cast_signed() + shift).cast_unsigned()
}

fn disjoint(edits: &[(Range<usize>, String)]) -> Vec<(Range<usize>, String)> {
    let mut floor = 0;
    edits
        .iter()
        .map(|(r, ins)| {
            let start = r.start.max(floor);
            let end = r.end.max(start);
            floor = end;
            (start..end, ins.clone())
        })
        .collect()
}

fn lead(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

pub(crate) fn reload_patch(old: &Rope, new: &Rope) -> Option<(Range<usize>, String)> {
    let prefix = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_n, new_n) = (old.len_chars(), new.len_chars());
    if prefix == old_n && prefix == new_n {
        return None;
    }
    let mut back = old.chars_at(old_n);
    let mut new_back = new.chars_at(new_n);
    let suffix = std::iter::from_fn(|| back.prev())
        .zip(std::iter::from_fn(|| new_back.prev()))
        .take_while(|(a, b)| a == b)
        .count()
        .min(old_n - prefix)
        .min(new_n - prefix);
    let inserted = new.slice(prefix..new_n - suffix).to_string();
    Some((prefix..old_n - suffix, inserted))
}

impl Document {
    pub(crate) fn replace_ranges(&mut self, edits: &[(Range<usize>, String)]) -> Vec<InputEdit> {
        if edits.is_empty() {
            return Vec::new();
        }
        let edits = &disjoint(edits);
        let sel = self.selection;
        let (lo, hi) = (sel.anchor <= sel.head, sel.head < sel.anchor);
        let after = Selection {
            anchor: map_pos(sel.anchor, edits, lo && !sel.is_empty()),
            head: map_pos(sel.head, edits, hi),
        };
        let mut shift: isize = 0;
        let changes = edits
            .iter()
            .map(|(r, ins)| {
                let c = Change {
                    at: (r.start.cast_signed() + shift).cast_unsigned(),
                    removed: self.text.slice(r.clone()).to_string(),
                    inserted: ins.clone(),
                };
                shift += ins.chars().count().cast_signed() - r.len().cast_signed();
                c
            })
            .collect();
        self.edit(Kind::Other, changes, after)
    }

    pub(crate) fn reload(&mut self, patch: Option<(Range<usize>, String)>) -> Vec<InputEdit> {
        let Some(patch) = patch else {
            return Vec::new();
        };
        let (line, col) = self.line_col(self.selection.head);
        let edits = self.replace_ranges(&[patch]);
        self.selection = Selection::cursor(self.pos(line, col));
        if let Some(step) = self.undo.last_mut() {
            step.after = self.selection;
        }
        edits
    }

    pub(crate) fn select_next(&mut self) -> bool {
        let sel = self.selection.range();
        if sel.is_empty() {
            let w = word_at(&self.text, self.selection.head);
            if w.is_empty() || !is_word(self.text.char(w.start)) {
                return false;
            }
            self.select(Selection {
                anchor: w.start,
                head: w.end,
            });
            return true;
        }
        let needle: Vec<char> = self.text.slice(sel.clone()).chars().collect();
        let len = self.text.len_chars();
        let found = self
            .find_in(sel.end..len.min(sel.end + SCAN), &needle)
            .or_else(|| self.find_in(0..sel.start.min(SCAN), &needle));
        match found {
            Some(at) => {
                self.select(Selection {
                    anchor: at,
                    head: at + needle.len(),
                });
                true
            }
            None => false,
        }
    }

    fn find_in(&self, within: Range<usize>, needle: &[char]) -> Option<usize> {
        if needle.is_empty() || within.len() < needle.len() {
            return None;
        }
        let mut fail = vec![0usize; needle.len()];
        let mut k = 0;
        for i in 1..needle.len() {
            while k > 0 && needle[i] != needle[k] {
                k = fail[k - 1];
            }
            if needle[i] == needle[k] {
                k += 1;
            }
            fail[i] = k;
        }
        let mut k = 0;
        for (i, c) in self.text.slice(within.clone()).chars().enumerate() {
            while k > 0 && needle[k] != c {
                k = fail[k - 1];
            }
            if needle[k] == c {
                k += 1;
            }
            if k == needle.len() {
                return Some(within.start + i + 1 - k);
            }
        }
        None
    }

    pub(crate) fn toggle_comment(&mut self, comment: Comment) -> Vec<InputEdit> {
        let lines: Vec<(usize, String)> = self
            .selected_lines()
            .map(|l| {
                let start = self.text.line_to_char(l);
                let text: String = self.text.line(l).chars().take(self.line_len(l)).collect();
                (start, text)
            })
            .filter(|(_, t)| !t.trim().is_empty())
            .collect();
        if lines.is_empty() {
            return Vec::new();
        }
        let edits = match comment {
            Comment::None => return Vec::new(),
            Comment::Line(token) => line_comment(&lines, token),
            Comment::Block(open, close) => block_comment(&lines, open, close),
        };
        self.replace_ranges(&edits)
    }
}

fn line_comment(lines: &[(usize, String)], token: &str) -> Vec<(Range<usize>, String)> {
    let commented = lines.iter().all(|(_, t)| {
        t.chars()
            .skip(lead(t))
            .collect::<String>()
            .starts_with(token)
    });
    if commented {
        return lines
            .iter()
            .map(|(start, t)| {
                let at = start + lead(t);
                let rest: String = t.chars().skip(lead(t)).collect();
                let mut n = token.chars().count();
                if rest[token.len()..].starts_with(' ') {
                    n += 1;
                }
                (at..at + n, String::new())
            })
            .collect();
    }
    let indent = lines.iter().map(|(_, t)| lead(t)).min().unwrap_or(0);
    lines
        .iter()
        .map(|(start, _)| (start + indent..start + indent, format!("{token} ")))
        .collect()
}

fn block_comment(
    lines: &[(usize, String)],
    open: &str,
    close: &str,
) -> Vec<(Range<usize>, String)> {
    let (Some((s0, first)), Some((s1, last))) = (lines.first(), lines.last()) else {
        return Vec::new();
    };
    let begin = s0 + lead(first);
    let end = s1 + last.trim_end().chars().count();
    let head = first.trim_start();
    let tail = last.trim_end();
    if head.starts_with(open)
        && tail.ends_with(close)
        && (lines.len() > 1 || head.len() >= open.len() + close.len())
    {
        let mut n_open = open.chars().count();
        if head[open.len()..].starts_with(' ') {
            n_open += 1;
        }
        let mut n_close = close.chars().count();
        if tail[..tail.len() - close.len()].ends_with(' ') {
            n_close += 1;
        }
        let overlap = (begin + n_open).saturating_sub(end - n_close);
        n_close -= overlap;
        return vec![
            (begin..begin + n_open, String::new()),
            (end - n_close..end, String::new()),
        ];
    }
    vec![
        (begin..begin, format!("{open} ")),
        (end..end, format!(" {close}")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str, sel: Range<usize>) -> Document {
        let mut d = Document::new(text);
        d.select(Selection {
            anchor: sel.start,
            head: sel.end,
        });
        d
    }

    fn text(d: &Document) -> String {
        d.text().to_string()
    }

    #[test]
    fn positions_follow_edits_before_them() {
        let edits = vec![(2..4, "xyz".to_owned()), (6..6, "!".to_owned())];
        assert_eq!(map_pos(0, &edits, false), 0);
        assert_eq!(map_pos(3, &edits, false), 2, "inside a replaced range");
        assert_eq!(map_pos(4, &edits, false), 5);
        assert_eq!(map_pos(6, &edits, false), 8, "after an insertion here");
        assert_eq!(map_pos(6, &edits, true), 7, "stays before it");
        assert_eq!(map_pos(9, &edits, false), 11);
    }

    #[test]
    fn replacing_ranges_is_one_undo_step() {
        let mut d = doc("a b a b a", 8..8);
        let edits = d.replace_ranges(&[
            (0..1, "xx".into()),
            (4..5, "xx".into()),
            (8..9, "xx".into()),
        ]);
        assert_eq!(edits.len(), 3);
        assert_eq!(text(&d), "xx b xx b xx");
        assert_eq!(d.selection().head, 10);
        assert_eq!(d.undo.len(), 1);
        d.undo();
        assert_eq!(text(&d), "a b a b a");
        assert_eq!(d.selection().head, 8);
        d.redo();
        assert_eq!(text(&d), "xx b xx b xx");
        assert!(d.replace_ranges(&[]).is_empty());
        d.type_text("z");
        assert_eq!(d.undo.len(), 2);
    }

    #[test]
    fn a_reload_replaces_what_differs_and_keeps_the_line() {
        let reload = |d: &mut Document, new: &str| {
            let patch = reload_patch(d.text(), &Rope::from_str(new));
            d.reload(patch)
        };
        let mut d = Document::new("one\ntwo\nthree\nfour\n");
        d.set_cursor(d.pos(2, 3), false);
        let edits = reload(&mut d, "one\nTWO\nthree\nfour\n");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].start_byte, 4);
        assert_eq!(edits[0].old_end_byte, 7);
        assert_eq!(d.line_col(d.selection().head), (2, 3));
        let mut d = Document::new("a\nb\nc\nd\n");
        d.set_cursor(d.pos(3, 1), false);
        reload(&mut d, "a\n");
        assert_eq!(text(&d), "a\n");
        assert_eq!(d.line_col(d.selection().head), (1, 0));
        d.undo();
        assert_eq!(text(&d), "a\nb\nc\nd\n", "a reload is one undo step");
        assert!(
            reload(&mut d, "a\nb\nc\nd\n").is_empty(),
            "same text: nothing"
        );
        for (old, new) in [
            ("aaa", "aa"),
            ("aa", "aaaa"),
            ("", "x"),
            ("x", ""),
            ("ž", "žž"),
        ] {
            let mut d = Document::new(old);
            reload(&mut d, new);
            assert_eq!(text(&d), new, "{old:?} -> {new:?}");
        }
    }

    #[test]
    fn ctrl_d_selects_the_word_then_its_next_occurrence() {
        let mut d = doc("bus x bus y bus", 1..1);
        assert!(d.select_next());
        assert_eq!(d.selection().range(), 0..3);
        assert!(d.select_next());
        assert_eq!(d.selection().range(), 6..9);
        assert!(d.select_next());
        assert_eq!(d.selection().range(), 12..15);
        assert!(d.select_next(), "wraps to the first");
        assert_eq!(d.selection().range(), 0..3);
        let mut d = doc("one two", 0..3);
        assert!(!d.select_next());
        assert_eq!(d.selection().range(), 0..3);
        assert!(!doc("a  b", 2..2).select_next());
        assert!(!doc("a ++ b", 3..3).select_next());
        let mut d = doc("řäďóķ í řäďóķ", 0..5);
        assert!(d.select_next());
        assert_eq!(d.selection().range(), 8..13);
    }

    #[test]
    fn line_comments_toggle_together_at_the_smallest_indent() {
        let src = "fn a() {\n    x;\n\n        y;\n}\n";
        let mut d = doc(src, 9..20);
        d.toggle_comment(Comment::Line("//"));
        assert_eq!(text(&d), "fn a() {\n    // x;\n\n    //     y;\n}\n");
        assert_eq!(d.undo.len(), 1);
        d.toggle_comment(Comment::Line("//"));
        assert_eq!(text(&d), src, "toggled back");
        let mut d = doc("# a\nb\n", 0..5);
        d.toggle_comment(Comment::Line("#"));
        assert_eq!(text(&d), "# # a\n# b\n");
        let mut d = doc("--x\n", 0..0);
        d.toggle_comment(Comment::Line("--"));
        assert_eq!(text(&d), "x\n");
        let mut d = doc("let x;\n", 4..4);
        d.toggle_comment(Comment::Line("//"));
        assert_eq!(text(&d), "// let x;\n");
        assert_eq!(d.selection().head, 7);
        let mut d = doc("\n   \n", 0..4);
        assert!(d.toggle_comment(Comment::Line("#")).is_empty());
        let mut d = doc("{}\n", 0..0);
        assert!(d.toggle_comment(Comment::None).is_empty());
        assert_eq!(text(&d), "{}\n");
    }

    #[test]
    fn block_comments_wrap_the_lines_once() {
        let mut d = doc("  # Title\n  text\n", 0..12);
        d.toggle_comment(Comment::Block("<!--", "-->"));
        assert_eq!(text(&d), "  <!-- # Title\n  text -->\n");
        d.toggle_comment(Comment::Block("<!--", "-->"));
        assert_eq!(text(&d), "  # Title\n  text\n");
        let mut d = doc("{{ x }}\n", 0..0);
        d.toggle_comment(Comment::Block("{#", "#}"));
        assert_eq!(text(&d), "{# {{ x }} #}\n");
        d.toggle_comment(Comment::Block("{#", "#}"));
        assert_eq!(text(&d), "{{ x }}\n");
        let mut d = doc("<!--x-->\n", 0..0);
        d.toggle_comment(Comment::Block("<!--", "-->"));
        assert_eq!(text(&d), "x\n");
    }

    #[test]
    fn uncommenting_an_empty_block_comment_does_not_count_the_shared_space_twice() {
        let mut d = doc("<!-- -->\n", 0..0);
        d.toggle_comment(Comment::Block("<!--", "-->"));
        assert_eq!(text(&d), "\n");
        let mut d = doc("{# #}\n", 0..0);
        d.toggle_comment(Comment::Block("{#", "#}"));
        assert_eq!(text(&d), "\n");
    }

    #[test]
    fn overlapping_edits_are_clipped_instead_of_underflowing() {
        let mut d = doc("abcdef", 0..0);
        d.replace_ranges(&[(0..4, String::new()), (3..6, String::new())]);
        assert_eq!(text(&d), "");
    }
}

#[cfg(test)]
mod scan_tests {
    use super::*;

    #[test]
    fn ctrl_d_wraps_to_the_start_of_the_file_and_finds_overlapping_prefixes() {
        let mut d = Document::new("ab x ab");
        d.select(Selection { anchor: 5, head: 7 });
        assert!(d.select_next());
        assert_eq!(d.selection().range(), 0..2);
        let mut d = Document::new("aab aaab");
        d.select(Selection { anchor: 0, head: 3 });
        assert!(d.select_next());
        assert_eq!(d.selection().range(), 5..8);
        let d = Document::new("abcabd");
        let needle: Vec<char> = "abd".chars().collect();
        assert_eq!(d.find_in(0..6, &needle), Some(3));
        assert_eq!(d.find_in(0..5, &needle), None, "must fit inside");
        assert_eq!(d.find_in(0..6, &[]), None);
    }
}
