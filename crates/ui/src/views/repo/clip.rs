use iced::{Element, Point, Task};

use super::{DiffPane, Msg, RepoView, model};
use crate::theme::Look;
use crate::views::repo::model::{EditorInput, Input};
use crate::widgets::clip::{self, Act, Open, Surface};
use crate::widgets::menu;
use mono_core::editor::{Command, EditorModel};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditorAt {
    pub(crate) group: u32,
    pub(crate) rel: String,
}

impl RepoView {
    pub(crate) fn editor_menu(&mut self, group: u32, rel: String, at: Point) {
        let selected = self
            .model
            .editors
            .model(&rel)
            .is_some_and(|m| !m.doc().selected_text().is_empty());
        let on = EditorAt { group, rel };
        self.clip = Some(Open::new(on, Surface::Editor, at, selected));
    }

    pub(crate) fn editor_clip(&mut self, m: menu::Msg<Act>) -> Task<Msg> {
        match clip::step(&mut self.clip, m) {
            Some((on, act)) => self.editor_act(&on, act),
            None => Task::none(),
        }
    }

    fn editor_act(&mut self, on: &EditorAt, act: Act) -> Task<Msg> {
        let Some(doc) = self.model.editors.model(&on.rel).map(EditorModel::doc) else {
            return Task::none();
        };
        let selected = doc.selected_text();
        match act {
            Act::Copy if !selected.is_empty() => iced::clipboard::write(selected),
            Act::Copy => Task::none(),
            Act::Paste => {
                let (model, on) = (&self.model, on.clone());
                let size = size_of(model, &on);
                iced::clipboard::read().and_then(move |t| {
                    Task::done(Msg::Model(edit_in(&on, size, Command::Paste(t))))
                })
            }
            Act::SelectAll => {
                let all = edit_msg(&self.model, on, Command::SelectAll);
                self.apply(all)
            }
        }
    }

    pub(crate) fn close_clip(&mut self) -> bool {
        let editor = self.clip.take().is_some() | self.diff_pane.diff_clip.take().is_some();
        let shells = self.term_page.close_clip();
        editor | shells | self.session_page.close_clip()
    }

    pub(crate) fn clip_menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        if let Some(o) = &self.clip {
            return Some(o.view(l).map(Msg::EditorClip));
        }
        if let Some(o) = &self.diff_pane.diff_clip {
            return Some(o.view(l).map(Msg::DiffClip));
        }
        if let Some(e) = self.term_page.clip_view(l) {
            return Some(e.map(Msg::Term));
        }
        self.session_page.clip_view(l).map(|e| e.map(Msg::Session))
    }
}

impl DiffPane {
    pub(crate) fn diff_clip_act(&mut self, m: menu::Msg<Act>) -> Task<Msg> {
        match clip::step(&mut self.diff_clip, m) {
            Some((Some(text), Act::Copy)) => iced::clipboard::write(text),
            Some((_, Act::SelectAll)) => {
                self.diff_all += 1;
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub(super) fn diff_menu(&mut self, at: Point, text: Option<String>) -> Task<Msg> {
        let selected = text.is_some();
        self.diff_clip = Some(crate::widgets::clip::Open::new(
            text,
            crate::widgets::clip::Surface::Text,
            at,
            selected,
        ));
        Task::none()
    }
}

fn size_of(m: &model::RepoModel, on: &EditorAt) -> (usize, usize) {
    let key = (on.group, on.rel.clone());
    m.editors
        .views
        .get(&key)
        .map_or((0, 0), |v| (v.rows, v.cols))
}

fn edit_msg(m: &model::RepoModel, on: &EditorAt, c: Command) -> model::Msg {
    edit_in(on, size_of(m, on), c)
}

fn edit_in(on: &EditorAt, (rows, cols): (usize, usize), c: Command) -> model::Msg {
    model::Msg::Edit {
        group: on.group,
        rel: on.rel.clone(),
        input: EditorInput {
            input: Input::Command(c),
            rows,
            cols,
        },
    }
}

#[cfg(test)]
mod tests;
