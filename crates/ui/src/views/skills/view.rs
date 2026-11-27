use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, responsive, row, space};
use iced::{Element, Length};
use mono_core::line_diff::{DiffLine, LineKind};

use super::model::{self, Op, SkillRow, SourceRow, Status};
use super::{Msg, SkillsView};
use crate::icons::ui::Ui;
use crate::kit::block;
use crate::kit::button::{ghost, primary, secondary, tool_button};
use crate::kit::chip::choice;
use crate::kit::line::hline;
use crate::kit::notice::notice;
use crate::kit::row::{GAP, PAD, RowState, fit_meta, list_row, text_room, two_line_text};
use crate::kit::section::label_text;
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;
use crate::views::share;

const LIST_ROWS: f32 = 14.0;
const NARROW_ROWS: f32 = 32.0;

pub(crate) fn list_w(l: Look) -> f32 {
    l.row_h() * LIST_ROWS
}

pub(crate) fn stacked(l: Look, width: f32) -> bool {
    width < l.row_h() * NARROW_ROWS
}

pub(crate) fn status_tone(s: Status) -> u32 {
    match s {
        Status::Proposed => theme::ADDED,
        Status::Stale => theme::MODIFIED,
        Status::Current => theme::TEXT_MUTED,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line<'a> {
    Section(&'static str),
    Faint(&'static str),
    Source(&'a SourceRow),
    Branch(&'a str),
    Body(&'a DiffLine, bool),
}

pub(crate) fn lines(r: &SkillRow) -> Vec<Line<'_>> {
    let mut out = vec![Line::Section("Sources")];
    out.extend(r.sources.iter().map(Line::Source));
    if r.sources.is_empty() {
        out.push(Line::Faint("none"));
    }
    out.push(Line::Section("Workstreams"));
    out.extend(r.workstreams.iter().map(|b| Line::Branch(b)));
    if r.workstreams.is_empty() {
        out.push(Line::Faint("none"));
    }
    let diff = r.pending();
    out.push(Line::Section(if diff { "Proposal" } else { "Body" }));
    out.extend(r.lines.iter().map(|d| Line::Body(d, diff)));
    if r.lines.is_empty() {
        out.push(Line::Faint("empty"));
    }
    out
}

pub(crate) fn body_look(d: &DiffLine, diff: bool) -> (&'static str, u32) {
    match (d.kind, diff) {
        (_, false) => ("", theme::TEXT),
        (LineKind::Same, true) => ("  ", theme::TEXT),
        (LineKind::Added, true) => ("+ ", theme::ADDED),
        (LineKind::Removed, true) => ("- ", theme::REMOVED),
    }
}

pub(crate) fn op_label(op: Op, confirming: bool) -> &'static str {
    if op == Op::Delete && confirming {
        "Delete? Press again"
    } else {
        op.label()
    }
}

pub(super) fn page(v: &SkillsView, l: Look) -> Element<'_, Msg> {
    responsive(move |size| body(v, l, size.width)).into()
}

fn body(v: &SkillsView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    let mut page = column![block::bar(l, toolbar(v, l))].spacing(block::GAP);
    let inner = block::room(l, width);
    if let Some(n) = &m.notice {
        let (icon, tone) = if n.error {
            (Ui::Warning, theme::ERROR)
        } else {
            (Ui::Info, theme::TEXT_MUTED)
        };
        let dismiss = Some(Msg::Model(model::Msg::Dismiss));
        page = page.push(block::bar(
            l,
            notice(l, icon, tone, &n.text, inner, dismiss),
        ));
    }
    let main: Element<'_, Msg> = if stacked(l, width) {
        column![
            block::body(l, list(v, l, inner)),
            block::body(l, detail(v, l, inner)),
        ]
        .spacing(block::GAP)
        .into()
    } else {
        let side = list_w(l);
        let rest = block::split(l, width, side);
        row![
            block::block(l, block::Level::Body, list(v, l, block::room(l, side)))
                .width(side)
                .height(Length::Fill),
            block::body(l, detail(v, l, rest)),
        ]
        .spacing(block::GAP)
        .into()
    };
    page.push(main).height(Length::Fill).into()
}

fn toolbar(v: &SkillsView, l: Look) -> Element<'_, Msg> {
    let m = &v.model;
    let chips = m.projects().iter().map(|p| {
        let on = m.repo() == Some(p.id);
        choice(l, p.name.as_str(), on, Msg::Model(model::Msg::Pick(p.id)))
    });
    let count = m.doc.get().map_or(0, |d| d.rows.len());
    let bar = row![
        container(row(chips).spacing(GAP).wrap().vertical_spacing(GAP)).width(Length::Fill),
        l.text(format!("{count} skills"))
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
        tool_button(
            l,
            Ui::ArrowsClockwise,
            "Refresh".into(),
            Some(Msg::Model(model::Msg::Reload))
        ),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center);
    container(bar).padding([GAP, PAD]).into()
}

fn list(v: &SkillsView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    if m.repo().is_none() {
        return empty(l, "No projects yet.");
    }
    let Some(doc) = m.doc.get() else {
        return empty(l, "reading skills…");
    };
    if doc.rows.is_empty() {
        return empty(
            l,
            "No skills yet. Make one from a merged workstream on the Board.",
        );
    }
    let room = text_room(width);
    v.list.view(
        doc.rows.len(),
        |ix| {
            let r = &doc.rows[ix];
            let state = if m.selected == Some(r.id) {
                RowState::Selected
            } else {
                RowState::Rest
            };
            let word = r.status.word();
            let badge = r.mark.badge;
            let chip_w = badge.map_or(0.0, |b| share::chip_width(l, b) + GAP);
            let left = room - ui_width(word, l.meta()) - GAP - chip_w;
            let name = elide_to(&r.name, left, &|s: &str| ui_width(s, l.ui));
            let first = row![
                l.text(name).wrapping(Wrapping::None),
                space().width(Length::Fill),
            ]
            .push(badge.map(|b| share::chip(l, b)))
            .push(
                l.text(word)
                    .size(l.meta())
                    .color(color(status_tone(r.status)))
                    .wrapping(Wrapping::None),
            )
            .spacing(GAP)
            .align_y(Vertical::Center)
            .into();
            let parts = r.meta();
            let parts: Vec<&str> = parts
                .iter()
                .map(String::as_str)
                .filter(|p| *p != word)
                .collect();
            let meta = fit_meta(l, &parts, room);
            let press = Some(Msg::Model(model::Msg::Select(r.id)));
            two_line_text(l, first, meta, state, press)
        },
        Msg::Scrolled,
    )
}

fn detail(v: &SkillsView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    let Some(r) = m.selected_row() else {
        return empty(l, "Select a skill to see its body and sources.");
    };
    let generation = m.doc.generation();
    let room = text_room(width);
    let title = l
        .text(elide_to(&r.name, room, &|s: &str| ui_width(s, l.title())))
        .size(l.title())
        .color(color(theme::TEXT_STRONG))
        .wrapping(Wrapping::None);
    let mut parts = r.meta();
    parts.push(
        r.mark
            .badge
            .map_or(share::THIS_DEVICE, share::Badge::word)
            .to_owned(),
    );
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let meta = l
        .text(fit_meta(l, &parts, room))
        .size(l.meta())
        .color(color(theme::TEXT_MUTED))
        .wrapping(Wrapping::None);
    let buttons = r.ops().into_iter().enumerate().map(|(ix, op)| {
        let press = (!m.busy).then_some(Msg::Model(model::Msg::Act {
            generation,
            id: r.id,
            op,
        }));
        let label = op_label(op, m.confirm == Some(r.id));
        if ix == 0 && op != Op::Delete {
            primary(l, label, press)
        } else if op == Op::Delete {
            ghost(l, label, press)
        } else {
            secondary(l, label, press)
        }
    });
    let rows = lines(r);
    let body = v
        .lines
        .view(rows.len(), |ix| line(l, rows[ix], room), Msg::LinesScrolled);
    let card = m
        .share
        .as_ref()
        .filter(|c| c.item == mono_sync::share::Item::Skill(r.id))
        .map(|c| share::card(l, c, m.busy, |x| Msg::Model(model::Msg::Card(x))));
    let below: Element<'_, Msg> = match card {
        Some(c) => crate::kit::scroll::vertical(container(c).padding([GAP, PAD]))
            .height(Length::Fill)
            .into(),
        None => container(body).height(Length::Fill).into(),
    };
    column![
        container(title).padding(iced::Padding::from([0.0, PAD]).top(PAD)),
        container(meta).padding([0.0, PAD]),
        container(row(buttons).spacing(GAP).wrap().vertical_spacing(GAP)).padding([GAP, PAD]),
        hline(l),
        below,
    ]
    .into()
}

