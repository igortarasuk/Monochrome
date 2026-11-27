use std::sync::Arc;

use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{Canvas, column, container, row, stack};
use iced::{Element, Length, Size};

use super::chrome::{ui_width, width_in};
use super::plexus::{self, Plexus};
use crate::keymap::{self, Action};
use crate::kit::chip::{tag_in, tag_width};
use crate::layout::{Pane, elide_to};
use crate::theme::{self, Look, color};
use crate::widgets::pixmap::Pixmap;

pub(crate) const SHORTCUTS: [Action; 8] = [
    Action::OpenPalette,
    Action::OpenProjects,
    Action::OpenFile,
    Action::SearchProject,
    Action::History,
    Action::TogglePane(Pane::Workspace),
    Action::OpenSettings,
    Action::TogglePane(Pane::Rail),
];

pub(crate) const WORDMARK: &str = "Monochrome";
const MARK_SCALE: f32 = 3.0;
const COL_GAP: f32 = 2.0 * theme::MAX_PAD;
const ROW_GAP: f32 = theme::MAX_PAD / 2.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Backdrop<'a> {
    pub(crate) picture: Option<&'a Arc<Pixmap>>,
    pub(crate) projects: &'a [String],
    pub(crate) focused: bool,
}

impl Backdrop<'_> {
    #[cfg(test)]
    pub(crate) const PLAIN: Backdrop<'static> = Backdrop {
        picture: None,
        projects: &[],
        focused: true,
    };
}

pub(crate) fn rows() -> Vec<(String, String)> {
    let table = keymap::bindings();
    SHORTCUTS
        .iter()
        .filter_map(|a| {
            let (_, chord) = table.iter().find(|(b, _)| b == a)?;
            chord.map(|c| (a.title(), c.label()))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Plan {
    pub(crate) mark: Option<(f32, f32)>,
    pub(crate) action_w: f32,
    pub(crate) keys_w: f32,
    pub(crate) two: bool,
    pub(crate) rows: Vec<(String, String)>,
    pub(crate) more: Option<String>,
    pub(crate) block: Size,
}

fn mark_font() -> iced::Font {
    theme::ui_font()
}

fn pad(side: f32) -> f32 {
    theme::DOC_PAD.min((side / 10.0).floor()).max(0.0)
}

pub(crate) fn more_line(n: usize) -> String {
    format!("+{n} more")
}

fn list_h(l: Look, k: usize, pitch: f32, more: bool) -> f32 {
    let n = to_f32(k);
    let rows = n * pitch + (n - 1.0).max(0.0) * ROW_GAP;
    match (more, k) {
        (false, _) => rows,
        (true, 0) => l.row_h(),
        (true, _) => rows + ROW_GAP + l.row_h(),
    }
}

pub(crate) fn plan(l: Look, rows: &[(String, String)], pane: Size) -> Plan {
    let room = (pane.width - 2.0 * pad(pane.width)).max(0.0);
    let avail = (pane.height - 2.0 * pad(pane.height)).max(0.0);
    let full = MARK_SCALE * l.title();
    let full_w = width_in(WORDMARK, full, mark_font()).ceil();
    let size = if full_w <= room {
        full
    } else {
        (full * room / full_w).floor()
    };
    let mut mark = (size >= l.ui).then(|| (size, (size * 1.3).ceil()));
    let title = |s: &str| ui_width(s, l.ui);
    let widest =
        |w: &dyn Fn(&(String, String)) -> f32| rows.iter().map(w).fold(0.0f32, f32::max).ceil();
    let action_full = widest(&|r| title(&r.0));
    let keys_full = widest(&|r| tag_width(l, &r.1, false));
    let two = action_full + COL_GAP + keys_full <= room;
    let (action_w, keys_w) = if two {
        (action_full, keys_full)
    } else {
        (action_full.min(room), keys_full.min(room))
    };
    let mut shown: Vec<(String, String)> = rows
        .iter()
        .filter(|(_, k)| tag_width(l, k, false) <= keys_w)
        .map(|(a, k)| (elide_to(a, action_w, &title), k.clone()))
        .filter(|(a, _)| a != "…")
        .collect();
    let pitch = if two { l.chip() } else { l.row_h() + l.chip() };
    let list = |k: usize| list_h(l, k, pitch, k < rows.len());
    let with_mark = |m: Option<(f32, f32)>, h: f32| match m {
        Some((_, mh)) if h > 0.0 => mh + theme::DOC_PAD + h,
        Some((_, mh)) => mh,
        None => h,
    };
    if with_mark(mark, list(shown.len())) > avail {
        mark = None;
    }
    while !shown.is_empty() && list(shown.len()) > avail {
        shown.pop();
    }
    let left = rows.len() - shown.len();
    let more = (left > 0 && list(shown.len()) <= avail)
        .then(|| elide_to(&more_line(left), room, &|s| ui_width(s, l.meta())));
    let list_w = if shown.is_empty() {
        0.0
    } else if two {
        action_w + COL_GAP + keys_w
    } else {
        action_w.max(keys_w)
    };
    let more_w = more
        .as_deref()
        .map_or(0.0, |m| ui_width(m, l.meta()).ceil());
    let mark_w = mark.map_or(0.0, |(s, _)| (full_w * s / full).ceil());
    let height = list_h(l, shown.len(), pitch, more.is_some());
    let height = if shown.is_empty() && more.is_none() {
        0.0
    } else {
        height
    };
    Plan {
        block: Size::new(
            mark_w.max(list_w).max(more_w).min(room),
            with_mark(mark, height),
        ),
        mark,
        action_w,
        keys_w,
        two,
        rows: shown,
        more,
    }
}

#[allow(clippy::cast_precision_loss, reason = "row counts are tiny")]
fn to_f32(n: usize) -> f32 {
    n as f32
}

fn mark<'a, M: 'a>(l: Look, (size, height): (f32, f32)) -> Element<'a, M> {
    l.text(WORDMARK)
        .size(size)
        .font(mark_font())
        .color(color(theme::TEXT_FAINT))
        .wrapping(Wrapping::None)
        .height(height)
        .into()
}

fn shortcut<'a, M: 'a>(l: Look, p: &Plan, action: &str, keys: &str) -> Element<'a, M> {
    let label = container(
        l.text(action.to_owned())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
    )
    .align_y(Vertical::Center)
    .width(p.action_w)
    .clip(true);
    let chip = container(tag_in(l, None, keys.to_owned(), theme::TEXT))
        .width(p.keys_w)
        .clip(true);
    if p.two {
        row![label.height(l.chip()), chip]
            .spacing(COL_GAP)
            .height(l.chip())
            .into()
    } else {
        column![label.height(l.row_h()), chip].into()
    }
}

fn block<'a, M: 'a>(l: Look, p: &Plan) -> Element<'a, M> {
    let mut list = p.rows.iter().fold(column![].spacing(ROW_GAP), |c, (a, k)| {
        c.push(shortcut(l, p, a, k))
    });
    if let Some(more) = &p.more {
        let line = l
            .text(more.clone())
            .size(l.meta())
            .color(color(theme::TEXT_FAINT))
            .wrapping(Wrapping::None);
        list = list.push(container(line).height(l.row_h()).align_y(Vertical::Center));
    }
    let mut body = column![]
        .spacing(theme::DOC_PAD)
        .align_x(iced::Alignment::Center);
    if let Some(m) = p.mark {
        body = body.push(mark(l, m));
    }
    if !p.rows.is_empty() || p.more.is_some() {
        body = body.push(list);
    }
    container(body)
        .width(p.block.width)
        .height(p.block.height)
        .clip(true)
        .into()
}

