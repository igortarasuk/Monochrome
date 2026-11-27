use ropey::Rope;

use super::layout::advance;
use crate::syntax::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Bar {
    pub col: u16,
    pub len: u16,
    pub class: Option<u16>,
}

pub(crate) const MAX_COLS: usize = 160;

fn class_at(spans: &[Span], at: usize) -> Option<u16> {
    let i = spans.partition_point(|s| s.range.end <= at);
    spans
        .get(i)
        .filter(|s| s.range.start <= at)
        .and_then(|s| u16::try_from(s.class).ok())
}

fn line_bars(line: &str, spans: &[Span]) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::new();
    let mut col = 0;
    let mut open = false;
    for (at, c) in line.char_indices() {
        if col >= MAX_COLS {
            break;
        }
        let next = advance(col, c).min(MAX_COLS);
        if c.is_whitespace() {
            open = false;
        } else {
            let class = class_at(spans, at);
            let start = u16::try_from(col).unwrap_or(u16::MAX);
            let width = u16::try_from(next - col).unwrap_or(1);
            match out.last_mut() {
                Some(b) if open && b.class == class => b.len += width,
                _ => out.push(Bar {
                    col: start,
                    len: width,
                    class,
                }),
            }
            open = true;
        }
        col = next;
    }
    out
}

pub fn minimap_rows(text: &Rope, spans: &[Vec<Span>]) -> Vec<Vec<Bar>> {
    text.lines()
        .enumerate()
        .map(|(i, line)| {
            let line: String = line.chars().take_while(|c| *c != '\n').collect();
            line_bars(&line, spans.get(i).map_or(&[], Vec::as_slice))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{Lang, highlight};

    #[test]
    fn runs_split_at_blanks_and_class_changes() {
        let spans = [
            Span {
                range: 0..3,
                class: 0,
            },
            Span {
                range: 8..9,
                class: 5,
            },
        ];
        let bars = line_bars("let x = 1;", &spans);
        let b = |col, len, class| Bar { col, len, class };
        assert_eq!(
            bars,
            [
                b(0, 3, Some(0)),
                b(4, 1, None),
                b(6, 1, None),
                b(8, 1, Some(5)),
                b(9, 1, None)
            ]
        );
    }

    #[test]
    fn tabs_indent_and_long_lines_stop_at_the_cap() {
        let bars = line_bars("\tx", &[]);
        assert_eq!(bars[0].col, 4, "a tab is four columns");
        let long = "y".repeat(MAX_COLS * 2);
        let bars = line_bars(&long, &[]);
        assert_eq!(bars.len(), 1);
        assert_eq!(usize::from(bars[0].len), MAX_COLS);
        assert!(line_bars("   ", &[]).is_empty(), "a blank line");
    }

    #[test]
    fn every_line_gets_a_row_and_spans_colour_theirs() {
        let src = "fn main() {\n\n    let s = \"a b\";\n}\n";
        let rope = Rope::from_str(src);
        let spans = highlight(Lang::Rust, src);
        let rows = minimap_rows(&rope, &spans);
        assert_eq!(rows.len(), rope.len_lines());
        assert!(rows[1].is_empty());
        assert_eq!(rows[0][0].class, Some(0), "`fn` is a keyword");
        assert_eq!(rows[2][0].col, 4, "the indent is skipped");
        let plain = minimap_rows(&rope, &[]);
        assert!(plain.iter().flatten().all(|b| b.class.is_none()));
        assert_eq!(plain.len(), rows.len());
    }
}
