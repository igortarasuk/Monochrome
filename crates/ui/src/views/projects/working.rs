use iced::Element;
use iced::widget::text::Wrapping;
use iced::widget::{column, container};
use mono_core::domain::RepoId;

use super::Msg;
use crate::kit::avatar::{self, Face};
use crate::kit::{row, section};
use crate::theme::{Look, color};
use crate::views::repo::chrome::ui_width;
use crate::views::session::model::TabId;
use crate::widgets::virtual_list::{VirtualList, px};

pub(crate) const SHOWN_FROM: usize = 1;
pub(crate) const MAX_ROWS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Working {
    pub(crate) repo: RepoId,
    pub(crate) tab: TabId,
    pub(crate) title: String,
    pub(crate) project: String,
    pub(crate) avatar: avatar::State,
    pub(crate) face: Face,
}

pub(crate) fn label(n: usize) -> String {
    format!("Working {n}")
}

fn row_view<'a>(l: Look, w: &Working, width: f32) -> Element<'a, Msg> {
    let t = row::tones(l, false, true);
    let project = ui_width(&w.project, l.meta()) + row::GAP;
    let room = super::line_room(width) - avatar::side(l) - row::GAP - project;
    let label = t.label;
    row::nav_row(
        l,
        avatar::view(l, w.face, w.avatar),
        super::name_label(l, &w.title, "", room.max(0.0), move |s| {
            l.text(s).color(label)
        }),
        Some(
            l.text(w.project.clone())
                .size(l.meta())
                .color(color(l.ink_faint()))
                .wrapping(Wrapping::None)
                .into(),
        ),
        false,
        Some(Msg::OpenSession(w.repo, w.tab)),
    )
}

pub(crate) fn section<'a>(
    l: Look,
    rows: &[Working],
    list: &VirtualList,
    width: f32,
) -> Option<Element<'a, Msg>> {
    if rows.len() < SHOWN_FROM {
        return None;
    }
    let header = section::section_label(l, &label(rows.len()), None);
    let body = list.view(
        rows.len(),
        |ix| row_view(l, &rows[ix], width),
        Msg::WorkingScrolled,
    );
    let body = container(body).height(px(rows.len().min(MAX_ROWS), list.row_height()));
    Some(column![header, body].into())
}

#[cfg(test)]
mod tests;
