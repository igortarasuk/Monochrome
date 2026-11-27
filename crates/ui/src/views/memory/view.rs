use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, responsive, row, space};
use iced::{Element, Length};
use mono_core::memory::Kind;

use super::model::{self, MemoryRow, Op};
use super::pass;
use super::{MemoryView, Msg, SEARCH_ID};
use crate::icons::ui::Ui;
use crate::kit::block;
use crate::kit::button::{ghost, icon_menu, primary, secondary, tool_button};
use crate::kit::input::input;
use crate::kit::line::hline;
use crate::kit::notice::notice;
use crate::kit::pick::{Choice, pick};
use crate::kit::row::{GAP, PAD, RowState, fit_meta, text_room, two_line_text};
use crate::kit::section::label_text;
use crate::kit::tabs::pill_tabs;
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;
use crate::views::share;

const LIST_ROWS: f32 = 16.0;
const NARROW_ROWS: f32 = 34.0;

pub(crate) fn list_w(l: Look) -> f32 {
    l.row_h() * LIST_ROWS
}

pub(crate) fn stacked(l: Look, width: f32) -> bool {
    width < l.row_h() * NARROW_ROWS
}

pub(crate) fn kind_tone(k: Kind) -> u32 {
    match k {
        Kind::Gotcha => theme::MODIFIED,
        Kind::Decision => theme::ADDED,
        Kind::Convention | Kind::Note => theme::TEXT_MUTED,
    }
}

pub(crate) fn op_label(op: Op, confirming: bool) -> &'static str {
    if op == Op::Delete && confirming {
        "Delete? Press again"
    } else {
        op.label()
    }
}

pub(super) fn page(v: &MemoryView, l: Look) -> Element<'_, Msg> {
    responsive(move |size| body(v, l, size.width)).into()
}

fn body(v: &MemoryView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    let mut page = column![block::bar(l, toolbar(v, l, width))].spacing(block::GAP);
    let inner = block::room(l, width);
    if v.log_locked {
        page = page.push(block::bar(l, locked_line(l)));
    }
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
    let main: Element<'_, Msg> = if m.tab == model::Tab::Passes {
        block::body(l, passes(v, l))
    } else if stacked(l, width) {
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

pub(crate) const LOG_LOCKED: &str = "Personal log locked: other devices' history is not shown";
pub(crate) const TO_SYNC: &str = "Settings → Sync";

fn locked_line<'a>(l: Look) -> Element<'a, Msg> {
    let tone = color(theme::WARNING);
    let face = row![
        crate::icons::ui::bare(Ui::LockSimple, l.icon_sm()).color(tone),
        l.text(LOG_LOCKED)
            .size(l.meta())
            .font(theme::mono_font())
            .color(tone)
            .wrapping(Wrapping::WordOrGlyph),
        l.text("·").size(l.meta()).color(tone),
        iced::widget::button(
            l.text(TO_SYNC)
                .size(l.meta())
                .font(theme::mono_font())
                .color(tone)
        )
        .padding(0)
        .style(iced::widget::button::text)
        .on_press(Msg::OpenSync),
    ]
    .spacing(6)
    .align_y(Vertical::Center);
    container(face).padding([GAP, PAD]).into()
}

const PROJECT_ROWS: f32 = 7.0;

fn toolbar(v: &MemoryView, l: Look, width: f32) -> Element<'_, Msg> {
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
    let tabs = pill_tabs(
        l,
        model::Tab::ALL.map(|t| {
            (
                t.label().to_owned(),
                m.tab == t,
                Msg::Model(model::Msg::Tab(t)),
            )
        }),
    );
    let count = match (m.tab, m.doc.get()) {
        (model::Tab::Records, d) => format!("{} records", d.map_or(0, |d| d.rows.len())),
        (model::Tab::Passes, d) => format!("{} passes", d.map_or(0, |d| d.passes.len())),
    };
    let search = input(
        l,
        SEARCH_ID,
        Some(Ui::MagnifyingGlass),
        "Search memory",
        &m.query,
        |t| Msg::Model(model::Msg::Query(t)),
    );
    let more = icon_menu(l, Ui::DotsThree, |p| {
        Msg::Model(model::Msg::OpenMenu { at: (p.x, p.y) })
    });
    let tools = row![
        container(search).width(Length::Fill),
        l.text(count)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
        more,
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
        column![
            row![project, tabs].spacing(GAP).align_y(Vertical::Center),
            tools
        ]
        .spacing(GAP)
        .into()
    } else {
        row![project, tabs]
            .push(tools)
            .spacing(GAP)
            .align_y(Vertical::Center)
            .into()
    };
    container(line).padding([GAP, PAD]).into()
}

