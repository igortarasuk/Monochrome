use std::ops::Range;

use ropey::{Rope, RopeSlice};

use crate::syntax::Span;

pub(crate) const TAB_WIDTH: usize = 4;

const SCAN_LINES: usize = 2_000;
const SCAN_CHARS: usize = 4_096;

pub(crate) fn char_width(c: char) -> usize {
    match u32::from(c) {
        0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F => 0,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

pub(crate) fn advance(col: usize, c: char) -> usize {
    if c == '\t' {
        (col / TAB_WIDTH + 1) * TAB_WIDTH
    } else {
        col + char_width(c)
    }
}

pub fn display_col(line: RopeSlice<'_>, ch: usize) -> usize {
    line.chars().take(ch).fold(0, advance)
}

pub fn char_at_col(line: RopeSlice<'_>, col: usize) -> usize {
    let mut at = 0;
    for (ix, c) in line.chars().enumerate() {
        if c == '\n' {
            return ix;
        }
        let next = advance(at, c);
        if col < next {
            return if col - at <= (next - at) / 2 {
                ix
            } else {
                ix + 1
            };
        }
        at = next;
    }
    line.len_chars()
}

#[cfg(test)]
pub(crate) fn display_line(line: &str, spans: &[Span]) -> (String, Vec<Span>) {
    display_line_at(line, spans, 0)
}

pub fn display_line_at(line: &str, spans: &[Span], col0: usize) -> (String, Vec<Span>) {
    let line = line.strip_suffix('\n').unwrap_or(line);
    let mut out = String::with_capacity(line.len());
    let mut map = Vec::with_capacity(line.len() + 1);
    let mut col = col0;
    for (ix, c) in line.char_indices() {
        while map.len() <= ix {
            map.push(out.len());
        }
        if c == '\t' {
            let next = advance(col, c);
            out.extend(std::iter::repeat_n(' ', next - col));
            col = next;
        } else {
            out.push(c);
            col = advance(col, c);
        }
    }
    while map.len() <= line.len() {
        map.push(out.len());
    }
    let spans = spans
        .iter()
        .filter_map(|s| {
            let start = *map.get(s.range.start)?;
            let end = map.get(s.range.end).copied().unwrap_or(out.len());
            (end > start).then_some(Span {
                range: start..end,
                class: s.class,
            })
        })
        .collect();
    (out, spans)
}

pub fn visible_piece(
    line: RopeSlice<'_>,
    spans: &[Span],
    left: usize,
    width: usize,
) -> (usize, usize, String, Vec<Span>) {
    let mut col = 0;
    let (mut start, mut start_col) = (None, 0);
    let mut text = String::new();
    for (ix, c) in line.chars().enumerate() {
        if c == '\n' {
            break;
        }
        let next = advance(col, c);
        if start.is_none() && next > left {
            start = Some(ix);
            start_col = col;
        }
        if start.is_some() {
            if col >= left + width {
                break;
            }
            text.push(c);
        }
        col = next;
    }
    let start = start.unwrap_or_else(|| line.len_chars());
    let b0 = line.char_to_byte(start.min(line.len_chars()));
    let spans = spans_within(spans, b0..b0 + text.len());
    (start, start_col, text, spans)
}

fn spans_within(spans: &[Span], r: Range<usize>) -> Vec<Span> {
    spans
        .iter()
        .filter(|s| s.range.end > r.start && s.range.start < r.end)
        .map(|s| Span {
            range: s.range.start.max(r.start) - r.start..s.range.end.min(r.end) - r.start,
            class: s.class,
        })
        .collect()
}

pub fn row_piece(
    line: RopeSlice<'_>,
    spans: &[Span],
    start: usize,
    end: usize,
) -> (String, Vec<Span>) {
    let n = line.len_chars();
    let start = start.min(n);
    let text = line.slice(start..end.clamp(start, n)).to_string();
    let b0 = line.char_to_byte(start);
    let spans = spans_within(spans, b0..b0 + text.len());
    (text, spans)
}

fn indent_of(line: RopeSlice<'_>) -> Option<usize> {
    let mut col = 0;
    for c in line.chars() {
        match c {
            ' ' | '\t' => col = advance(col, c),
            '\n' | '\r' => return None,
            _ => return Some(col),
        }
    }
    None
}

fn guide_indents(text: &Rope, lines: Range<usize>) -> Vec<usize> {
    let n = text.len_lines();
    let lines = lines.start.min(n)..lines.end.min(n);
    let own: Vec<Option<usize>> = lines.clone().map(|i| indent_of(text.line(i))).collect();
    let mut above = (lines.start.saturating_sub(SCAN_LINES)..lines.start)
        .rev()
        .find_map(|i| indent_of(text.line(i)));
    let mut below =
        (lines.end..n.min(lines.end + SCAN_LINES)).find_map(|i| indent_of(text.line(i)));
    let mut up = Vec::with_capacity(own.len());
    for i in &own {
        above = i.or(above);
        up.push(above);
    }
    let mut out = vec![0; own.len()];
    for (ix, i) in own.iter().enumerate().rev() {
        below = i.or(below);
        out[ix] = i.unwrap_or_else(|| up[ix].unwrap_or(0).min(below.unwrap_or(0)));
    }
    out
}

pub fn guide_levels(text: &Rope, lines: Range<usize>, unit: usize) -> Vec<usize> {
    let unit = unit.max(1);
    guide_indents(text, lines)
        .into_iter()
        .map(|i| i / unit)
        .collect()
}

pub fn active_guide(text: &Rope, line: usize, unit: usize) -> Option<(usize, Range<usize>)> {
    let n = text.len_lines();
    if line >= n {
        return None;
    }
    let unit = unit.max(1);
    let lo = line.saturating_sub(SCAN_LINES);
    let hi = n.min(line + 1 + SCAN_LINES);
    let indents = guide_indents(text, lo..hi);
    let at = |i: usize| indents[i - lo];
    let here = at(line);
    let opens = line + 1 < hi && at(line + 1) > here && indent_of(text.line(line)).is_some();
    let indent = if opens { at(line + 1) } else { here };
    let level = indent / unit;
    if level == 0 {
        return None;
    }
    let inside = |i: usize| at(i) >= level * unit;
    let first_in = if opens { line + 1 } else { line };
    let start = (lo..first_in)
        .rev()
        .find(|i| !inside(*i))
        .map_or(lo, |i| i + 1);
    let end = (first_in..hi).find(|i| !inside(*i)).unwrap_or(hi);
    Some((level, start..end))
}

pub(crate) fn matching_bracket(text: &Rope, pos: usize) -> Option<(usize, usize)> {
    let len = text.len_chars();
    let at = |i: usize| (i < len).then(|| text.char(i));
    let pick = [Some(pos), pos.checked_sub(1)]
        .into_iter()
        .flatten()
        .find(|i| at(*i).is_some_and(|c| "()[]{}".contains(c)))?;
    let c = text.char(pick);
    let (open, close, forward) = match c {
        '(' => ('(', ')', true),
        '[' => ('[', ']', true),
        '{' => ('{', '}', true),
        ')' => ('(', ')', false),
        ']' => ('[', ']', false),
        _ => ('{', '}', false),
    };
    let mut depth = 0usize;
    if forward {
        for (i, ch) in text.chars_at(pick).enumerate().take(SCAN_CHARS) {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth -= 1;
                if depth == 0 {
                    return Some((pick, pick + i));
                }
            }
        }
    } else {
        let mut chars = text.chars_at(pick + 1);
        for i in 0..SCAN_CHARS.min(pick + 1) {
            let ch = chars.prev()?;
            if ch == close {
                depth += 1;
            } else if ch == open {
                depth -= 1;
                if depth == 0 {
                    return Some((pick - i, pick));
                }
            }
        }
    }
    None
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub(crate) fn word_at(text: &Rope, pos: usize) -> Range<usize> {
    let len = text.len_chars();
    let pos = pos.min(len);
    let class = |c: char| {
        if is_word(c) {
            1
        } else if c.is_whitespace() {
            0
        } else {
            2
        }
    };
    let here = if pos < len {
        Some(text.char(pos))
    } else {
        None
    };
    let before = pos.checked_sub(1).map(|i| text.char(i));
    let Some(k) = here
        .map(class)
        .filter(|k| *k != 0)
        .or_else(|| before.map(class).filter(|k| *k != 0))
    else {
        return pos..pos;
    };
    let mut start = pos;
    while start > 0 && class(text.char(start - 1)) == k {
        start -= 1;
    }
    let mut end = pos;
    while end < len && class(text.char(end)) == k {
        end += 1;
    }
    start..end
}

pub(crate) fn word_boundary(text: &Rope, pos: usize, forward: bool) -> usize {
    let len = text.len_chars();
    let mut p = pos.min(len);
    if forward {
        while p < len && !is_word(text.char(p)) {
            p += 1;
        }
        while p < len && is_word(text.char(p)) {
            p += 1;
        }
    } else {
        while p > 0 && !is_word(text.char(p - 1)) {
            p -= 1;
        }
        while p > 0 && is_word(text.char(p - 1)) {
            p -= 1;
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_and_columns_follow_tabs_and_wide_characters() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('ž'), 1);
        assert_eq!(char_width('日'), 2);
        assert_eq!(char_width('\u{301}'), 0);
        let r = Rope::from_str("\tab\tž日x\n");
        let line = r.line(0);
        let cols: Vec<usize> = (0..=8).map(|i| display_col(line, i)).collect();
        assert_eq!(cols, [0, 4, 5, 6, 8, 9, 11, 12, 13]);
        assert_eq!(char_at_col(line, 0), 0);
        assert_eq!(char_at_col(line, 1), 0);
        assert_eq!(char_at_col(line, 3), 1);
        assert_eq!(char_at_col(line, 4), 1);
        assert_eq!(char_at_col(line, 10), 5);
        assert_eq!(char_at_col(line, 11), 6);
        assert_eq!(char_at_col(line, 99), 7);
        let last = Rope::from_str("ab");
        assert_eq!(char_at_col(last.line(0), 99), 2);
    }

    #[test]
    fn a_visible_piece_reads_only_what_is_shown() {
        let sp = |r: Range<usize>| Span { range: r, class: 1 };
        let r = Rope::from_str("ab\tcdefgh\n");
        let (start, col0, text, spans) = visible_piece(r.line(0), &[sp(1..5)], 0, 6);
        assert_eq!((start, col0, text.as_str()), (0, 0, "ab\tcd"));
        assert_eq!(spans, [sp(1..5)]);
        let (start, col0, text, spans) = visible_piece(r.line(0), &[sp(1..5), sp(7..9)], 3, 3);
        assert_eq!((start, col0, text.as_str()), (2, 2, "\tcd"));
        assert_eq!(spans, [sp(0..3)], "the second span is past the piece");
        let (start, _, text, spans) = visible_piece(r.line(0), &[sp(0..2)], 50, 5);
        assert_eq!((start, text.as_str(), spans.len()), (10, "", 0));
        let long = Rope::from_str(&"x".repeat(1_000_000));
        let (start, col0, text, _) = visible_piece(long.line(0), &[], 10, 80);
        assert_eq!((start, col0, text.len()), (10, 10, 80));
        let (shown, _) = display_line_at("\tx", &[], 2);
        assert_eq!(shown, "  x");
    }

    #[test]
    fn a_row_piece_is_its_chars_with_the_spans_on_them() {
        let sp = |r: Range<usize>| Span { range: r, class: 1 };
        let r = Rope::from_str("ž bb cc\n");
        let (text, spans) = row_piece(r.line(0), &[sp(0..4), sp(5..9)], 2, 5);
        assert_eq!(text, "bb ");
        assert_eq!(spans, [sp(0..1), sp(2..3)]);
        let (text, spans) = row_piece(r.line(0), &[sp(0..2)], 5, 99);
        assert_eq!((text.as_str(), spans.len()), ("cc\n", 0), "clamped");
        assert_eq!(row_piece(r.line(0), &[], 9, 3).0, "", "past the end");
    }

    #[test]
    fn a_display_line_expands_tabs_and_moves_spans() {
        let spans = [
            Span {
                range: 0..1,
                class: 1,
            },
            Span {
                range: 1..3,
                class: 2,
            },
            Span {
                range: 4..9,
                class: 3,
            },
        ];
        let (text, moved) = display_line("\tfn\tž\n", &spans);
        assert_eq!(text, "    fn  ž");
        assert_eq!(
            moved,
            vec![
                Span {
                    range: 0..4,
                    class: 1
                },
                Span {
                    range: 4..6,
                    class: 2
                },
                Span {
                    range: 8..10,
                    class: 3
                },
            ]
        );
        let (plain, none) = display_line("x", &[]);
        assert_eq!((plain.as_str(), none.len()), ("x", 0));
        let (_, dropped) = display_line(
            "ab",
            &[Span {
                range: 5..6,
                class: 0,
            }],
        );
        assert!(dropped.is_empty());
    }

    type Guide = Option<(usize, Range<usize>)>;

    const BLOCKS: &str =
        "impl Bus {\n    fn a() {\n        x;\n\n        y;\n    }\n\n    fn b() {}\n}\n";

    #[test]
    fn guide_levels_follow_indentation_through_blank_lines() {
        let r = Rope::from_str(BLOCKS);
        assert_eq!(
            guide_levels(&r, 0..r.len_lines(), 4),
            [0, 1, 2, 2, 2, 1, 1, 1, 0, 0]
        );
        assert_eq!(guide_levels(&r, 2..4, 4), [2, 2]);
        assert!(guide_levels(&r, 50..60, 4).is_empty());
        assert_eq!(guide_levels(&Rope::from_str("\tx\n"), 0..1, 4), [1]);
        assert_eq!(guide_levels(&Rope::from_str("  x\n"), 0..1, 0), [2]);
    }

    #[test]
    fn the_active_guide_is_the_block_holding_the_cursor() {
        let r = Rope::from_str(BLOCKS);
        let cases: &[(usize, Guide)] = &[
            (2, Some((2, 2..5))),
            (3, Some((2, 2..5))),
            (1, Some((2, 2..5))),
            (5, Some((1, 1..8))),
            (0, Some((1, 1..8))),
            (8, None),
            (99, None),
        ];
        for (line, want) in cases {
            assert_eq!(active_guide(&r, *line, 4), *want, "line {line}");
        }
    }

    #[test]
    fn long_blank_runs_and_huge_blocks_are_looked_at_within_the_scan() {
        let text = format!("x\n    a\n{}    b\n", "\n".repeat(50_000));
        let r = Rope::from_str(&text);
        let t = std::time::Instant::now();
        assert_eq!(
            guide_levels(&r, 20_000..20_060, 4),
            vec![0; 60],
            "too far from both"
        );
        assert_eq!(
            guide_levels(&r, 2..4, 4),
            [0, 0],
            "nothing below within reach"
        );
        assert_eq!(guide_levels(&r, 1..2, 4), [1]);
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
        let deep = format!("f {{\n{}}}\n", "    x;\n".repeat(5_000));
        let r = Rope::from_str(&deep);
        let (level, lines) = active_guide(&r, 2_500, 4).unwrap();
        assert_eq!(level, 1);
        assert_eq!(lines, 500..4_501);
    }

    #[test]
    fn brackets_match_by_nesting_either_side_of_the_cursor() {
        let r = Rope::from_str("f(a[1], {b}) )");
        let cases: &[(usize, Option<(usize, usize)>)] = &[
            (1, Some((1, 11))),
            (2, Some((1, 11))),
            (3, Some((3, 5))),
            (6, Some((3, 5))),
            (8, Some((8, 10))),
            (11, Some((1, 11))),
            (12, Some((1, 11))),
            (0, None),
            (13, None),
            (14, None),
            (99, None),
        ];
        for (pos, want) in cases {
            assert_eq!(matching_bracket(&r, *pos), *want, "at {pos}");
        }
        assert_eq!(matching_bracket(&Rope::from_str("(("), 0), None);
    }

    #[test]
    fn words_and_word_motions() {
        let r = Rope::from_str("let šľóŵó_1 = a.b;  ");
        assert_eq!(word_at(&r, 5), 4..11);
        assert_eq!(word_at(&r, 11), 4..11, "right after a word");
        assert_eq!(word_at(&r, 3), 0..3, "on the space after `let`");
        assert_eq!(word_at(&r, 12), 12..13, "punctuation is its own run");
        assert_eq!(word_at(&r, 19), 19..19, "whitespace");
        assert_eq!(word_at(&r, 99), 20..20);
        assert_eq!(word_boundary(&r, 0, true), 3);
        assert_eq!(word_boundary(&r, 3, true), 11);
        assert_eq!(word_boundary(&r, 11, false), 4);
        assert_eq!(word_boundary(&r, 4, false), 0);
        assert_eq!(word_boundary(&r, 18, true), 20);
        assert_eq!(word_boundary(&r, 0, false), 0);
    }
}
