use std::sync::{Arc, Weak};

use iced::widget::{Stack, container, space};
use iced::{Element, Length};
use mono_git::parse::diff::LineKind;

use super::super::diff::{self, DiffDoc, HLine, Mode, Prefix, Shown};
use super::super::{Msg, RepoView};
use super::{Ctx, Drawn, LINE_REL, code_pad, code_width, drawn_text, line_tints};
use crate::theme::Look;
use crate::views::repo::chrome::mono_width;
use crate::widgets::virtual_list::{px, rows_in};

#[derive(Debug, Default)]
pub(crate) struct Wraps {
    key: Option<(Weak<DiffDoc>, Mode, usize)>,
    pub(super) cols: usize,
    rows: Vec<(usize, usize)>,
}

impl Wraps {
    pub(super) fn of(&self, doc: &Arc<DiffDoc>, mode: Mode) -> bool {
        self.key
            .as_ref()
            .is_some_and(|(d, m, _)| *m == mode && std::ptr::eq(d.as_ptr(), Arc::as_ptr(doc)))
    }

    pub(super) fn lines(&self, r: usize) -> usize {
        match self.rows.binary_search_by_key(&r, |(row, _)| *row) {
            Ok(k) => self.rows[k].1,
            Err(_) => 1,
        }
    }
}

pub(super) fn line_h(l: Look) -> f32 {
    l.mono * LINE_REL
}

pub(super) fn tall(l: Look, k: usize) -> f32 {
    l.row_h() + px(k.saturating_sub(1), line_h(l))
}

pub(super) fn wrap_cols(l: Look, width: f32, mode: Mode) -> usize {
    let advance = mono_width("0", l.mono).max(1.0);
    rows_in(code_width(l, width, mode), advance, f32::floor).max(1)
}

impl RepoView {
    pub(in crate::views::repo) fn refresh_wraps(&mut self) {
        let m = &self.model;
        let (Some(doc), Some(width), true) = (
            m.diff_state.diff.get(),
            self.lists.diff.width(),
            m.diff_state.wraps(),
        ) else {
            self.diff_pane.wraps = Wraps::default();
            return;
        };
        let mode = m.diff_state.mode();
        let cols = wrap_cols(self.look, width, mode);
        if self.diff_pane.wraps.of(doc, mode) && self.diff_pane.wraps.cols == cols {
            return;
        }
        self.diff_pane.wraps = Wraps {
            key: Some((Arc::downgrade(doc), mode, cols)),
            cols,
            rows: doc.wraps(mode, cols, Look::WRAP_LINES),
        };
    }

    pub(in crate::views::repo) fn wrap_extras(&self, shown: &Shown) -> Vec<(usize, f32)> {
        let m = &self.model;
        let live = m
            .diff_state
            .diff
            .get()
            .is_some_and(|d| self.diff_pane.wraps.of(d, m.diff_state.mode()));
        if !live || !m.diff_state.wraps() {
            return Vec::new();
        }
        let l = self.look;
        self.diff_pane
            .wraps
            .rows
            .iter()
            .filter_map(|&(row, k)| Some((shown.position(row)?, tall(l, k))))
            .collect()
    }
}

pub(in crate::views::repo) fn merged(
    a: Vec<(usize, f32)>,
    b: Vec<(usize, f32)>,
) -> Vec<(usize, f32)> {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut a, mut b) = (a.into_iter().peekable(), b.into_iter().peekable());
    while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
        let next = if x.0 <= y.0 { a.next() } else { b.next() };
        out.extend(next);
    }
    out.extend(a);
    out.extend(b);
    out
}

#[derive(Debug, PartialEq)]
struct Plan {
    lines: usize,
    last: usize,
    tail: Option<String>,
}

fn plan(line: &HLine, cols: usize, cap: usize) -> Plan {
    let cols = cols.max(1);
    let chars = line.text.chars().count();
    let tail = diff::tail(line);
    let n = tail.as_ref().map_or(0, |t| t.chars().count());
    let lines = diff::parts(chars, n, cols);
    let cap = cap.max(2);
    if lines <= cap {
        let last = chars.saturating_sub((lines - 1) * cols).min(cols);
        return Plan { lines, last, tail };
    }
    let total = chars + line.cut;
    let room = diff::marker(total).chars().count() + 2;
    let last = cols.saturating_sub(room);
    let shown = (cap - 1) * cols + last;
    let tail = Some(format!("  {}", diff::marker(total - shown)));
    Plan {
        lines: cap,
        last,
        tail,
    }
}

fn part<'a>(c: Ctx<'a>, ix: usize, kind: LineKind, i: usize, p: &Plan) -> Drawn<'a> {
    let line = &c.doc.lines[ix];
    let cols = c.wrap.map_or(1, |w| w.cols);
    let last = i + 1 == p.lines;
    let take = if last { p.last } else { cols };
    let w = Prefix::window(&line.text, i * cols, take);
    let spans = line
        .spans
        .iter()
        .filter_map(|s| {
            let range = w.bytes(&s.range)?;
            Some(crate::highlight::Span { range, ..*s })
        })
        .collect();
    let tints = line_tints(c, ix, kind)
        .into_iter()
        .filter_map(|(r, tone)| Some((w.bytes(&r)?, tone)))
        .collect();
    Drawn {
        text: w.text,
        spans,
        tints,
        tail: if last { p.tail.clone() } else { None },
        cut: false,
        marker: None,
    }
}

fn in_view(l: Look, k: usize, seen: (f32, f32)) -> std::ops::Range<usize> {
    let (pad, h) = ((l.row_h() - line_h(l)) / 2.0, line_h(l));
    let first = rows_in(seen.0 - pad, h, f32::floor).min(k);
    let end = rows_in(seen.1 - pad, h, f32::ceil).min(k);
    first..end.max(first)
}

fn slots(l: Look, k: usize, seen: (f32, f32)) -> usize {
    rows_in(seen.1 - seen.0, line_h(l), f32::ceil)
        .saturating_add(2)
        .min(k)
        .max(1)
}

pub(super) fn code(c: Ctx<'_>, ix: usize, kind: LineKind, k: usize) -> Element<'_, Msg> {
    let l = c.l;
    let cols = c.wrap.map_or(1, |w| w.cols);
    let p = plan(&c.doc.lines[ix], cols, Look::WRAP_LINES);
    let own = p.lines.min(k);
    let n = slots(l, own, c.seen);
    let mut slot: Vec<Element<'_, Msg>> = (0..n).map(|_| space().into()).collect();
    let pad = (l.row_h() - line_h(l)) / 2.0;
    for i in in_view(l, own, c.seen) {
        let d = part(c, ix, kind, i, &p);
        let top = pad + px(i, line_h(l));
        let at = iced::Padding::ZERO.top(top);
        slot[i % n] = container(drawn_text(l, &d)).padding(at).into();
    }
    let stack = Stack::with_children(slot)
        .width(Length::Fill)
        .height(Length::Fill);
    container(stack)
        .padding([0.0, code_pad(l)])
        .width(Length::Fill)
        .height(tall(l, k))
        .clip(true)
        .into()
}

#[cfg(test)]
mod tests;
