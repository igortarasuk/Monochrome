use iced::{Element, Point, Task};

use super::model::TabId;
use super::{Msg, SessionView};
use crate::theme::Look;
use crate::widgets::clip::{self, Act, Open, Surface};
use crate::widgets::menu;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipOn {
    Shell(TabId),
    Transcript(TabId),
}

impl ClipOn {
    fn tab(self) -> TabId {
        match self {
            ClipOn::Shell(id) | ClipOn::Transcript(id) => id,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pick {
    pub(crate) on: ClipOn,
    pub(crate) text: Option<String>,
}

impl Pick {
    pub(crate) fn new(on: ClipOn, text: Option<String>) -> Self {
        Self { on, text }
    }

    pub(crate) fn open(self, surface: Surface, at: Point) -> Open<Pick> {
        let selected = self.text.is_some();
        Open::new(self, surface, at, selected)
    }
}

pub(crate) fn act_msg(pick: Pick, act: Act) -> Option<Msg> {
    match (act, pick.on) {
        (Act::Copy, _) => pick.text.map(Msg::Copy),
        (Act::Paste, ClipOn::Shell(id)) => Some(Msg::ShellPaste(id)),
        (Act::SelectAll, on) => Some(Msg::SelectAll(on)),
        _ => None,
    }
}

impl SessionView {
    pub(crate) fn clip_msg(&mut self, m: menu::Msg<Act>) -> Task<Msg> {
        match clip::step(&mut self.clip, m).and_then(|(pick, act)| act_msg(pick, act)) {
            Some(msg) => Task::done(msg),
            None => Task::none(),
        }
    }

    pub(crate) fn select_all(&mut self, on: ClipOn) {
        self.all = (on.tab(), self.all.1 + 1);
    }

    pub(crate) fn all_of(&self, id: TabId) -> u64 {
        if self.all.0 == id { self.all.1 } else { 0 }
    }

    pub(crate) fn close_clip(&mut self) -> bool {
        self.clip.take().is_some()
    }

    pub(crate) fn clip_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let o = self.clip.as_ref()?;
        if !self.model.shown(o.target.on.tab()) {
            return None;
        }
        Some(o.view(l).map(Msg::Clip))
    }
}
