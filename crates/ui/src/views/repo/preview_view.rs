use iced::alignment::Horizontal;
use iced::font::{Style as FontStyle, Weight};
use iced::widget::text::{Span, Wrapping};
use iced::widget::{column, container, rich_text, row, space, span};
use iced::{Border, Element, Length, Padding};

use super::model::{self, Block, Doc, Inline, Item, MAX_BLOCKS, MdDoc, PreviewMsg};
use super::{Msg, RepoView, error_card, faint};
use crate::theme::{self, Look, color};
use crate::widgets::segmented::{Segment, segmented};

pub(crate) const HEADING_SCALE: [f32; 6] = [1.6, 1.4, 1.2, 1.1, 1.0, 1.0];
pub(crate) const MAX_TEXT_W: f32 = 760.0;
pub(crate) const CELL_PAD: [f32; 2] = [6.0, 10.0];
pub(crate) const CHIP_PAD: [f32; 2] = [2.0, 4.0];
const CODE_BAR: f32 = 4.0;
const THIN: char = '\u{2009}';
pub(crate) const INDENT: f32 = 16.0;
pub(crate) const RULE_W: f32 = 3.0;
pub(crate) const COL_MAX: f32 = 320.0;

static EMPTY: Inline = Vec::new();

pub(crate) fn truncated_line() -> String {
    format!("document truncated at {MAX_BLOCKS} blocks")
}

pub(crate) fn heading_size(l: Look, level: u8) -> f32 {
    let ix = usize::from(level.clamp(1, 6)) - 1;
    l.ui * HEADING_SCALE[ix]
}

pub(crate) fn margins(l: Look, b: &Block, first: bool) -> (f32, f32) {
    let half = (l.row_h() / 2.0).round();
    match b {
        Block::Heading(..) if !first => (l.row_h(), half),
        _ => (0.0, half),
    }
}

#[allow(clippy::cast_precision_loss, reason = "a few columns")]
pub(crate) fn column_widths(content: &[f32], room: f32) -> Vec<f32> {
    let widest = content
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(ix, _)| ix);
    let capped: Vec<f32> = content.iter().map(|w| w.min(COL_MAX)).collect();
    let lines = content.len().saturating_sub(1) as f32 + 2.0;
    let others: f32 = capped
        .iter()
        .enumerate()
        .filter(|(ix, _)| Some(*ix) != widest)
        .map(|(_, w)| w)
        .sum();
    capped
        .iter()
        .enumerate()
        .map(|(ix, w)| {
            if Some(ix) == widest {
                w.max(room - others - lines)
            } else {
                *w
            }
        })
        .collect()
}

#[allow(clippy::cast_precision_loss, reason = "a few columns")]
pub(crate) fn table_width(widths: &[f32]) -> f32 {
    widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32 + 2.0
}

pub(crate) fn cell_align(a: model::Align) -> Horizontal {
    match a {
        model::Align::Left => Horizontal::Left,
        model::Align::Center => Horizontal::Center,
        model::Align::Right => Horizontal::Right,
    }
}

#[allow(clippy::cast_precision_loss, reason = "a cell is short")]
fn cell_width(l: Look, cell: &Inline) -> f32 {
    let runs: f32 = cell
        .iter()
        .map(|r| {
            let n = r.text.chars().count() as f32;
            if r.code {
                n * l.mono * 0.6 + 2.0 * CHIP_PAD[1]
            } else {
                n * l.ui * 0.6
            }
        })
        .sum();
    runs + 2.0 * CELL_PAD[1]
}

pub(crate) fn preview_id(rel: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("preview-{rel}"))
}

fn on_link(rel: &str) -> impl Fn(String) -> Msg + 'static {
    let rel = rel.to_owned();
    move |url| {
        model::Msg::Preview(PreviewMsg::Link {
            rel: rel.clone(),
            url,
        })
        .into()
    }
}

