use std::path::{Path, PathBuf};

use iced::{Element, Task};

use super::{Msg, RepoView};
use crate::theme::Look;
use crate::views::session::{self, model::Focus};

pub(crate) const MAIN_SHARE: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TermPane {
    pub(crate) open: bool,
    pub(crate) ratio: f32,
    pub(crate) problems: bool,
    pub(crate) problems_open: bool,
}

impl Default for TermPane {
    fn default() -> Self {
        Self {
            open: false,
            ratio: MAIN_SHARE,
            problems: false,
            problems_open: false,
        }
    }
}

pub(crate) fn send_text(doc: &mono_core::editor::document::Document) -> Option<String> {
    let sel = doc.selection();
    let text = if sel.anchor == sel.head {
        let line = doc.line_col(sel.head).0;
        doc.text().line(line).to_string()
    } else {
        doc.selected_text()
    };
    let text = text.trim_end_matches(['\n', '\r']).to_owned();
    (!text.trim().is_empty()).then_some(text)
}

impl RepoView {
    pub(crate) fn bottom_keys(&self) -> bool {
        self.term.open && self.term_page.terminal_focused()
    }

    pub(crate) fn terminal_dir(&self) -> PathBuf {
        self.follow_target()
            .map_or_else(|| self.project_root().to_owned(), |t| t.path)
    }

    fn project_root(&self) -> &Path {
        self.session
            .as_ref()
            .map_or(self.path.as_path(), |s| s.root.as_path())
    }

    pub(crate) fn hide_problems(&mut self) -> Task<Msg> {
        self.term.problems = false;
        self.term.problems_open = false;
        if self.term_page.model.tabs.is_empty() {
            return self.hide_dock();
        }
        Task::none()
    }

    pub(crate) fn hide_dock(&mut self) -> Task<Msg> {
        self.term.open = false;
        self.term.problems = false;
        self.term.problems_open = false;
        self.term_page.model.set_focus(Focus::None);
        Task::none()
    }

    pub(crate) fn toggle_terminal(&mut self) -> Task<Msg> {
        if self.problems_shown() {
            self.term.problems = false;
            if self.term_page.model.tabs.is_empty() {
                let dir = self.terminal_dir();
                return self.open_terminal_in(&dir);
            }
            return self.term_follow();
        }
        self.term.open = !self.term.open;
        if self.term.open && self.term_page.model.tabs.is_empty() {
            let dir = self.terminal_dir();
            return self.open_terminal_in(&dir);
        }
        if self.term.open {
            return self.term_follow();
        }
        if !self.term.open {
            self.term_page.model.set_focus(Focus::None);
        }
        Task::none()
    }

    pub(crate) fn open_terminal_in(&mut self, dir: &Path) -> Task<Msg> {
        self.term.open = true;
        self.term_msg(session::Msg::NewShell, Some(dir))
    }

    pub(crate) fn open_terminal_at(&mut self, rel: &str) -> Task<Msg> {
        let dir = self.project_root().join(rel);
        self.open_terminal_in(&dir)
    }

    pub(crate) fn send_to_terminal(&mut self, text: String) -> Task<Msg> {
        self.term.open = true;
        if self.term_page.paste_into_shell(&text) {
            self.one_focus(true);
            return Task::none();
        }
        let dir = self.terminal_dir();
        let task = self.open_terminal_in(&dir);
        let wait = self
            .term_page
            .paste_when_ready(text, &self.pool)
            .map(Msg::Term);
        Task::batch([task, wait])
    }

    pub(crate) fn send_editor_line(&mut self) -> Task<Msg> {
        let text = self
            .model
            .focused_file()
            .and_then(|(_, rel)| self.model.editors.model(&rel).map(|m| send_text(m.doc())));
        match text.flatten() {
            Some(t) => self.send_to_terminal(t),
            None => Task::none(),
        }
    }

