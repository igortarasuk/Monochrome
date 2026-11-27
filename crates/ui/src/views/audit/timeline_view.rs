use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Border, Element, Length};

use super::model;
use super::trace::{Lane, Step, Totals};
use super::view::{cut, widths};
use super::{AuditView, Msg};
use crate::kit::input::field;
use crate::kit::line::{hline, vline};
use crate::kit::notice::empty;
use crate::kit::row::{GAP, PAD, RowState, SCROLLBAR, list_button};
use crate::theme::{self, Look, color};

pub(crate) const TIMELINE_ID: &str = "audit-timeline";
const INDENT: f32 = 14.0;
const BAR_H: f32 = 8.0;
const BAR_MIN: f32 = 2.0;
const LABEL_EMS: f32 = 9.0;

pub(crate) fn span_label(secs: f64) -> String {
    if secs < 10.0 {
        return format!("{secs:.1}s");
    }
    let whole = secs.round();
    if whole < 60.0 {
        return format!("{whole:.0}s");
    }
    let (m, s) = ((whole / 60.0).floor(), whole % 60.0);
    if m < 60.0 {
        return format!("{m:.0}m {s:.0}s");
    }
    format!("{:.0}h {:.0}m", (m / 60.0).floor(), m % 60.0)
}

#[allow(clippy::cast_precision_loss, reason = "a label, three digits shown")]
pub(crate) fn tokens_label(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}K", n as f64 / 1e3).replace(".0K", "K"),
        _ => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub(crate) fn totals_line(session: &str, t: &Totals) -> String {
    let mut parts = vec![
        format!("Session {session}"),
        span_label(t.seconds),
        format!("{} tokens", tokens_label(t.tokens)),
        plural(t.model_calls, "model call", "model calls"),
        plural(t.tool_calls, "tool call", "tool calls"),
    ];
    if t.hits > 0 {
        parts.push(format!("{} masked", t.hits));
    }
    if t.errors > 0 {
        parts.push(plural(t.errors, "error", "errors"));
    }
    parts.join(" · ")
}

pub(crate) fn step_label(s: &Step) -> String {
    let mut parts = vec![if s.open {
        "running".to_owned()
    } else {
        span_label(s.to - s.from)
    }];
    parts.extend(s.tokens.map(|t| format!("{} tok", tokens_label(t))));
    if s.hits > 0 {
        parts.push(format!("{} masked", s.hits));
    }
    if s.failed {
        parts.push("failed".to_owned());
    }
    parts.join(" · ")
}

#[allow(clippy::cast_possible_truncation, reason = "pixels in a pane")]
pub(crate) fn bar(s: &Step, total: f64, room: f32) -> (f32, f32) {
    if total <= 0.0 || room <= 0.0 {
        return (0.0, BAR_MIN.min(room.max(0.0)));
    }
    let scale = f64::from(room) / total;
    let left = ((s.from * scale) as f32).clamp(0.0, room);
    let width = (((s.to - s.from) * scale) as f32)
        .max(BAR_MIN)
        .min(room - left);
    (left, width.max(0.0))
}

fn tone(s: &Step) -> u32 {
    match (s.failed, s.lane) {
        (true, _) => theme::ERROR,
        (false, Lane::Model) => theme::TEXT_FAINT,
        (false, Lane::Tool) => theme::ACCENT,
        (false, Lane::Agent) => theme::TAG,
    }
}

impl AuditView {
    pub(super) fn timeline_page(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let picked = self.model.selected().is_some();
        let (list_w, detail_w) = widths(width, picked);
        let mut body = row![
            container(self.timeline_view(l, list_w))
                .width(list_w)
                .height(Length::Fill)
                .clip(true)
        ];
        if let Some(d) = self.detail_view(l, detail_w) {
            body = body.push(vline(l)).push(
                container(d)
                    .id(super::view::DETAIL_ID)
                    .width(detail_w)
                    .height(Length::Fill)
                    .clip(true),
            );
        }
        let q = self.model.query();
        let session = field(l, "Session id, else the latest", &q.session, |t| {
            Msg::Model(model::Msg::Session(t))
        });
        column![
            container(session).padding(PAD),
            hline(l),
            body.height(Length::Fill)
        ]
        .into()
    }

    fn timeline_view(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let room = (width - 2.0 * PAD).max(0.0);
        let (label, body): (String, Element<'_, Msg>) = match self.model.trace() {
            None => (
                "Reading…".to_owned(),
                container(empty(l, "Reading the session…"))
                    .center_y(Length::Fill)
                    .into(),
            ),
            Some(Err(e)) => (
                String::new(),
                container(empty(l, e)).center_y(Length::Fill).into(),
            ),
            Some(Ok((session, t))) if t.steps.is_empty() => (
                totals_line(session, &t.totals),
                container(empty(l, "No model or tool steps in this session"))
                    .center_y(Length::Fill)
                    .into(),
            ),
            Some(Ok((session, t))) => (
                totals_line(session, &t.totals),
                self.timeline.view(
                    t.steps.len(),
                    |ix| self.step_row(l, &t.steps[ix], t.totals.seconds, width),
                    Msg::TimelineScrolled,
                ),
            ),
        };
        let bar = container(
            l.text(cut(&label, room, l.meta()))
                .size(l.meta())
                .color(color(theme::TEXT_MUTED))
                .wrapping(Wrapping::None),
        )
        .padding([0.0, PAD])
        .center_y(l.ctrl());
        column![bar, hline(l), container(body).height(Length::Fill)].into()
    }

    fn step_row<'a>(&'a self, l: Look, s: &'a Step, total: f64, width: f32) -> Element<'a, Msg> {
        let selected = self.model.selected().is_some_and(|x| x.id == s.event);
        let inner = (width - SCROLLBAR - 2.0 * PAD).max(0.0);
        let name_w = (inner * 0.32).clamp(96.0, 280.0).min(inner);
        #[allow(clippy::cast_precision_loss, reason = "a nesting depth")]
        let indent = (s.depth as f32 * INDENT).min(name_w / 2.0);
        let name_tone = if selected {
            theme::TEXT_STRONG
        } else {
            theme::TEXT
        };
        let name = row![
            space().width(indent),
            l.text(cut(&s.name, (name_w - indent).max(0.0), l.ui))
                .color(color(name_tone))
                .wrapping(Wrapping::None),
        ];
        let label_w = l.meta() * LABEL_EMS;
        let lane_room = (inner - name_w - GAP - label_w).max(0.0);
        let (left, w) = bar(s, total, lane_room);
        let fill = color(tone(s));
        let mark = container(space().width(w).height(BAR_H)).style(move |_| container::Style {
            background: Some(fill.into()),
            border: Border {
                radius: l.radius_row().into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
        let label_tone = if s.failed {
            theme::ERROR
        } else if s.hits > 0 {
            theme::MODIFIED
        } else {
            theme::TEXT_MUTED
        };
        let lane = row![
            space().width(left),
            mark,
            l.text(step_label(s))
                .size(l.meta())
                .color(color(label_tone))
                .wrapping(Wrapping::None),
        ]
        .spacing(GAP / 2.0)
        .align_y(Vertical::Center);
        let face = row![container(name).width(name_w).clip(true), lane]
            .spacing(GAP)
            .align_y(Vertical::Center);
        let state = if selected {
            RowState::Selected
        } else {
            RowState::Rest
        };
        list_button(l, face, state, Some(Msg::Model(model::Msg::Press(s.event))))
    }
}

#[cfg(test)]
mod tests;