fn spans(l: Look, runs: &Inline, tone: u32, bold: bool) -> Vec<Span<'_, String>> {
    runs.iter()
        .map(|r| {
            let font = iced::Font {
                weight: if r.strong || bold {
                    Weight::Bold
                } else {
                    Weight::Normal
                },
                style: if r.emph {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
                ..theme::ui_font()
            };
            let mut s = if r.code {
                span(format!("{THIN}{}{THIN}", r.text))
            } else {
                span(r.text.as_str())
            };
            s = s.strikethrough(r.strike);
            s = if r.code {
                s.font(theme::mono_font())
                    .background(color(l.raised()))
                    .border(Border {
                        radius: l.radius_row().into(),
                        ..Border::default()
                    })
                    .padding(Padding {
                        top: CHIP_PAD[0],
                        bottom: CHIP_PAD[0],
                        ..Padding::ZERO
                    })
            } else {
                s.font(font)
            };
            let tint = match (&r.link, r.strong) {
                (Some(_), _) => theme::ACCENT,
                (None, true) => theme::TEXT_STRONG,
                (None, false) => tone,
            };
            s = s.color(color(tint));
            match &r.link {
                Some(url) => s.link(url.clone()),
                None => s,
            }
        })
        .collect()
}

fn inline<'a>(
    l: Look,
    rel: &str,
    runs: &'a Inline,
    size: f32,
    tone: u32,
    bold: bool,
) -> Element<'a, Msg> {
    rich_text(spans(l, runs, tone, bold))
        .size(size)
        .wrapping(Wrapping::WordOrGlyph)
        .on_link_click(on_link(rel))
        .into()
}

fn bar<'a>(tone: u32, width: f32) -> Element<'a, Msg> {
    container(space().width(width))
        .width(width)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(tone).into()),
            ..container::Style::default()
        })
        .into()
}

fn line<'a>(tone: u32, width: Length) -> Element<'a, Msg> {
    container(space().height(1))
        .width(width)
        .style(move |_| container::Style {
            background: Some(color(tone).into()),
            ..container::Style::default()
        })
        .into()
}

fn code<'a>(l: Look, lines: &'a [model::CodeLine]) -> Element<'a, Msg> {
    let last = lines.len().saturating_sub(1);
    let pieces: Vec<Span<'a, String>> = lines
        .iter()
        .enumerate()
        .flat_map(|(ix, segs)| {
            let end = (ix < last).then(|| span("\n"));
            segs.iter()
                .map(|(t, c)| span(t.as_str()).color(color(*c)))
                .chain(end)
        })
        .collect();
    let text = rich_text(pieces)
        .font(theme::mono_font())
        .size(l.mono)
        .wrapping(Wrapping::None);
    let body = crate::kit::scroll::horizontal(
        container(text).padding(theme::DOC_CODE_PAD),
        CODE_BAR,
        None,
    );
    let surface = l.surface();
    container(body)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(surface).into()),
            border: Border {
                color: color(l.border()),
                width: 1.0,
                radius: l.radius().into(),
            },
            ..container::Style::default()
        })
        .into()
}

pub(crate) fn marker(task: Option<bool>, start: Option<u64>, ix: usize) -> String {
    match (task, start) {
        (Some(true), _) => "☑".to_owned(),
        (Some(false), _) => "☐".to_owned(),
        (None, Some(n)) => format!("{}.", n + u64::try_from(ix).unwrap_or(0)),
        (None, None) => "•".to_owned(),
    }
}

fn list<'a>(l: Look, rel: &str, start: Option<u64>, items: &'a [Item]) -> Element<'a, Msg> {
    let rows = items.iter().enumerate().map(|(ix, item)| {
        let marker = marker(item.task, start, ix);
        #[allow(clippy::cast_precision_loss, reason = "a short marker")]
        let w = (marker.chars().count() as f32 * l.ui * 0.6 + 6.0).max(INDENT);
        let mark = container(l.text(marker).color(color(theme::TEXT_MUTED))).width(w);
        row![
            mark,
            container(blocks(l, rel, &item.blocks, Nest::Item)).width(Length::Fill)
        ]
        .into()
    });
    column(rows).spacing(2).into()
}

