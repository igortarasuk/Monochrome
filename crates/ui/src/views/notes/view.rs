use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, responsive, row, space, text_editor};
use iced::{Element, Length};

use super::model::{self, NoteRow, Op};
use super::{Msg, NotesView, SEARCH_ID};
use crate::icons::ui::Ui;
use crate::kit::block;
use crate::kit::button::{ghost, primary, secondary, tool_button};
use crate::kit::input::{boxed_style, input, input_submit};
use crate::kit::line::hline;
use crate::kit::notice::notice;
use crate::kit::pick::{Choice, pick};
use crate::kit::row::{GAP, PAD, RowState, fit_meta, text_room, two_line_text};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;
use crate::views::session::transcript::{Laid, Row};
use crate::views::session::view::{md_row, tone};
use crate::views::share;

const LIST_ROWS: f32 = 16.0;
const NARROW_ROWS: f32 = 34.0;
const EDITOR_ROWS: f32 = 14.0;
pub(crate) const TITLE_ID: &str = "notes-title";
pub(crate) const KIND_ID: &str = "notes-kind";
pub(crate) const ALL: &str = "All";

pub(crate) fn list_w(l: Look) -> f32 {
    l.row_h() * LIST_ROWS
}

pub(crate) fn stacked(l: Look, width: f32) -> bool {
    width < l.row_h() * NARROW_ROWS
}

pub(crate) fn kind_tone(kind: &str) -> u32 {
    match kind {
        "done" => theme::ADDED,
        "todo" => theme::MODIFIED,
        _ => theme::TEXT_MUTED,
    }
}

pub(crate) fn op_label(op: Op, confirming: bool) -> &'static str {
    if op == Op::Delete && confirming {
        "Delete? Press again"
    } else {
        op.label()
    }
}

pub(super) fn page(v: &NotesView, l: Look) -> Element<'_, Msg> {
    responsive(move |size| body(v, l, size.width)).into()
}

fn body(v: &NotesView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    let mut page = column![block::bar(l, toolbar(v, l, width))].spacing(block::GAP);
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

pub(crate) fn kind_choices(kinds: &[String]) -> Vec<Choice<Option<String>>> {
    std::iter::once(Choice {
        key: None,
        label: ALL.to_owned(),
    })
    .chain(kinds.iter().map(|k| Choice {
        key: Some(k.clone()),
        label: k.clone(),
    }))
    .collect()
}

const PROJECT_ROWS: f32 = 7.0;
const KIND_ROWS: f32 = 5.0;

fn toolbar(v: &NotesView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    let projects = m
        .projects()
        .iter()
        .map(|p| Choice {
            key: p.id,
            label: p.name.clone(),
        })
        .collect();
    let project: Element<'_, Msg> = match m.repo() {
        Some(now) => pick(l, projects, &now, l.row_h() * PROJECT_ROWS, |id| {
            Msg::Model(model::Msg::Pick(id))
        }),
        None => space().into(),
    };
    let kinds = m.doc.get().map(|d| d.kinds.as_slice()).unwrap_or_default();
    let kind = pick(
        l,
        kind_choices(kinds),
        &m.query.kind,
        l.row_h() * KIND_ROWS,
        |k| Msg::Model(model::Msg::Kind(k)),
    );
    let count = m.doc.get().map_or(0, |d| d.rows.len());
    let search = input_submit(
        l,
        SEARCH_ID,
        Some(Ui::MagnifyingGlass),
        "Search notes, Enter",
        &m.query.text,
        |t| Msg::Model(model::Msg::Search(t)),
        Some(Msg::Model(model::Msg::Submit)),
    );
    let count = if m.too_short() {
        model::SHORT.to_owned()
    } else {
        format!("{count} notes")
    };
    let new = (!m.busy && m.repo().is_some()).then_some(Msg::Model(model::Msg::New));
    let tools = row![
        container(search).width(Length::Fill),
        l.text(count)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
        secondary(l, "New note", new),
        tool_button(
            l,
            Ui::ArrowsClockwise,
            "Refresh".into(),
            Some(Msg::Model(model::Msg::Reload))
        ),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center);
    let line: Element<'_, Msg> = if stacked(l, width) {
        column![row![project, kind].spacing(GAP), tools]
            .spacing(GAP)
            .into()
    } else {
        row![project, kind]
            .push(tools)
            .spacing(GAP)
            .align_y(Vertical::Center)
            .into()
    };
    container(line).padding([GAP, PAD]).into()
}

