use std::collections::HashMap;

use ropey::{Rope, RopeSlice};

use super::folds::Folds;
use super::layout::advance;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wrap {
    #[default]
    None,
    Cols(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub line: usize,
    pub sub: usize,
    pub start: usize,
    pub end: usize,
    pub start_col: usize,
    pub indent: usize,
    pub last: bool,
}

impl Row {
    pub fn left(&self) -> usize {
        self.start_col.saturating_sub(self.indent)
    }

    pub fn holds(&self, ch: usize) -> bool {
        ch >= self.start && (ch < self.end || (self.last && ch == self.end))
    }

    pub fn cursor_end(&self) -> usize {
        if self.last {
            self.end
        } else {
            self.end.saturating_sub(1).max(self.start)
        }
    }
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn break_line(line: RopeSlice<'_>, n: usize, cols: usize) -> Vec<Row> {
    let cols = cols.max(1);
    let (mut indent, mut lead) = (0, 0);
    for c in line.chars().take_while(|c| is_blank(*c)) {
        indent = advance(indent, c);
        lead += 1;
    }
    let hang = if indent * 2 <= cols { indent } else { 0 };
    let row = |sub, start, end, start_col| Row {
        line: n,
        sub,
        start,
        end,
        start_col,
        indent: if sub == 0 { 0 } else { hang },
        last: false,
    };
    let mut out = Vec::new();
    let (mut start, mut start_col, mut width) = (0, 0, cols);
    let mut cand: Option<(usize, usize)> = None;
    let (mut col, mut prev_blank, mut ix) = (0, false, 0);
    for c in line.chars() {
        if c == '\n' {
            break;
        }
        let blank = is_blank(c);
        if !blank && prev_blank && ix > lead {
            cand = Some((ix, col));
        }
        let next = advance(col, c);
        while !blank && next - start_col > width && ix > start {
            let (b, b_col) = cand.filter(|(b, _)| *b > start).unwrap_or((ix, col));
            out.push(row(out.len(), start, b, start_col));
            (start, start_col, width, cand) = (b, b_col, cols - hang, None);
        }
        prev_blank = blank;
        col = next;
        ix += 1;
    }
    let mut last = row(out.len(), start, ix, start_col);
    last.last = true;
    out.push(last);
    out
}

pub(crate) fn line_rows(text: &Rope, line: usize, wrap: Wrap) -> Vec<Row> {
    let slice = text.line(line.min(text.len_lines().saturating_sub(1)));
    match wrap {
        Wrap::Cols(cols) => break_line(slice, line, cols),
        Wrap::None => {
            let n = slice.len_chars();
            let end = n - usize::from(n > 0 && slice.char(n - 1) == '\n');
            vec![Row {
                line,
                sub: 0,
                start: 0,
                end,
                start_col: 0,
                indent: 0,
                last: true,
            }]
        }
    }
}

pub(crate) fn row_of(text: &Rope, line: usize, ch: usize, wrap: Wrap) -> Row {
    let rows = line_rows(text, line, wrap);
    let last = rows[rows.len() - 1];
    rows.into_iter().find(|r| r.holds(ch)).unwrap_or(last)
}

pub(crate) fn rows_from(
    text: &Rope,
    folds: &Folds,
    at: (usize, usize),
    n: usize,
    wrap: Wrap,
) -> Vec<Row> {
    RowCache::default().rows_from(text, folds, (0, 0), at, n, wrap)
}

const CACHE_LINES: usize = 4_096;

#[derive(Debug, Default)]
pub struct RowCache {
    key: Option<((u64, u64), Wrap)>,
    lines: HashMap<usize, Vec<Row>>,
    misses: usize,
}

impl RowCache {
    pub fn misses(&self) -> usize {
        self.misses
    }

    fn rekey(&mut self, key: (u64, u64), wrap: Wrap) {
        if self.key != Some((key, wrap)) {
            self.key = Some((key, wrap));
            self.lines.clear();
        }
    }

    fn line(&mut self, text: &Rope, line: usize, wrap: Wrap) -> &[Row] {
        if !self.lines.contains_key(&line) {
            if self.lines.len() >= CACHE_LINES {
                self.lines.clear();
            }
            self.misses += 1;
            self.lines.insert(line, line_rows(text, line, wrap));
        }
        &self.lines[&line]
    }

    pub(crate) fn rows_from(
        &mut self,
        text: &Rope,
        folds: &Folds,
        key: (u64, u64),
        (top, sub): (usize, usize),
        n: usize,
        wrap: Wrap,
    ) -> Vec<Row> {
        self.rekey(key, wrap);
        let total = text.len_lines();
        let shown = folds.visible_line(top.min(total.saturating_sub(1)));
        let sub = if shown == top { sub } else { 0 };
        let mut out = Vec::with_capacity(n);
        for line in folds.visible_rows(shown, n, total) {
            let rows = self.line(text, line, wrap);
            let skip = if line == shown {
                sub.min(rows.len() - 1)
            } else {
                0
            };
            let room = n - out.len();
            out.extend(rows.iter().skip(skip).take(room));
            if out.len() >= n {
                break;
            }
        }
        out
    }

    pub(crate) fn step(
        &mut self,
        text: &Rope,
        folds: &Folds,
        key: (u64, u64),
        at: (usize, usize),
        delta: i64,
        wrap: Wrap,
    ) -> (usize, usize) {
        self.rekey(key, wrap);
        step_by(folds, text.len_lines(), at, delta, |l| {
            self.line(text, l, wrap).len()
        })
    }
}

pub(crate) fn step(
    text: &Rope,
    folds: &Folds,
    at: (usize, usize),
    delta: i64,
    wrap: Wrap,
) -> (usize, usize) {
    step_by(folds, text.len_lines(), at, delta, |l| {
        line_rows(text, l, wrap).len()
    })
}

fn step_by(
    folds: &Folds,
    total: usize,
    (line, sub): (usize, usize),
    delta: i64,
    mut count: impl FnMut(usize) -> usize,
) -> (usize, usize) {
    let mut at = folds.visible_line(line.min(total.saturating_sub(1)));
    let mut n = count(at);
    let mut sub = if at == line { sub.min(n - 1) } else { 0 };
    for _ in 0..delta.unsigned_abs() {
        if delta > 0 {
            if sub + 1 < n {
                sub += 1;
                continue;
            }
            let next = folds.step(at, 1, total);
            if next == at {
                break;
            }
            (at, n, sub) = (next, count(next), 0);
        } else {
            if sub > 0 {
                sub -= 1;
                continue;
            }
            let prev = folds.step(at, -1, total);
            if prev == at {
                break;
            }
            n = count(prev);
            (at, sub) = (prev, n - 1);
        }
    }
    (at, sub)
}

pub(crate) fn rows_between(
    text: &Rope,
    folds: &Folds,
    a: (usize, usize),
    b: (usize, usize),
    wrap: Wrap,
    cap: usize,
) -> usize {
    if b <= a {
        return 0;
    }
    let total = text.len_lines();
    let mut at = folds.visible_line(a.0.min(total.saturating_sub(1)));
    let mut sub = if at == a.0 { a.1 } else { 0 };
    let mut count = 0;
    loop {
        if at >= b.0 {
            let tail = if at == b.0 {
                b.1.saturating_sub(sub)
            } else {
                0
            };
            return count + tail;
        }
        count += line_rows(text, at, wrap).len().saturating_sub(sub);
        sub = 0;
        let next = folds.step(at, 1, total);
        if count >= cap || next == at {
            return count;
        }
        at = next;
    }
}

#[cfg(test)]
mod tests;