fn list(v: &MemoryView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    if m.repo().is_none() {
        return empty(l, "No projects yet.");
    }
    let Some(doc) = m.doc.get() else {
        return empty(l, "reading memory…");
    };
    if doc.rows.is_empty() {
        let say = if doc.query.trim().is_empty() {
            "No memory yet. Ended sessions teach it; agents write notes."
        } else {
            "Nothing recalled for this search."
        };
        return empty(l, say);
    }
    let room = text_room(width);
    v.list.view(
        doc.rows.len(),
        |ix| {
            let r = &doc.rows[ix];
            let state = if m.selected.as_ref() == Some(&r.id) {
                RowState::Selected
            } else {
                RowState::Rest
            };
            let word = r.kind.as_str();
            let badge = r.mark.badge;
            let chip_w = badge.map_or(0.0, |b| share::chip_width(l, b) + GAP);
            let left = room - ui_width(word, l.meta()) - GAP - chip_w;
            let text: String = r.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let text = elide_to(&text, left, &|s: &str| ui_width(s, l.ui));
            let first = row![
                l.text(text).wrapping(Wrapping::None),
                space().width(Length::Fill),
            ]
            .push(badge.map(|b| share::chip(l, b)))
            .push(
                l.text(word)
                    .size(l.meta())
                    .color(color(kind_tone(r.kind)))
                    .wrapping(Wrapping::None),
            )
            .spacing(GAP)
            .align_y(Vertical::Center)
            .into();
            let parts = r.meta();
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            let meta = fit_meta(l, &parts, room);
            let press = Some(Msg::Model(model::Msg::Select(r.id.clone())));
            two_line_text(l, first, meta, state, press)
        },
        Msg::Scrolled,
    )
}

fn detail(v: &MemoryView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    let Some(r) = m.selected_row() else {
        return empty(l, "Select a record to see it in full.");
    };
    let room = text_room(width);
    let title = l
        .text(r.kind.as_str())
        .size(l.title())
        .color(color(kind_tone(r.kind)))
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
    let mut col = column![
        container(title).padding(iced::Padding::from([0.0, PAD]).top(PAD)),
        container(meta).padding([0.0, PAD]),
        container(l.text(r.text.clone()).wrapping(Wrapping::WordOrGlyph)).padding([GAP, PAD]),
        container(buttons(v, l, r)).padding([GAP, PAD]),
    ];
    if r.stale {
        let say = "Stale: a linked file changed since this was written.";
        col = col.push(container(l.text(say).color(color(theme::MODIFIED))).padding([0.0, PAD]));
    }
    if let Some(c) = m.sync.as_ref().filter(|_| m.sync_of() == Some(&r.id)) {
        let card = share::card(l, c, m.busy, |x| Msg::Model(model::Msg::Card(x)));
        col = col.push(container(card).padding([GAP, PAD]));
    }
    crate::kit::scroll::vertical(col.push(hline(l)))
        .height(Length::Fill)
        .into()
}

pub(crate) const PASSES_TITLE: &str = "Memory passes";
const KIND_TINT: f32 = 0.10;

pub(crate) fn pass_spans<'a>(l: Look, line: &pass::Line) -> Vec<iced::widget::text::Span<'a>> {
    use iced::widget::span;
    let sign = match line.sign {
        '+' => theme::ADDED,
        '−' => theme::REMOVED,
        _ => theme::MODIFIED,
    };
    let mut out = vec![
        span(format!("{} ", line.sign)).color(color(sign)),
        span(line.kind.as_str().to_owned())
            .color(color(kind_tone(line.kind)))
            .font(theme::mono_font())
            .size(crate::views::session::transcript::prose::work_size(l))
            .background(theme::mix(l.surface(), kind_tone(line.kind), KIND_TINT))
            .border(iced::Border {
                radius: l.radius_row().into(),
                ..iced::Border::default()
            })
            .padding(iced::Padding::from([0.0, 4.0])),
        span(" "),
    ];
    for w in &line.words {
        out.push(match w {
            pass::Word::Same(t) => span(format!("{t} ")).color(color(theme::TEXT)),
            pass::Word::Del(t) => span(format!("{t} "))
                .color(color(theme::REMOVED))
                .strikethrough(true),
            pass::Word::Ins(t) => span(format!("{t} ")).color(color(theme::ADDED)),
        });
    }
    out
}

