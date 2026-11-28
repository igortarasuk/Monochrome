use std::sync::Arc;

use super::{Effect, Focus, Kind, Scrolled, SessionModel, Tab, TabId};

use crate::views::session::grid::{Cells, GridSnap};
use crate::views::session::term::TermHandle;

#[derive(Debug, Default)]
pub(crate) struct ShellTab {
    pub(crate) frame: Option<Arc<GridSnap>>,
    pub(crate) handle: Option<Arc<TermHandle>>,
    pub(crate) error: Option<String>,
    pub(super) size: Option<Cells>,
    pub(crate) mouse_off: bool,
}

impl ShellTab {
    pub(crate) fn wants_mouse(&self) -> bool {
        self.frame.as_ref().is_some_and(|f| f.mouse.is_some())
    }
}

impl SessionModel {
    pub(crate) fn new_shell(&mut self) -> Effect {
        let title = format!("{} — {}", self.project, self.shell);
        let id = self.add(title, Kind::Shell(ShellTab::default()));
        self.focus = Focus::Terminal(id);
        Effect::StartShell(id)
    }

    pub(crate) fn shell_ready(&mut self, id: TabId, handle: Arc<TermHandle>) -> bool {
        match self.shell_mut(id) {
            Some(s) => {
                s.handle = Some(handle);
                true
            }
            None => false,
        }
    }

    pub(crate) fn shell_failed(&mut self, id: TabId, error: String) {
        if let Some(s) = self.shell_mut(id) {
            s.error = Some(error);
        }
    }

    pub(crate) fn frame(&mut self, id: TabId, frame: Arc<GridSnap>) -> Vec<Effect> {
        let exited = frame.exited.is_some();
        match self.shell_mut(id) {
            Some(s) => s.frame = Some(frame),
            None => return Vec::new(),
        }
        if exited { self.close(id) } else { Vec::new() }
    }

    pub(crate) fn frames_ended(&mut self, id: TabId) -> Vec<Effect> {
        if self.shell_mut(id).is_some_and(|s| s.error.is_none()) {
            return self.close(id);
        }
        Vec::new()
    }

    pub(crate) fn key(&mut self, id: TabId, bytes: Vec<u8>) {
        if let Some(h) = self.shell_mut(id).and_then(|s| s.handle.clone()) {
            h.input(bytes);
        }
    }

    pub(crate) fn scroll(&mut self, id: TabId, by: Scrolled) {
        if let Some(h) = self.shell_mut(id).and_then(|s| s.handle.clone()) {
            match by {
                Scrolled::Lines(n) => h.scroll(n),
                Scrolled::To(offset) => h.scroll_to(offset),
            }
        }
    }

    pub(crate) fn resize(&mut self, id: TabId, cells: Cells) {
        let Some(s) = self.shell_mut(id) else {
            return;
        };
        if s.size == Some(cells) {
            return;
        }
        if let Some(h) = &s.handle {
            h.resize(cells);
            s.size = Some(cells);
        }
    }

    pub(crate) fn copy(text: String) -> Vec<Effect> {
        if text.is_empty() {
            Vec::new()
        } else {
            vec![Effect::Copy(text)]
        }
    }

    pub(crate) fn paste_target(&self) -> Option<(TabId, bool)> {
        let live = |t: &Tab| match &t.kind {
            Kind::Shell(s) if s.handle.is_some() => {
                Some((t.id, s.frame.as_ref().is_some_and(|f| f.bracketed)))
            }
            _ => None,
        };
        let focused = self.focused_shell().and_then(|id| self.tab(id));
        focused
            .and_then(live)
            .or_else(|| self.tabs.iter().rev().find_map(live))
    }

    pub(crate) fn paste_target_of(&self, id: TabId) -> Option<bool> {
        match &self.tab(id)?.kind {
            Kind::Shell(s) if s.handle.is_some() => {
                Some(s.frame.as_ref().is_some_and(|f| f.bracketed))
            }
            _ => None,
        }
    }

    pub(crate) fn shells(&self) -> Vec<Arc<TermHandle>> {
        self.tabs
            .iter()
            .filter_map(|t| match &t.kind {
                Kind::Shell(s) => s.handle.clone(),
                Kind::Agent(_) => None,
            })
            .collect()
    }
}