pub(crate) fn view<'a, M: 'a>(
    l: Look,
    rows: Vec<(String, String)>,
    plexus: Option<Plexus>,
) -> Element<'a, M> {
    iced::widget::responsive(move |size| {
        let p = plan(l, &rows, size);
        let front = container(block(l, &p)).center(Length::Fill);
        match &plexus {
            Some(graph) if plexus::fits(l, size, p.block) => {
                let graph = Plexus {
                    block: p.block,
                    ..graph.clone()
                };
                let canvas = Canvas::new(graph).width(Length::Fill).height(Length::Fill);
                stack![canvas, front].into()
            }
            _ => front.into(),
        }
    })
    .into()
}

pub(crate) fn labels(l: Look, projects: &[String], sessions: &[String]) -> Vec<(String, f32)> {
    let room = l.side() / 2.0;
    let width = |s: &str| ui_width(s, l.meta());
    let mut out = Vec::new();
    let (mut p, mut s) = (projects.iter(), sessions.iter());
    while out.len() < plexus::LABELS {
        let (a, b) = (p.next(), s.next());
        if a.is_none() && b.is_none() {
            break;
        }
        out.extend(a.into_iter().chain(b).map(|t| elide_to(t, room, &width)));
    }
    out.truncate(plexus::LABELS);
    out.into_iter()
        .map(|t| {
            let w = width(&t).ceil();
            (t, w)
        })
        .collect()
}

pub(crate) fn session_label(id: mono_core::domain::SessionId) -> String {
    let hex = id.0.simple().to_string();
    hex[hex.len() - 8..].to_owned()
}

pub(crate) fn seed(repo: mono_core::domain::RepoId, group: u32) -> u64 {
    let (hi, lo) = repo.0.as_u64_pair();
    hi ^ lo.rotate_left(17) ^ u64::from(group).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

#[cfg(test)]
mod tests;
