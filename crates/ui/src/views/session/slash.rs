use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{container, row};
use iced::{Element, Length};

use super::model::TabId;
use crate::kit::{self, row::RowState};
use crate::palette::filter;
use crate::theme::{self, Look, color};
use crate::widgets::virtual_list::{Port, VirtualList};

const LIST_ID: &str = "session-slash";
const ROWS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Act {
    Move(isize),
    Pick(usize),
    Accept,
    Close,
    Scrolled(Port),
}

pub(crate) fn typed(text: &str) -> Option<&str> {
    let one = text.trim_end_matches('\n');
    let rest = one.strip_prefix('/')?;
    (!rest.contains(char::is_whitespace)).then_some(rest)
}

#[derive(Debug)]
pub(crate) struct Suggest {
    pub(crate) tab: TabId,
    names: Vec<String>,
    matches: Vec<usize>,
    selected: usize,
    list: VirtualList,
}

impl Suggest {
    pub(crate) fn open(tab: TabId, names: Vec<String>, query: &str) -> Option<Self> {
        let matches = filter(query, &names);
        (!matches.is_empty()).then(|| Self {
            tab,
            names,
            matches,
            selected: 0,
            list: VirtualList::rows(LIST_ID),
        })
    }

    pub(crate) fn retype(&mut self, query: &str) -> bool {
        self.matches = filter(query, &self.names);
        self.selected = 0;
        !self.matches.is_empty()
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
    }

    pub(crate) fn move_selection<M: Send + 'static>(&mut self, delta: isize) -> iced::Task<M> {
        let last = self.matches.len() - 1;
        self.selected = self.selected.saturating_add_signed(delta).min(last);
        self.list.reveal(self.selected, self.matches.len())
    }

    pub(crate) fn select(&mut self, ix: usize) {
        if ix < self.matches.len() {
            self.selected = ix;
        }
    }

    pub(crate) fn scrolled(&mut self, viewport: Port) {
        self.list.scrolled(viewport);
    }

    pub(crate) fn selected(&self) -> &str {
        &self.names[self.matches[self.selected]]
    }

    #[cfg(test)]
    pub(crate) fn matching(&self) -> Vec<&str> {
        self.matches
            .iter()
            .map(|ix| self.names[*ix].as_str())
            .collect()
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Act> {
        let rows = self.list.view(
            self.matches.len(),
            |ix| {
                let name = self.names[self.matches[ix]].as_str();
                let state = RowState::of(ix == self.selected, true, false);
                name_row(l, name, state, Act::Pick(ix))
            },
            Act::Scrolled,
        );
        #[allow(
            clippy::cast_precision_loss,
            reason = "a row count under ten, as pixels"
        )]
        let height = l.row_h() * self.matches.len().min(ROWS) as f32;
        container(rows).height(height).into()
    }
}

fn name_row<'a, M: Clone + 'a>(
    l: Look,
    name: &'a str,
    state: RowState,
    press: M,
) -> Element<'a, M> {
    let tones = kit::row::tones(state.selected(), true);
    let (plugin, command) = name.split_once(':').unwrap_or(("", name));
    let line = row![
        l.text(format!("/{command}"))
            .color(tones.label)
            .wrapping(Wrapping::None)
            .width(Length::Fill),
        l.text(plugin)
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
    ]
    .spacing(kit::row::GAP)
    .align_y(Vertical::Center);
    kit::row::list_button(l, line, state, Some(press))
}

#[cfg(test)]
mod tests;
