use crate::theme;
use crate::views::repo::model::{Block, Inline, Item, parse_chat};
use crate::views::repo::preview_view::marker;

use super::prose::Fit;
use super::{Row, Tone};

const MIN_COLS: usize = 8;
const MIN_CELL: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seg {
    pub(crate) text: String,
    pub(crate) color: Option<u32>,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) strike: bool,
    pub(crate) code: bool,
    pub(crate) mono: bool,
    pub(crate) pill: Option<Pill>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pill {
    Kind(u32),
    File,
}

impl Seg {
    fn plain(text: impl Into<String>) -> Seg {
        Seg {
            text: text.into(),
            ..Seg::default()
        }
    }

    fn muted(text: impl Into<String>) -> Seg {
        Seg {
            color: Some(theme::TEXT_MUTED),
            ..Seg::plain(text)
        }
    }

    fn same_style(&self, other: &Seg) -> bool {
        (
            self.color,
            self.bold,
            self.italic,
            self.strike,
            self.code,
            self.mono,
        ) == (
            other.color,
            other.bold,
            other.italic,
            other.strike,
            other.code,
            other.mono,
        )
    }
}

#[cfg(test)]
pub(crate) fn rows(text: &str, tone: Tone, indent: usize, cols: usize) -> Vec<Row> {
    rows_fit(text, tone, indent, cols, None)
}

pub(super) fn rows_fit(
    text: &str,
    tone: Tone,
    indent: usize,
    cols: usize,
    fit: Option<&Fit>,
) -> Vec<Row> {
    let doc = parse_chat(text);
    let mut out = Out {
        rows: Vec::new(),
        tone,
        cols,
        strong: (tone == Tone::Plain).then_some(theme::TEXT_STRONG),
        fit: fit.copied(),
    };
    let lead: Vec<Seg> = (indent > 0)
        .then(|| Seg::plain(" ".repeat(indent)))
        .into_iter()
        .collect();
    out.blocks(&doc.blocks, &lead, &lead, true);
    if doc.truncated {
        out.line(&lead, vec![Seg::muted("… text cut")], false);
    }
    if out.rows.is_empty() {
        out.line(&lead, Vec::new(), false);
    }
    out.rows
}

struct Out {
    rows: Vec<Row>,
    tone: Tone,
    cols: usize,
    strong: Option<u32>,
    fit: Option<Fit>,
}

impl Out {
    fn room(&self, lead: &[Seg]) -> usize {
        self.cols.saturating_sub(width(lead)).max(MIN_COLS)
    }

    fn line(&mut self, lead: &[Seg], segs: Vec<Seg>, code: bool) {
        self.push(lead, segs, code, false);
    }

    fn push(&mut self, lead: &[Seg], segs: Vec<Seg>, code: bool, cont: bool) {
        let mut all = lead.to_vec();
        all.extend(segs);
        self.rows.push(Row::Md {
            segs: all,
            tone: self.tone,
            code,
            cont: cont.then(|| width(lead)),
        });
    }

    fn wrapped(&mut self, first: &[Seg], rest: &[Seg], segs: &[Seg], code: bool) {
        let room = self.room(first).min(self.room(rest));
        let lines = match self.fit.filter(|_| !code) {
            Some(fit) => wrap_fit(segs, &fit, fit.px(room)),
            None => wrap_segs(segs, room),
        };
        for (ix, (line, cont)) in lines.into_iter().enumerate() {
            self.push(if ix == 0 { first } else { rest }, line, code, cont);
        }
    }

    fn blocks(&mut self, bs: &[Block], first: &[Seg], rest: &[Seg], gap: bool) {
        for (ix, b) in bs.iter().enumerate() {
            if ix > 0 && gap {
                self.line(rest, Vec::new(), false);
            }
            self.block(b, if ix == 0 { first } else { rest }, rest);
        }
    }

