use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use iced::alignment::Vertical;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, button, container, row, space, stack};
use iced::{Border, Element, Length, Padding};

use super::Msg;
use super::doc::{Doc, Gutter, Row};
use super::model::{self, Facts, Pane, Selected};
use crate::icons::ui::Ui;
use crate::kit::button::glyph_button;
use crate::kit::row::SCROLLBAR;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::mono_width;
use crate::views::repo::diff_view;
use crate::widgets::virtual_list::{px, rows_in};

pub(super) const LINE_REL: f32 = 1.3;
const HIT_TINT: f32 = 0.32;
const INDENT_EMS: usize = 2;
const DEPTH_MAX: u16 = 12;
const MIN_COLS: usize = 8;
pub(super) const ROW_INSET: f32 = crate::kit::row::PAD / 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Geo {
    room: f32,
    adv: f32,
    indent: f32,
    caret: f32,
    gutter: f32,
}

impl Geo {
    pub(crate) fn new(l: Look, width: Option<f32>, doc: &Doc, changed: bool) -> Self {
        let adv = mono_width("0", l.mono).max(1.0);
        let gutter = if changed {
            diff_view::gutter_width()
        } else {
            0.0
        };
        let caret = if doc.folds { l.icon() + adv } else { 0.0 };
        let room = width.map_or(0.0, |w| {
            (w - SCROLLBAR - 2.0 * ROW_INSET - gutter - caret).max(adv)
        });
        Self {
            room,
            adv,
            indent: adv * px(INDENT_EMS, 1.0),
            caret,
            gutter,
        }
    }

    fn indent_of(&self, depth: u16) -> f32 {
        self.indent * f32::from(depth.min(DEPTH_MAX))
    }

    pub(crate) fn cols(&self, depth: u16) -> Option<usize> {
        if self.room <= 0.0 {
            return None;
        }
        let room = self.room - self.indent_of(depth);
        Some(rows_in(room, self.adv, f32::floor).max(MIN_COLS))
    }

    pub(crate) fn lines(&self, r: &Row) -> usize {
        self.cols(r.depth).map_or(1, |c| r.chars.div_ceil(c).max(1))
    }
}

pub(crate) fn line_h(l: Look) -> f32 {
    l.mono * LINE_REL
}

pub(crate) fn tall(l: Look, k: usize) -> f32 {
    l.row_h() + px(k.saturating_sub(1), line_h(l))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    id: i64,
    pane: Pane,
    docs: usize,
    folds: u64,
    width: Option<u32>,
    mono: u32,
    row: u32,
}

#[derive(Debug, Default)]
pub(crate) struct Laid {
    key: Option<Key>,
    pub(crate) geo: Geo,
    pub(crate) shown: Vec<usize>,
    pub(crate) extra: Vec<(usize, f32)>,
}

impl Laid {
    pub(crate) fn refresh(
        &mut self,
        l: Look,
        s: Option<&Selected>,
        pane: Pane,
        width: Option<f32>,
    ) {
        let Some((s, f)) = s.and_then(|s| Some((s, s.facts()?))) else {
            *self = Self::default();
            return;
        };
        let key = Key {
            id: s.id,
            pane,
            docs: Arc::as_ptr(&f.docs) as usize,
            folds: s.folds,
            width: width.map(f32::to_bits),
            mono: l.mono.to_bits(),
            row: l.row_h().to_bits(),
        };
        if self.key == Some(key) {
            return;
        }
        *self = lay(l, f, &s.folded[pane.ix()], pane, width);
        self.key = Some(key);
    }
}

pub(crate) fn lay(
    l: Look,
    f: &Facts,
    folded: &BTreeSet<usize>,
    pane: Pane,
    width: Option<f32>,
) -> Laid {
    let doc = f.doc(pane);
    let geo = Geo::new(l, width, doc, pane == Pane::Changed);
    let shown = doc.shown(folded);
    let extra = shown
        .iter()
        .enumerate()
        .filter_map(|(pos, &r)| {
            let k = geo.lines(&doc.rows[r]);
            (k > 1).then(|| (pos, tall(l, k)))
        })
        .collect();
    Laid {
        key: None,
        geo,
        shown,
        extra,
    }
}

fn tint_layer<'a>(text: &str, tints: &[(Range<usize>, u32)], size: f32) -> Element<'a, Msg> {
    let height = size * LINE_REL;
    let mut layer = row![];
    let mut at = 0.0;
    for (r, tone) in tints {
        let (Some(head), Some(upto)) = (text.get(..r.start), text.get(..r.end)) else {
            continue;
        };
        let x = mono_width(head, size);
        let w = mono_width(upto, size) - x;
        let fill = theme::alpha(*tone, HIT_TINT);
        layer = layer.push(space().width((x - at).max(0.0)));
        layer = layer.push(
            container(space())
                .width(w.max(0.0))
                .height(height)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    ..container::Style::default()
                }),
        );
        at = x + w;
    }
    layer.into()
}

fn cut_to(spans: &[(Range<usize>, u32)], seg: &Range<usize>) -> Vec<(Range<usize>, u32)> {
    spans
        .iter()
        .filter_map(|(r, tone)| {
            let (s, e) = (r.start.max(seg.start), r.end.min(seg.end));
            (s < e).then(|| (s - seg.start..e - seg.start, *tone))
        })
        .collect()
}