fn table<'a>(
    l: Look,
    rel: &str,
    align: &'a [model::Align],
    head: &'a [Inline],
    rows: &'a [Vec<Inline>],
) -> Element<'a, Msg> {
    let rel = rel.to_owned();
    iced::widget::responsive(move |size| {
        let room = size.width.min(MAX_TEXT_W);
        table_at(l, &rel, align, head, rows, room)
    })
    .height(Length::Shrink)
    .into()
}

fn table_at<'a>(
    l: Look,
    rel: &str,
    align: &[model::Align],
    head: &'a [Inline],
    rows: &'a [Vec<Inline>],
    room: f32,
) -> Element<'a, Msg> {
    let n = head.len().max(rows.iter().map(Vec::len).max().unwrap_or(0));
    let content: Vec<f32> = (0..n)
        .map(|c| {
            std::iter::once(head.get(c))
                .chain(rows.iter().map(|r| r.get(c)))
                .flatten()
                .map(|cell| cell_width(l, cell))
                .fold(0.0, f32::max)
        })
        .collect();
    let widths = column_widths(&content, room);
    let total = table_width(&widths);
    let line_of = |cells: &'a [Inline], header: bool| -> Element<'a, Msg> {
        let mut r = row![];
        for (c, w) in widths.iter().enumerate() {
            if c > 0 {
                r = r.push(bar(l.border(), 1.0));
            }
            let cell = cells.get(c).unwrap_or(&EMPTY);
            let tone = if header {
                theme::TEXT_STRONG
            } else {
                theme::TEXT
            };
            let side = align.get(c).copied().unwrap_or(model::Align::Left);
            let body = container(inline(l, rel, cell, l.ui, tone, header))
                .padding(Padding::from(CELL_PAD))
                .width(*w)
                .align_x(cell_align(side));
            r = r.push(body);
        }
        let bg = header.then(|| l.raised());
        container(r.height(Length::Shrink))
            .style(move |_| container::Style {
                background: bg.map(|b| color(b).into()),
                ..container::Style::default()
            })
            .into()
    };
    let mut col = column![line_of(head, true)];
    for r in rows {
        let rule = line(l.border(), Length::Fixed(total - 2.0));
        col = col.push(rule).push(line_of(r, false));
    }
    let boxed = container(col).style(move |_| container::Style {
        border: Border {
            color: color(l.border()),
            width: 1.0,
            radius: 0.0.into(),
        },
        ..container::Style::default()
    });
    if total <= room + 0.5 {
        return boxed.into();
    }
    crate::kit::scroll::horizontal(boxed, CODE_BAR, Some(CODE_BAR / 2.0))
        .width(Length::Fill)
        .into()
}

fn block<'a>(l: Look, rel: &str, b: &'a Block) -> Element<'a, Msg> {
    match b {
        Block::Heading(level, runs) => {
            let size = heading_size(l, *level);
            let text = inline(l, rel, runs, size, theme::TEXT_STRONG, true);
            if *level == 1 {
                row![bar(theme::ACCENT, RULE_W), text]
                    .spacing(theme::DOC_CODE_PAD)
                    .height(Length::Shrink)
                    .into()
            } else {
                text
            }
        }
        Block::Para(runs) => inline(l, rel, runs, l.ui, theme::TEXT, false),
        Block::Code { lines, .. } => code(l, lines),
        Block::List { start, items } => list(l, rel, *start, items),
        Block::Quote(inner) => row![
            bar(l.border_strong(), RULE_W),
            container(blocks(l, rel, inner, Nest::Quote)).padding([0.0, theme::DOC_CODE_PAD])
        ]
        .height(Length::Shrink)
        .into(),
        Block::Rule => line(l.border(), Length::Fill),
        Block::Table { align, head, rows } => table(l, rel, align, head, rows),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Nest {
    Top,
    Quote,
    Item,
}

fn blocks<'a>(l: Look, rel: &str, bs: &'a [Block], nest: Nest) -> Element<'a, Msg> {
    let last = bs.len().saturating_sub(1);
    let items = bs.iter().enumerate().map(|(ix, b)| {
        let (mut top, mut bottom) = margins(l, b, ix == 0);
        if nest == Nest::Item {
            (top, bottom) = (0.0, 0.0);
        } else if nest == Nest::Quote && ix == last {
            bottom = 0.0;
        }
        container(block(l, rel, b))
            .padding(Padding {
                top,
                bottom,
                ..Padding::ZERO
            })
            .width(Length::Fill)
            .into()
    });
    column(items).width(Length::Fill).into()
}