    fn block(&mut self, b: &Block, first: &[Seg], rest: &[Seg]) {
        match b {
            Block::Heading(_, runs) => {
                let segs = inline(runs, true, self.strong);
                self.wrapped(first, rest, &segs, false);
            }
            Block::Para(runs) => {
                let segs = inline(runs, false, self.strong);
                self.wrapped(first, rest, &segs, false);
            }
            Block::Code { lines, .. } => {
                for (ix, line) in lines.iter().enumerate() {
                    let segs: Vec<Seg> = line
                        .iter()
                        .map(|(t, c)| Seg {
                            color: Some(*c),
                            ..Seg::plain(t.as_str())
                        })
                        .collect();
                    self.wrapped(if ix == 0 { first } else { rest }, rest, &segs, true);
                }
            }
            Block::List { start, items } => self.list(*start, items, first, rest),
            Block::Quote(bs) => {
                let bar = |lead: &[Seg]| {
                    let mut v = lead.to_vec();
                    v.push(Seg::muted("│ "));
                    v
                };
                self.blocks(bs, &bar(first), &bar(rest), true);
            }
            Block::Rule => {
                let w = self.room(first);
                self.line(first, mono(vec![Seg::muted("─".repeat(w))]), false);
            }
            Block::Table { head, rows, .. } => self.table(head, rows, first, rest),
        }
    }

    fn list(&mut self, start: Option<u64>, items: &[Item], first: &[Seg], rest: &[Seg]) {
        for (ix, item) in items.iter().enumerate() {
            let mark = format!("{} ", marker(item.task, start, ix));
            let lead = if ix == 0 { first } else { rest };
            let mut head = lead.to_vec();
            head.push(Seg::muted(mark.as_str()));
            let mut hang = rest.to_vec();
            hang.push(Seg::plain(" ".repeat(mark.chars().count())));
            if item.blocks.is_empty() {
                self.line(&head, Vec::new(), false);
            }
            self.blocks(&item.blocks, &head, &hang, false);
        }
    }

    fn table(&mut self, head: &[Inline], body: &[Vec<Inline>], first: &[Seg], rest: &[Seg]) {
        let n = std::iter::once(head)
            .chain(body.iter().map(Vec::as_slice))
            .map(<[Inline]>::len)
            .max()
            .unwrap_or(0);
        if n == 0 {
            return;
        }
        let cells = |row: &[Inline], bold: bool| -> Vec<Vec<Seg>> {
            (0..n)
                .map(|c| {
                    row.get(c)
                        .map_or_else(Vec::new, |r| inline(r, bold, self.strong))
                })
                .map(|segs| flat(&segs))
                .collect()
        };
        let head = cells(head, true);
        let body: Vec<_> = body.iter().map(|r| cells(r, false)).collect();
        let mut widths = vec![0; n];
        for row in std::iter::once(&head).chain(&body) {
            for (w, cell) in widths.iter_mut().zip(row) {
                *w = (*w).max(width(cell));
            }
        }
        let room = self.room(first).min(self.room(rest));
        let seps = 3 * (n - 1);
        while widths.iter().sum::<usize>() + seps > room {
            match widths.iter_mut().filter(|w| **w > MIN_CELL).max() {
                Some(w) => *w -= 1,
                None => break,
            }
        }
        let rule = widths
            .iter()
            .map(|w| "─".repeat(*w))
            .collect::<Vec<_>>()
            .join("─┼─");
        let mut lead = first;
        for (ix, row) in std::iter::once(&head).chain(&body).enumerate() {
            let wrapped: Vec<Vec<Vec<Seg>>> = row
                .iter()
                .zip(&widths)
                .map(|(cell, w)| wrap_cell(cell, *w))
                .collect();
            let tall = wrapped.iter().map(Vec::len).max().unwrap_or(1);
            for k in 0..tall {
                let mut line = Vec::new();
                for (c, (lines, w)) in wrapped.iter().zip(&widths).enumerate() {
                    if c > 0 {
                        line.push(Seg::muted(" │ "));
                    }
                    let part = lines.get(k).map_or(&[][..], Vec::as_slice);
                    line.extend(pad(part, *w));
                }
                self.line(lead, mono(line), false);
                lead = rest;
            }
            if ix == 0 {
                self.line(rest, mono(vec![Seg::muted(rule.as_str())]), false);
            }
        }
    }
}

fn width(segs: &[Seg]) -> usize {
    segs.iter().map(|s| s.text.chars().count()).sum()
}

fn flat(segs: &[Seg]) -> Vec<Seg> {
    segs.iter()
        .map(|s| Seg {
            text: s.text.replace('\n', " "),
            ..s.clone()
        })
        .collect()
}

fn pad(segs: &[Seg], w: usize) -> Vec<Seg> {
    let mut out = segs.to_vec();
    out.push(Seg::plain(" ".repeat(w.saturating_sub(width(segs)))));
    out
}

