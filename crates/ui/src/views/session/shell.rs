use std::sync::Arc;

use iced::Task;

use super::grid::{self, Cells, GridSnap};
use super::model::{Focus, TabId};
use super::term::{self, ShellSpec};
use super::{Msg, Refused, RefusedAct, SessionView, Shared, term_view};
use crate::pool::Pool;

pub(crate) const QUEUE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

impl SessionView {
    pub(super) fn shell_started(
        &mut self,
        id: TabId,
        r: Result<Shared<term::Started>, String>,
    ) -> Task<Msg> {
        let started = match r.map(|s| s.take()) {
            Ok(Some(s)) => s,
            Ok(None) => return Task::none(),
            Err(e) => {
                self.model.shell_failed(id, e);
                return Task::none();
            }
        };
        let term::Started { handle, frames } = started;
        if !self.model.shell_ready(id, Arc::new(handle)) {
            return Task::none();
        }
        Task::run(term::frames(frames), move |f| Msg::Frame(id, f))
            .chain(Task::done(Msg::FramesEnded(id)))
    }

    pub(super) fn shell_spec(
        &self,
        root: &std::path::Path,
        cells: Cells,
    ) -> Result<ShellSpec, String> {
        let program = self
            .env
            .shell
            .clone()
            .ok_or_else(|| "SHELL is not set".to_owned())?;
        let mut env = vec![("TERM".to_owned(), "xterm-256color".to_owned())];
        for (k, v) in [("PATH", &self.env.path), ("HOME", &self.env.home)] {
            if let Some(v) = v {
                env.push((k.to_owned(), v.to_string_lossy().into_owned()));
            }
        }
        env.push(("SHELL".to_owned(), program.to_string_lossy().into_owned()));
        Ok(ShellSpec {
            program,
            args: Vec::new(),
            cwd: root.to_owned(),
            env,
            cells,
            cell: term_view::cell(self.look),
        })
    }

    pub(crate) fn end_all(&self) -> Vec<Arc<term::Ended>> {
        self.model
            .shells()
            .into_iter()
            .map(|h| {
                h.kill();
                h.ended()
            })
            .collect()
    }

    pub(crate) fn paste_into_shell(&mut self, text: &str) -> bool {
        let Some((id, bracketed)) = self.model.paste_target() else {
            return false;
        };
        self.model.select(id);
        self.model.set_focus(Focus::Terminal(id));
        self.offer(id, text.to_owned(), bracketed);
        true
    }

    pub(super) fn offer(&mut self, id: TabId, text: String, bracketed: bool) {
        match grid::paste(&text, bracketed) {
            grid::Paste::Send(bytes) => self.model.key(id, bytes),
            grid::Paste::Refuse(lines) => {
                self.refused = Some(Refused {
                    tab: id,
                    text,
                    lines,
                });
            }
        }
    }

    pub(super) fn refused_act(&mut self, act: RefusedAct) -> Task<Msg> {
        let Some(r) = self.refused.take() else {
            return Task::none();
        };
        match act {
            RefusedAct::FirstLine => self.model.key(r.tab, grid::first_line_bytes(&r.text)),
            RefusedAct::Run => self.model.key(r.tab, grid::run_bytes(&r.text)),
            RefusedAct::Copy => return iced::clipboard::write(r.text),
            RefusedAct::Dismiss => {}
        }
        Task::none()
    }

    pub(crate) fn paste_when_ready(&mut self, text: String, pool: &Pool) -> Task<Msg> {
        let Some(id) = self.model.active else {
            return Task::none();
        };
        self.state(id).queued = Some(text);
        Task::perform(pool.sleep(QUEUE_WAIT), move |()| Msg::PasteTimeout(id))
    }

    pub(super) fn deliver(&mut self, id: TabId, f: &GridSnap) {
        let ready = |t: &String| f.bracketed || !t.contains(['\n', '\r']);
        let waiting = self
            .states
            .get(&id)
            .and_then(|s| s.queued.as_ref())
            .is_some_and(ready);
        if waiting && let Some(t) = self.states.get_mut(&id).and_then(|s| s.queued.take()) {
            self.offer(id, t, f.bracketed);
        }
    }

    pub(crate) fn zoomed(&self) -> bool {
        self.model.zoomed
    }

    pub(crate) fn terminal_focused(&self) -> bool {
        self.model.focused_shell().is_some()
    }
}
