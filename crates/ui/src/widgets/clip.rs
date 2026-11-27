use iced::{Element, Point};

use super::menu::{self, Item, Nav, Placement};
use crate::theme::Look;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Copy,
    Paste,
    SelectAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    Terminal { plain: bool },
    Editor,
    Text,
}

pub(crate) const NOTHING: &str = "nothing selected";

pub(crate) fn items(surface: Surface, selected: bool) -> Vec<Item<Act, ()>> {
    use crate::keymap::keys;
    let copy = |hint: &str| {
        let row = Item::act("Copy", Act::Copy).hint(hint);
        if selected { row } else { row.disabled(NOTHING) }
    };
    match surface {
        Surface::Terminal { plain } => {
            let (c, v) = if cfg!(target_os = "macos") {
                ("Cmd+C", "Cmd+V")
            } else if plain {
                ("Ctrl+C", "Ctrl+V")
            } else {
                ("Ctrl+Shift+C", "Ctrl+Shift+V")
            };
            vec![
                copy(c),
                Item::act("Paste", Act::Paste).hint(v),
                Item::Sep,
                Item::act("Select all", Act::SelectAll),
            ]
        }
        Surface::Editor => vec![
            copy(&keys("Ctrl+C")),
            Item::act("Paste", Act::Paste).hint(&keys("Ctrl+V")),
            Item::Sep,
            Item::act("Select all", Act::SelectAll).hint(&keys("Ctrl+A")),
        ],
        Surface::Text => vec![
            copy(&keys("Ctrl+C")),
            Item::act("Select all", Act::SelectAll),
        ],
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Open<T> {
    pub(crate) target: T,
    pub(crate) surface: Surface,
    pub(crate) at: Point,
    pub(crate) selected: bool,
    pub(crate) nav: Nav,
}

impl<T> Open<T> {
    pub(crate) fn new(target: T, surface: Surface, at: Point, selected: bool) -> Self {
        Self {
            target,
            surface,
            at,
            selected,
            nav: Nav::default(),
        }
    }

    pub(crate) fn view<'a>(&self, l: Look) -> Element<'a, menu::Msg<Act>> {
        let rows = items(self.surface, self.selected);
        menu::view_plain(l, rows, self.nav.clone(), Placement::At(self.at))
    }
}

pub(crate) fn step<T>(open: &mut Option<Open<T>>, m: menu::Msg<Act>) -> Option<(T, Act)> {
    match m {
        menu::Msg::Act(act) => open.take().map(|o| (o.target, act)),
        menu::Msg::Hover(path) | menu::Msg::Open(path) => {
            if let Some(o) = open {
                o.nav.hover(&path);
            }
            None
        }
        menu::Msg::Dismiss => {
            *open = None;
            None
        }
    }
}

pub(crate) fn is_letter(
    key: &iced::keyboard::Key,
    physical: iced::keyboard::key::Physical,
    letter: char,
) -> bool {
    key.to_latin(physical)
        .is_some_and(|c| c.eq_ignore_ascii_case(&letter))
}

#[cfg(test)]
mod tests;