fn passes(v: &MemoryView, l: Look) -> Element<'_, Msg> {
    let m = &v.model;
    let Some(doc) = m.doc.get().filter(|d| !d.passes.is_empty()) else {
        return empty(l, "No memory passes yet.");
    };
    let generation = m.doc.generation();
    let mut col = column![
        container(label_text(l, PASSES_TITLE)).padding(iced::Padding::from([0.0, PAD]).top(PAD))
    ]
    .spacing(GAP / 2.0);
    for p in &doc.passes {
        let undo = (!m.busy).then_some(Msg::Model(model::Msg::Undo {
            generation,
            pass: p.id,
        }));
        let piece = |t: String, ink: u32| -> Element<'_, Msg> {
            l.text(t)
                .size(crate::views::session::transcript::prose::work_size(l))
                .font(theme::mono_font())
                .color(color(ink))
                .wrapping(Wrapping::None)
                .into()
        };
        let mut bits = pass::head_bits(&pass::summary(p)).into_iter();
        let mut pieces: Vec<Element<'_, Msg>> = Vec::new();
        pieces.extend(bits.next().map(|(t, ink)| piece(t, ink)));
        pieces.push(space().width(Length::Fill).into());
        pieces.extend(bits.map(|(t, ink)| piece(t, ink)));
        let head = row![
            container(row(pieces).align_y(Vertical::Center))
                .width(Length::Fill)
                .clip(true),
            ghost(l, pass::UNDO, undo),
        ]
        .spacing(GAP)
        .align_y(Vertical::Center);
        let mut body = column![head].spacing(GAP / 2.0);
        let mut group = None;
        for (ix, line) in pass::lines(p).into_iter().enumerate() {
            if group != Some(line.sign) {
                group = Some(line.sign);
                body = body.push(label_text(l, pass::group(line.sign)));
            }
            let text = iced::widget::rich_text(pass_spans(l, &line))
                .size(l.ui)
                .font(theme::ui_font())
                .wrapping(Wrapping::WordOrGlyph);
            let side: Option<Element<'_, Msg>> = p.line_share(ix).map(|ps| {
                if let Some(b) = ps.badge {
                    return share::chip(l, b);
                }
                let press = (!m.busy).then(|| {
                    Msg::Model(model::Msg::SharePass {
                        generation,
                        id: ps.id.clone(),
                    })
                });
                ghost(l, share::TITLE, press)
            });
            body = body.push(
                row![container(text).width(Length::Fill)]
                    .push(side)
                    .spacing(GAP)
                    .align_y(Vertical::Center),
            );
        }
        col = col.push(container(crate::kit::card::card(l, body)).padding([0.0, PAD]));
    }
    if let Some(c) = m.sync.as_ref() {
        let card = share::card(l, c, m.busy, |x| Msg::Model(model::Msg::Card(x)));
        col = col.push(container(card).padding([GAP, PAD]));
    }
    crate::kit::scroll::vertical(col)
        .height(Length::Fill)
        .into()
}

fn buttons<'a>(v: &MemoryView, l: Look, r: &MemoryRow) -> Element<'a, Msg> {
    let m = &v.model;
    let generation = m.doc.generation();
    let all = r.ops().into_iter().map(|op| {
        let press = (!m.busy).then_some(Msg::Model(model::Msg::Act {
            generation,
            id: r.id.clone(),
            op,
        }));
        let label = op_label(op, m.confirm.as_ref() == Some(&r.id));
        match op {
            Op::Delete => ghost(l, label, press),
            Op::ShareTo => primary(l, label, press),
            Op::Pin | Op::Unpin | Op::KeepPersonal | Op::PublishTeam => secondary(l, label, press),
        }
    });
    row(all).spacing(GAP).wrap().vertical_spacing(GAP).into()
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