fn wrap_cell(segs: &[Seg], w: usize) -> Vec<Vec<Seg>> {
    let w = w.max(1);
    let chars: Vec<(char, usize)> = segs
        .iter()
        .enumerate()
        .flat_map(|(ix, s)| s.text.chars().map(move |c| (c, ix)))
        .collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let end = (at + w).min(chars.len());
        let cut = if end == chars.len() {
            end
        } else {
            chars[at..end]
                .iter()
                .rposition(|(c, _)| *c == ' ')
                .filter(|p| *p > 0)
                .map_or(end, |p| at + p + 1)
        };
        out.push(regroup(segs, &chars[at..cut]));
        at = cut;
    }
    if out.is_empty() {
        out.push(Vec::new());
    }
    out
}

fn inline(runs: &Inline, bold: bool, strong: Option<u32>) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    for (ix, r) in runs.iter().enumerate() {
        let color = match (&r.link, r.strong || bold) {
            (Some(_), _) => Some(theme::ACCENT),
            (None, true) => strong,
            (None, false) => None,
        };
        out.push(Seg {
            text: r.text.replace('\t', "    "),
            color,
            bold: r.strong || bold,
            italic: r.emph,
            strike: r.strike,
            code: r.code,
            mono: false,
            pill: None,
        });
        let ends = runs.get(ix + 1).is_none_or(|n| n.link != r.link);
        if let Some(url) = &r.link
            && ends
            && !link_text(runs, ix).eq(url)
        {
            out.push(Seg::muted(format!(" ({url})")));
        }
    }
    out
}

fn link_text(runs: &Inline, ix: usize) -> String {
    let link = &runs[ix].link;
    let from = runs[..=ix]
        .iter()
        .rposition(|r| r.link != *link)
        .map_or(0, |p| p + 1);
    runs[from..=ix].iter().map(|r| r.text.as_str()).collect()
}

fn mono(segs: Vec<Seg>) -> Vec<Seg> {
    segs.into_iter().map(|s| Seg { mono: true, ..s }).collect()
}

pub(super) fn wrap_fit(segs: &[Seg], fit: &Fit, room: f32) -> Vec<(Vec<Seg>, bool)> {
    let mut lines: Vec<Vec<(char, usize)>> = vec![Vec::new()];
    for (ix, s) in segs.iter().enumerate() {
        for c in s.text.chars() {
            match c {
                '\n' => lines.push(Vec::new()),
                '\r' => {}
                c => {
                    if let Some(line) = lines.last_mut() {
                        line.push((c, ix));
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for chars in lines {
        if chars.is_empty() {
            out.push((Vec::new(), false));
            continue;
        }
        let mut at = 0;
        while at < chars.len() {
            let n = super::prose::cut(fit, segs, &chars[at..], room).max(1);
            out.push((regroup(segs, &chars[at..at + n]), at > 0));
            at += n;
        }
    }
    out
}

pub(super) fn wrap_segs(segs: &[Seg], cols: usize) -> Vec<(Vec<Seg>, bool)> {
    let cols = cols.max(MIN_COLS);
    let mut lines: Vec<Vec<(char, usize)>> = vec![Vec::new()];
    for (ix, s) in segs.iter().enumerate() {
        for c in s.text.chars() {
            match c {
                '\n' => lines.push(Vec::new()),
                '\r' => {}
                c => {
                    if let Some(line) = lines.last_mut() {
                        line.push((c, ix));
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for chars in lines {
        if chars.is_empty() {
            out.push((Vec::new(), false));
            continue;
        }
        let mut at = 0;
        while at < chars.len() {
            let end = (at + cols).min(chars.len());
            let cut = if end == chars.len() {
                end
            } else {
                chars[at..end]
                    .iter()
                    .rposition(|(c, _)| *c == ' ')
                    .map_or(end, |p| at + p + 1)
            };
            out.push((regroup(segs, &chars[at..cut]), at > 0));
            at = cut;
        }
    }
    out
}

fn regroup(segs: &[Seg], chars: &[(char, usize)]) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    for &(c, ix) in chars {
        match out.last_mut() {
            Some(last) if last.same_style(&segs[ix]) => last.text.push(c),
            _ => out.push(Seg {
                text: c.to_string(),
                ..segs[ix].clone()
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests;