fn list(v: &NotesView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    if m.repo().is_none() {
        return empty(l, "No projects yet.");
    }
    let Some(doc) = m.doc.get() else {
        return empty(l, "reading notes…");
    };
    if doc.rows.is_empty() {
        let filtered = !doc.query.text.trim().is_empty() || doc.query.kind.is_some();
        let say = if filtered {
            "No note matches."
        } else {
            "No notes yet. Save from a session, or write one."
        };
        return empty(l, say);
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
            let badge = r.mark.badge;
            let chip_w = badge.map_or(0.0, |b| share::chip_width(l, b) + GAP);
            let left = room - ui_width(&r.kind, l.meta()) - GAP - chip_w;
            let title = elide_to(&r.title, left, &|s: &str| ui_width(s, l.ui));
            let first = row![
                l.text(title).wrapping(Wrapping::None),
                space().width(Length::Fill),
            ]
            .push(badge.map(|b| share::chip(l, b)))
            .push(
                l.text(r.kind.clone())
                    .size(l.meta())
                    .color(color(kind_tone(&r.kind)))
                    .wrapping(Wrapping::None),
            )
            .spacing(GAP)
            .align_y(Vertical::Center)
            .into();
            let parts = r.meta();
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            let meta = fit_meta(l, &parts, room);
            let press = Some(Msg::Model(model::Msg::Select(r.id)));
            two_line_text(l, first, meta, state, press)
        },
        Msg::Scrolled,
    )
}

fn detail(v: &NotesView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    if let Some(d) = &m.draft {
        return form(v, l, d);
    }
    let Some(r) = m.selected_row() else {
        return empty(l, "Select a note to read it.");
    };
    let room = text_room(width);
    let title = l
        .text(r.title.clone())
        .size(l.title())
        .color(color(theme::TEXT_STRONG))
        .wrapping(Wrapping::WordOrGlyph);
    let mut parts = vec![r.kind.clone()];
    parts.extend(r.meta().into_iter().take(3));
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
    let body: Element<'_, Msg> = match m.body() {
        Some(laid) => rendered(v, l, laid),
        None => faint(l, "laying out…"),
    };
    let card = m
        .share
        .as_ref()
        .filter(|c| c.item == mono_sync::share::Item::Note(r.id))
        .map(|c| share::card(l, c, m.busy, |x| Msg::Model(model::Msg::Card(x))));
    let below: Element<'_, Msg> = match card {
        Some(c) => crate::kit::scroll::vertical(container(c).padding([GAP, PAD]))
            .height(Length::Fill)
            .into(),
        None => container(body)
            .padding([GAP, PAD])
            .height(Length::Fill)
            .width(Length::Fill)
            .into(),
    };
    column![
        container(title).padding(iced::Padding::from([0.0, PAD]).top(PAD)),
        container(meta).padding([0.0, PAD]),
        container(buttons(v, l, r)).padding([GAP, PAD]),
        hline(l),
        below,
    ]
    .into()
}

fn rendered<'a>(v: &'a NotesView, l: Look, laid: &'a Laid) -> Element<'a, Msg> {
    v.body.view(
        laid.rows.len(),
        |ix| match laid.rows.get(ix) {
            Some(Row::Md {
                segs,
                tone: t,
                code,
                ..
            }) => md_row(l, segs, tone(*t), *code),
            Some(Row::Line { text, tone: t, .. }) => l
                .text(text.clone())
                .font(theme::mono_font())
                .size(l.mono)
                .color(color(tone(*t)))
                .wrapping(Wrapping::None)
                .height(l.row_h())
                .into(),
            _ => space().height(l.row_h()).into(),
        },
        Msg::BodyScrolled,
    )
}

fn buttons<'a>(v: &NotesView, l: Look, r: &NoteRow) -> Element<'a, Msg> {
    let m = &v.model;
    let generation = m.doc.generation();
    let all = r.ops().into_iter().map(|op| {
        let press = (!m.busy).then_some(Msg::Model(model::Msg::Act {
            generation,
            id: r.id,
            op,
        }));
        let label = op_label(op, m.confirm == Some(r.id));
        match op {
            Op::Delete => ghost(l, label, press),
            Op::Edit => primary(l, label, press),
            Op::Pin | Op::Unpin | Op::Copy | Op::OpenSession | Op::Share => {
                secondary(l, label, press)
            }
        }
    });
    row(all).spacing(GAP).wrap().vertical_spacing(GAP).into()
}

fn form<'a>(v: &'a NotesView, l: Look, d: &'a model::Draft) -> Element<'a, Msg> {
    let title = input(
        l,
        TITLE_ID,
        None,
        "Title, or the body's first line",
        &d.title,
        |t| Msg::Model(model::Msg::Title(t)),
    );
    let kind = input(
        l,
        KIND_ID,
        None,
        "Kind: done, todo, list, data, analysis, audit, report or a tag",
        &d.kind,
        |t| Msg::Model(model::Msg::DraftKind(t)),
    );
    let area = text_editor(&v.editor)
        .placeholder("Markdown")
        .size(l.mono)
        .font(theme::mono_font())
        .height(l.row_h() * EDITOR_ROWS)
        .wrapping(Wrapping::WordOrGlyph)
        .style(move |_, status| boxed_style(l, status))
        .on_action(Msg::Editor);
    let busy = v.model.busy;
    let label = if d.id.is_some() { "Save" } else { "Add note" };
    let actions = row![
        primary(l, label, (!busy).then_some(Msg::Save)),
        ghost(l, "Cancel", Some(Msg::Model(model::Msg::CancelEdit))),
    ]
    .spacing(GAP);
    column![title, kind, area, actions]
        .spacing(GAP)
        .padding(PAD)
        .into()
}

fn faint<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    l.text(s.to_owned())
        .size(l.meta())
        .color(color(theme::TEXT_FAINT))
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