pub(crate) fn segments(text: &str, cols: Option<usize>) -> Vec<Range<usize>> {
    let Some(cols) = cols else {
        return std::iter::once(0..text.len()).collect();
    };
    let mut out = Vec::new();
    let mut start = 0;
    for (n, (at, _)) in text.char_indices().enumerate() {
        if n > 0 && n % cols == 0 {
            out.push(start..at);
            start = at;
        }
    }
    out.push(start..text.len());
    out
}

fn visual<'a>(
    l: Look,
    r: &Row,
    seg: &Range<usize>,
    tints: &[(Range<usize>, u32)],
) -> Element<'a, Msg> {
    let h = line_h(l);
    let text = &r.text[seg.clone()];
    let words = r.runs.iter().filter_map(|(run, tone)| {
        let (s, e) = (run.start.max(seg.start), run.end.min(seg.end));
        (s < e).then(|| -> Element<'a, Msg> {
            l.text(r.text[s..e].to_owned())
                .font(theme::mono_font())
                .size(l.mono)
                .line_height(LineHeight::Absolute(h.into()))
                .color(color(*tone))
                .wrapping(Wrapping::None)
                .into()
        })
    });
    let words: Element<'a, Msg> = row(words).height(h).into();
    let tints = cut_to(tints, seg);
    if tints.is_empty() {
        words
    } else {
        stack![tint_layer(text, &tints, l.mono), words].into()
    }
}

pub(crate) fn face<'a>(
    l: Look,
    g: &Geo,
    doc: &'a Doc,
    ix: usize,
    folded: bool,
    fold: Option<Msg>,
) -> Element<'a, Msg> {
    let Some(r) = doc.rows.get(ix) else {
        return space().into();
    };
    if r.gutter == Gutter::Gap {
        return diff_view::rule(l);
    }
    let k = g.lines(r);
    let h = tall(l, k);
    let pad = ((l.row_h() - line_h(l)) / 2.0).max(0.0);
    let tints = r.all_tints();
    let lines: Vec<Element<'a, Msg>> = segments(&r.text, g.cols(r.depth))
        .iter()
        .map(|seg| visual(l, r, seg, &tints))
        .collect();
    let text = container(Column::with_children(lines))
        .padding(Padding::ZERO.top(pad))
        .width(Length::Fill)
        .height(h)
        .clip(true);
    let mut line = row![].height(h);
    let mut bg = None;
    if let Gutter::Line { kind, number } = r.gutter {
        bg = diff_view::line_bg(kind);
        let n = u32::try_from(number).ok();
        line = line
            .push(diff_view::tall_bar(diff_view::bar_tone(kind, false), h))
            .push(
                container(diff_view::number(l, n, diff_view::number_tone(kind)))
                    .height(h)
                    .padding(Padding::ZERO.top(pad)),
            );
    }
    line = line.push(space().width(g.indent_of(r.depth)));
    if g.caret > 0.0 {
        let caret: Element<'a, Msg> = match (r.end, fold) {
            (Some(_), Some(press)) => {
                let icon = if folded {
                    Ui::CaretRight
                } else {
                    Ui::CaretDown
                };
                glyph_button(l, icon, press)
            }
            _ => space().into(),
        };
        line = line.push(
            container(caret)
                .width(g.caret)
                .height(l.row_h())
                .align_y(Vertical::Center),
        );
    }
    line = line.push(text);
    container(line)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: bg.map(Into::into),
            ..container::Style::default()
        })
        .into()
}

pub(crate) fn press_row(
    l: Look,
    face: Element<'_, Msg>,
    picked: bool,
    h: f32,
    press: Msg,
) -> Element<'_, Msg> {
    let fill = picked.then(|| l.selected());
    let raised = l.raised();
    button(container(face).center_y(h).padding([0.0, ROW_INSET]))
        .padding(0)
        .width(Length::Fill)
        .height(h)
        .on_press(press)
        .style(move |_, status| {
            let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let bg = fill.or(hot.then_some(raised));
            button::Style {
                background: bg.map(|c| color(c).into()),
                text_color: color(theme::TEXT),
                border: Border {
                    radius: l.radius_row().into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .into()
}

pub(crate) fn shown_row<'a>(
    l: Look,
    s: &'a Selected,
    f: &'a Facts,
    laid: &Laid,
    pane: Pane,
    pos: usize,
) -> Element<'a, Msg> {
    let Some(&ix) = laid.shown.get(pos) else {
        return space().into();
    };
    let doc = f.doc(pane);
    let folded = s.folded[pane.ix()].contains(&ix);
    let fold = Msg::Model(model::Msg::Fold {
        id: s.id,
        pane,
        row: ix,
    });
    let g = laid.geo;
    let k = doc.rows.get(ix).map_or(1, |r| g.lines(r));
    let picked = s.picked == Some((pane, ix));
    let face = face(l, &g, doc, ix, folded, Some(fold));
    press_row(
        l,
        face,
        picked,
        tall(l, k),
        Msg::Model(model::Msg::Pick(pane, ix)),
    )
}

#[cfg(test)]
mod tests;