    pub(crate) fn term_follow(&mut self) -> Task<Msg> {
        if !self.term.open {
            return Task::none();
        }
        let dir = self.terminal_dir();
        let page = &self.term_page.model;
        let picked = match page.split {
            Some((_, other)) if page.second => Some(other),
            _ => page.active,
        };
        let shown = picked.and_then(|t| self.session_state.term_dirs.get(&t));
        if shown == Some(&dir) {
            return Task::none();
        }
        let kept = self
            .session_state
            .term_dirs
            .iter()
            .find(|(t, d)| **d == dir && page.tab(**t).is_some())
            .map(|(t, _)| *t);
        let focus = (self.term_page.model.focus, self.session_page.model.focus);
        let task = match kept {
            Some(t) => self.term_msg(session::Msg::Select(t), None),
            None => self.open_terminal_in(&dir),
        };
        let bottom = match (focus.0, kept.or(self.term_page.model.active)) {
            (Focus::Terminal(_), Some(now)) => Focus::Terminal(now),
            (was, _) => was,
        };
        self.term_page.model.set_focus(bottom);
        self.session_page.model.set_focus(focus.1);
        task
    }

    pub(crate) fn term_msg(&mut self, m: session::Msg, cwd: Option<&Path>) -> Task<Msg> {
        match m {
            session::Msg::Lead => return self.term.show_problems(),
            session::Msg::LeadClose => return self.hide_problems(),
            session::Msg::HideDock => return self.hide_dock(),
            session::Msg::Select(_) | session::Msg::NewShell => self.term.problems = false,
            _ => {}
        }
        let root = cwd.map_or_else(|| self.terminal_dir(), Path::to_owned);
        let fresh = matches!(m, session::Msg::NewShell);
        let ctx = session::Ctx {
            pool: &self.pool,
            root: &root,
            repo: self.session.clone(),
            snapshot: self.model.snapshot.clone(),
            store_dir: None,
            db: None,
            gate: None,
            dirty_buffers: false,
        };
        let task = self.term_page.update(m, &ctx).map(Msg::Term);
        if let Some(t) = self.term_page.model.active.filter(|_| fresh) {
            self.session_state.term_dirs.insert(t, root);
        }
        let page = &self.term_page.model;
        self.session_state
            .term_dirs
            .retain(|t, _| page.tab(*t).is_some());
        if self.term.open && page.tabs.is_empty() && !self.term.problems_open {
            return Task::batch([task, self.hide_dock()]);
        }
        self.one_focus(true);
        task
    }

    pub(crate) fn one_focus(&mut self, bottom: bool) {
        let (on, off) = if bottom {
            (&self.term_page, &mut self.session_page)
        } else {
            (&self.session_page, &mut self.term_page)
        };
        let shell = |f: Focus| matches!(f, Focus::Terminal(_));
        if shell(on.model.focus) && shell(off.model.focus) {
            off.model.set_focus(Focus::None);
        }
    }

    pub(crate) fn bottom_close(&mut self) -> Task<Msg> {
        match self.term_page.model.focused_shell() {
            Some(tab) => self.term_msg(session::Msg::Close(tab), None),
            None => Task::none(),
        }
    }

    pub(crate) fn terminal_pane(&self, l: Look) -> Element<'_, Msg> {
        let lead = self.problems_lead(l).filter(|_| self.term.problems_open);
        if lead.is_some_and(|x| x.on) {
            return iced::widget::column![
                self.term_page.strip_bar(l, lead).map(Msg::Term),
                self.problems_section(l)
            ]
            .spacing(crate::kit::block::GAP)
            .height(iced::Length::Fill)
            .into();
        }
        self.term_page.view_with(l, lead).map(Msg::Term)
    }

    pub(crate) fn end_all_shells(&self) -> Vec<std::sync::Arc<session::term::Ended>> {
        let mut out = self.session_page.end_all();
        out.extend(self.term_page.end_all());
        out
    }
}

impl TermPane {
    pub(crate) fn terminal_open(self) -> bool {
        self.open
    }

    pub(crate) fn terminal_ratio(self) -> f32 {
        self.ratio
    }

    pub(crate) fn show_problems(&mut self) -> Task<Msg> {
        self.open = true;
        self.problems = true;
        self.problems_open = true;
        Task::none()
    }

    pub(crate) fn terminal_resized(&mut self, first: f32, total: f32) {
        if total > 0.0 {
            self.ratio = (first / total).clamp(0.1, 0.9);
        }
    }
}

#[cfg(test)]
mod tests;