pub(crate) fn document<'a>(l: Look, rel: &str, doc: &'a MdDoc) -> Element<'a, Msg> {
    let mut col = column![blocks(l, rel, &doc.blocks, Nest::Top)];
    if doc.truncated {
        col = col.push(l.text(truncated_line()).color(color(theme::TEXT_MUTED)));
    }
    col.into()
}

impl RepoView {
    pub(super) fn preview_tab(&self, l: Look, group: u32, rel: &str) -> Element<'_, Msg> {
        float(self.preview_body(l, rel), toggle(l, rel, group, true))
    }

    fn preview_body(&self, l: Look, rel: &str) -> Element<'_, Msg> {
        let m = &self.model;
        if let Some(Doc::Failed(e)) = m.editors.docs.get(rel) {
            return error_card(l, None, e);
        }
        let Some(p) = m.previews.get(rel) else {
            return faint(l, "rendering…");
        };
        let Some(doc) = &p.doc else {
            return faint(l, "rendering…");
        };
        let notice: Element<'_, Msg> = match &p.notice {
            Some(n) => container(l.text(n.clone()).color(color(theme::ERROR)))
                .padding([4.0, theme::DOC_PAD])
                .into(),
            None => space().height(0).into(),
        };
        let body = container(document(l, rel, doc))
            .max_width(MAX_TEXT_W + 2.0 * theme::DOC_PAD)
            .padding(theme::DOC_PAD);
        let owned = rel.to_owned();
        let page = crate::kit::scroll::vertical(container(body).center_x(Length::Fill))
            .id(preview_id(rel))
            .height(Length::Fill)
            .on_scroll(move |v| {
                model::Msg::Preview(PreviewMsg::Scrolled {
                    rel: owned.clone(),
                    y: v.absolute_offset().y,
                })
                .into()
            });
        column![notice, page].height(Length::Fill).into()
    }
}

pub(crate) static PREVIEW_TIP: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::keymap::keys("Preview Ctrl+Shift+V, Alt+click to split"));
pub(crate) static SOURCE_TIP: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| crate::keymap::keys("Source Ctrl+Shift+V, Alt+click to split"));

pub(crate) fn toggle<'a>(l: Look, rel: &str, group: u32, preview: bool) -> Element<'a, Msg> {
    let segs = [
        Segment {
            label: "Preview",
            tip: &PREVIEW_TIP,
        },
        Segment {
            label: "Source",
            tip: &SOURCE_TIP,
        },
    ];
    let rel = rel.to_owned();
    segmented(l, &segs, usize::from(!preview), move |ix| {
        let (rel, split) = (rel.clone(), false);
        let msg = if ix == 0 {
            PreviewMsg::Open { rel, group, split }
        } else {
            PreviewMsg::Source { rel, group, split }
        };
        model::Msg::Preview(msg).into()
    })
}

pub(crate) fn float<'a>(body: Element<'a, Msg>, control: Element<'a, Msg>) -> Element<'a, Msg> {
    let over = container(control)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Right)
        .padding(theme::MAX_PAD);
    iced::widget::stack![body, over]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests;
