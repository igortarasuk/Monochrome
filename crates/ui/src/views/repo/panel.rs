use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row};
use iced::{Element, Length};

use super::diff::DiffKey;
use super::model::{self, ConflictRow, Explain, PanelAct, PanelKind, PanelState, Section};
use mono_git::state::Op;

use super::{List, Msg};
use crate::kit;
use crate::theme::{self, Look, color};
use crate::widgets::virtual_list::{VirtualList, px};

pub(super) const MAX_CONFLICT_ROWS: usize = 8;

pub(super) struct Ctx<'a> {
    pub state: &'a PanelState,
    pub notice: Option<&'a str>,
    pub conflicts: &'a VirtualList,
    pub resolving: bool,
}

fn press(state: &PanelState, act: PanelAct) -> Msg {
    model::Msg::Panel {
        generation: state.generation,
        act,
    }
    .into()
}

pub(super) fn header<'a>(l: Look, ctx: &Ctx<'_>) -> Element<'a, Msg> {
    let mut col = column![
        l.text(ctx.state.title.clone())
            .color(color(theme::TEXT_STRONG))
    ]
    .spacing(2);
    if let Some(d) = &ctx.state.detail {
        col = col.push(l.text(d.clone()).color(color(theme::TEXT_MUTED)));
    }
    if let Some(n) = ctx.notice {
        col = col.push(l.text(n.to_owned()).color(color(theme::ERROR)));
    }
    col.into()
}

pub(super) fn explain<'a>(l: Look, e: &Explain) -> Element<'a, Msg> {
    let mut lines = column![l.text(e.text.clone()).color(color(theme::TEXT_FAINT))];
    if let Some(link) = e.link {
        lines = lines.push(
            button(l.text(link.label()).color(color(theme::ACCENT)))
                .padding(0)
                .style(button::text)
                .on_press(Msg::OpenRepoSettings),
        );
    }
    lines.into()
}

pub(super) fn conflicts<'a>(l: Look, ctx: &Ctx<'_>) -> Option<Element<'a, Msg>> {
    let rows = &ctx.state.conflicts;
    if rows.is_empty() {
        return None;
    }
    let state = ctx.state;
    let height = px(rows.len().min(MAX_CONFLICT_ROWS), l.row_h());
    let list = ctx.conflicts.view(
        rows.len(),
        |ix| conflict_row(l, state, &rows[ix]),
        |v| Msg::Scrolled(List::Conflicts, v),
    );
    Some(
        column![
            l.text(format!("Conflicted ({})", rows.len()))
                .color(color(theme::TEXT_MUTED)),
            container(list).height(height)
        ]
        .spacing(2)
        .into(),
    )
}

fn conflict_row<'a>(l: Look, state: &PanelState, c: &ConflictRow) -> Element<'a, Msg> {
    let select = model::Msg::Select(DiffKey::Path {
        section: Section::Conflicted,
        path: c.path.clone(),
    });
    let mut line = row![
        button(
            row![
                l.text(c.path.clone()).wrapping(Wrapping::None),
                l.text(c.label)
                    .size(l.mono)
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None),
            ]
            .spacing(6)
        )
        .padding(0)
        .width(Length::Fill)
        .style(|t, s| {
            let mut st = button::text(t, s);
            st.text_color = color(theme::TEXT);
            st
        })
        .on_press(select.into()),
    ]
    .spacing(6)
    .height(l.row_h())
    .align_y(iced::alignment::Vertical::Center);
    if c.stage {
        let b = button(
            l.text("resolved")
                .size(l.mono)
                .color(color(if state.running {
                    theme::TEXT_FAINT
                } else {
                    theme::ACCENT
                })),
        )
        .padding([0, 4])
        .style(button::text);
        line = line.push(if state.running {
            b
        } else {
            b.on_press(press(state, PanelAct::Stage(c.path.clone())))
        });
    }
    line.into()
}

pub(super) fn primary_of(buttons: &[model::PanelButton]) -> Option<usize> {
    buttons.iter().position(|b| {
        matches!(
            b.op,
            Op::Commit
                | Op::RebaseContinue
                | Op::MergeContinue
                | Op::Checkout
                | Op::CreateBranchForTask
        )
    })
}

pub(super) fn buttons<'a>(l: Look, ctx: &Ctx<'_>) -> Option<Element<'a, Msg>> {
    let state = ctx.state;
    if state.buttons.is_empty() {
        return None;
    }
    let mut line = row![].spacing(4);
    let mut why: Vec<&'static str> = Vec::new();
    let first = primary_of(&state.buttons);
    for (ix, b) in state.buttons.iter().enumerate() {
        let forward = first == Some(ix);
        let go = match b.blocked {
            None => Some(press(state, PanelAct::Op(b.op))),
            Some(r) => {
                if !why.contains(&r) {
                    why.push(r);
                }
                None
            }
        };
        line = line.push(if forward {
            kit::button::primary(l, b.label.clone(), go)
        } else {
            kit::button::secondary(l, b.label.clone(), go)
        });
    }
    let mut col = column![line].spacing(2);
    for r in why {
        col = col.push(l.text(r).color(color(theme::TEXT_FAINT)));
    }
    Some(col.into())
}

pub(super) fn resolve<'a>(l: Look, ctx: &Ctx<'_>) -> Option<Element<'a, Msg>> {
    let state = ctx.state;
    if !matches!(
        state.kind,
        PanelKind::Rebase | PanelKind::Merge | PanelKind::Pick
    ) {
        return None;
    }
    let go = (!state.running && !ctx.resolving).then(|| press(state, PanelAct::Resolve));
    Some(kit::button::secondary(l, "Resolve with agent", go))
}

pub(super) fn stack<'a>(
    l: Look,
    ctx: &Ctx<'_>,
    middle: Option<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    let mut col = column![header(l, ctx)].spacing(theme::MAX_PAD / 2.0);
    if let Some(m) = middle {
        col = col.push(m);
    }
    if let Some(e) = &ctx.state.explain {
        col = col.push(explain(l, e));
    }
    if let Some(c) = conflicts(l, ctx) {
        col = col.push(c);
    }
    if let Some(b) = buttons(l, ctx) {
        col = col.push(b);
    }
    if let Some(r) = resolve(l, ctx) {
        col = col.push(r);
    }
    if ctx.state.running {
        col = col.push(l.text("running…").color(color(theme::TEXT_MUTED)));
    }
    col.into()
}
