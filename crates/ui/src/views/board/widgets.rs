use iced::alignment::Vertical;
use iced::widget::canvas::{self, Frame, Geometry, Path};
use iced::widget::text::Wrapping;
use iced::widget::{row, space};
use iced::{Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use mono_core::domain::{Stage, TaskId, TaskSource};

use super::Msg;
use super::model::{self, End, Layout, Seg, TaskDoc, stage_word};
use crate::icons::ui::Ui;
use crate::kit::chip::{chip_extra, tag_in, tag_strong, tag_strong_width, tag_width};
use crate::kit::line::HAIRLINE;
use crate::kit::row::{BAR, BAR_PAD, PAD, RowState, SCROLLBAR, caret, guides, list_button};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::{mono_width, ui_width};
use crate::widgets::tree::{INDENT, Row};
use crate::widgets::virtual_list::px;

pub(super) const NEAR: f32 = crate::kit::section::GAP;
pub(super) const GAP: f32 = crate::kit::row::GAP;
pub(super) const NAME_ROWS: f32 = 4.0;

pub(super) const STAGES: [Stage; 6] = [
    Stage::Todo,
    Stage::Doing,
    Stage::Review,
    Stage::Merged,
    Stage::Deployed,
    Stage::Verified,
];

pub(super) fn stage_tone(l: Look, s: Stage) -> u32 {
    match s {
        Stage::Todo => l.ink_muted(),
        Stage::Doing => l.ink_strong(),
        Stage::Review => theme::MODIFIED,
        Stage::Merged | Stage::Verified => theme::ADDED,
        Stage::Deployed => theme::ACCENT,
    }
}

pub(super) use crate::widgets::tag::mr_look;

pub(super) fn stage_tag<'a>(l: Look, s: Stage) -> Element<'a, Msg> {
    if s == Stage::Verified {
        return tag_strong(l, stage_word(s), stage_tone(l, s));
    }
    tag_in(l, None, stage_word(s), stage_tone(l, s))
}

pub(super) fn stage_tag_width(l: Look, s: Stage) -> f32 {
    if s == Stage::Verified {
        return tag_strong_width(l, stage_word(s));
    }
    tag_width(l, stage_word(s), false)
}

pub(crate) fn gutter_id(ix: usize) -> iced::widget::Id {
    iced::widget::Id::from(format!("board-gutter-{ix}"))
}

pub(super) fn source_label(s: &TaskSource) -> &str {
    match s {
        TaskSource::Linear { identifier, .. } => identifier,
        TaskSource::Local => "local",
    }
}

pub(super) fn source_badge<'a>(l: Look, s: &TaskSource) -> Element<'a, Msg> {
    l.text(source_label(s).to_owned())
        .font(theme::mono_font())
        .size(l.meta())
        .color(color(l.ink_muted()))
        .wrapping(Wrapping::None)
        .into()
}

pub(super) fn source_width(l: Look, s: &TaskSource) -> f32 {
    mono_width(source_label(s), l.meta())
}

pub(super) fn chip_label(c: &model::Chip) -> String {
    let state = c.mr().map_or("no MR", |s| mr_look(s).0);
    format!("{} · {} · {state}", c.repo_name, c.workstream.branch)
}

pub(super) fn jump(c: &model::Chip) -> Msg {
    Msg::Model(model::Msg::Chip {
        repo: c.workstream.repo,
        branch: c.workstream.branch.clone(),
    })
}

pub(super) fn chip<'a>(l: Look, c: &model::Chip) -> Element<'a, Msg> {
    crate::kit::chip::chip(l, None, chip_label(c), false, jump(c))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trail {
    Nothing,
    Chips,
    Count,
}

pub(super) struct Parts<'s> {
    pub(super) lead: f32,
    pub(super) name: &'s str,
    pub(super) source: f32,
    pub(super) chips: &'s [String],
    pub(super) selected: bool,
}

fn count_width(l: Look, n: usize) -> f32 {
    tag_width(l, &n.to_string(), true)
}

pub(super) fn fit(l: Look, room: f32, p: &Parts<'_>) -> (Trail, f32) {
    let rest = room - p.lead - GAP - p.source;
    if p.chips.is_empty() {
        return (Trail::Nothing, rest.max(0.0));
    }
    let chips: f32 = p
        .chips
        .iter()
        .map(|c| GAP + chip_extra(l, false, false) + ui_width(c, l.meta()))
        .sum();
    let name = ui_width(p.name, l.ui);
    let beside = rest - chips;
    if name <= beside || (p.selected && beside >= l.row_h() * NAME_ROWS) {
        return (Trail::Chips, beside.max(0.0));
    }
    let count = GAP + count_width(l, p.chips.len());
    (Trail::Count, (rest - count).max(0.0))
}

pub(super) fn content_room(width: f32) -> f32 {
    (width - BAR - BAR_PAD - PAD - SCROLLBAR).max(0.0)
}

pub(super) fn lead_width(l: Look, depth: usize, stage: Stage) -> f32 {
    px(depth, INDENT) + l.meta() + NEAR + stage_tag_width(l, stage) + GAP
}

pub(super) struct Tree<'a> {
    pub(super) l: Look,
    pub(super) laid: &'a Layout,
    pub(super) gutter: f32,
    pub(super) width: f32,
    pub(super) selected: Option<usize>,
    pub(super) strong: Option<(usize, std::ops::Range<usize>)>,
}