fn line<'a>(l: Look, d: Line<'_>, room: f32) -> Element<'a, Msg> {
    let content: Element<'a, Msg> = match d {
        Line::Section(s) => label_text(l, s).into(),
        Line::Faint(s) => l
            .text(s)
            .color(color(theme::TEXT_FAINT))
            .wrapping(Wrapping::None)
            .into(),
        Line::Branch(b) => row![
            crate::icons::ui::view(Ui::GitBranch, l.icon()),
            l.text(b.to_owned()).wrapping(Wrapping::None)
        ]
        .spacing(GAP)
        .align_y(Vertical::Center)
        .into(),
        Line::Source(s) => source(l, s, room),
        Line::Body(d, diff) => {
            let (mark, tone) = body_look(d, diff);
            l.text(format!("{mark}{}", d.text))
                .font(theme::mono_font())
                .size(l.mono)
                .color(color(tone))
                .wrapping(Wrapping::None)
                .into()
        }
    };
    list_row(l, content, RowState::Rest)
}

fn source<'a>(l: Look, s: &SourceRow, room: f32) -> Element<'a, Msg> {
    let tail = if s.changed {
        format!("changed · {}", s.blob)
    } else {
        s.blob.clone()
    };
    let left = room - ui_width(&tail, l.meta()) - GAP;
    let path = elide_to(&s.path, left, &|t: &str| ui_width(t, l.ui));
    let tone = if s.changed {
        theme::MODIFIED
    } else {
        theme::TEXT_FAINT
    };
    row![
        l.text(path).wrapping(Wrapping::None),
        space().width(Length::Fill),
        l.text(tail)
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::None),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .into()
}

fn empty<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    container(
        l.text(s.to_owned())
            .color(color(theme::TEXT_MUTED))
            .align_x(Horizontal::Center),
    )
    .padding(PAD)
    .center(Length::Fill)
    .into()
}