impl<'a> Tree<'a> {
    pub(super) fn row(&self, ix: usize, r: &'a Row<TaskId>, t: &'a TaskDoc) -> Element<'a, Msg> {
        let l = self.l;
        let on = self.selected == Some(ix);
        let labels: Vec<String> = t.chips.iter().map(chip_label).collect();
        let parts = Parts {
            lead: lead_width(l, r.depth, t.stage),
            name: &r.label,
            source: source_width(l, &t.task.source),
            chips: &labels,
            selected: on,
        };
        let (trail, room) = fit(l, content_room(self.width), &parts);
        let measure = |s: &str| ui_width(s, l.ui);
        let tone = if on { l.ink_strong() } else { l.ink() };
        let strong = self
            .strong
            .as_ref()
            .filter(|(_, rows)| rows.contains(&ix))
            .map(|(level, _)| *level);
        let toggle = r
            .has_children
            .then_some(Msg::Model(model::Msg::Toggle(r.id)));
        let mut line = row![
            guides(l, r.depth, strong),
            caret(l, r.has_children, r.expanded, toggle),
            space().width(NEAR),
            stage_tag(l, t.stage),
            space().width(GAP),
            l.text(elide_to(&r.label, room, &measure))
                .color(color(tone))
                .wrapping(Wrapping::None),
            space().width(Length::Fill),
        ]
        .height(l.row_h())
        .align_y(Vertical::Center);
        match trail {
            Trail::Nothing => {}
            Trail::Chips => {
                for c in &t.chips {
                    line = line.push(space().width(GAP)).push(chip(l, c));
                }
            }
            Trail::Count => {
                let n = t.chips.len().to_string();
                line = line.push(space().width(GAP)).push(crate::kit::chip::tag(
                    l,
                    Some(Ui::GitBranch),
                    n,
                ));
            }
        }
        line = line
            .push(space().width(GAP))
            .push(source_badge(l, &t.task.source));
        let state = if on {
            RowState::Selected
        } else {
            RowState::Rest
        };
        let press = Some(Msg::Model(model::Msg::Select(r.id)));
        let body = iced::widget::container(list_button(l, line, state, press)).width(self.width);
        if self.gutter <= 0.0 {
            return body.into();
        }
        let hot = self
            .selected
            .map(|s| self.laid.edges.iter().map(|e| e.touches(s)).collect());
        let cell = iced::widget::canvas(EdgeCell {
            segs: model::cell(&self.laid.edges, ix),
            hot: hot.unwrap_or_default(),
            width: self.gutter,
            lane: l.lane(),
            look: l,
        })
        .width(self.gutter)
        .height(l.row_h());
        let cell = iced::widget::container(cell).id(gutter_id(ix));
        row![cell, body].into()
    }
}

struct EdgeCell {
    segs: Vec<Seg>,
    hot: Vec<bool>,
    width: f32,
    lane: f32,
    look: Look,
}

impl<M> canvas::Program<M> for EdgeCell {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let mid = bounds.height / 2.0;
        let dot = self.lane / 2.0 - 1.5 * HAIRLINE;
        for s in &self.segs {
            let hot = self.hot.get(s.edge).copied().unwrap_or(false);
            let paint = color(if hot {
                theme::ACCENT
            } else {
                self.look.ink_muted()
            });
            let x = self.width - px(s.lane, self.lane) - self.lane / 2.0;
            let w = if hot { 2.0 * HAIRLINE } else { HAIRLINE };
            let mut vertical = |from: f32, to: f32| {
                frame.fill_rectangle(
                    Point::new(x - w / 2.0, from),
                    Size::new(w, to - from),
                    paint,
                );
            };
            if s.up {
                vertical(0.0, mid);
            }
            if s.down {
                vertical(mid, bounds.height);
            }
            if let Some(end) = s.end {
                frame.fill_rectangle(
                    Point::new(x, mid - w / 2.0),
                    Size::new(self.width - x, w),
                    paint,
                );
                if end == End::Blocked {
                    frame.fill(&Path::circle(Point::new(self.width - dot, mid), dot), paint);
                }
            }
        }
        vec![frame.into_geometry()]
    }
}
