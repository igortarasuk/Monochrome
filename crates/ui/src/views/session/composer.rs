use std::sync::Arc;

use iced::Task;
use iced::widget::text_editor;

use super::model::{self, Effect, Focus, TabId};
use super::{Ctx, Msg, SessionView, choice, slash};
use crate::clipboard;

impl SessionView {
    pub(crate) fn composer_text(&self, id: model::TabId) -> Option<String> {
        self.states
            .get(&id)
            .and_then(|s| s.composer.as_ref())
            .map(text_editor::Content::text)
    }

    pub(crate) fn put_prompt(&mut self, id: TabId, block: &str) {
        let content = self.composer_mut(id);
        let had = content.text();
        let text = if had.trim().is_empty() {
            block.to_owned()
        } else {
            format!("{}\n\n{block}", had.trim_end())
        };
        *content = at_end(&text);
        self.model.set_focus(Focus::Composer);
    }

    pub(super) fn resuggest(&mut self, id: TabId) {
        let text = self.composer_text(id).unwrap_or_default();
        let Some(query) = slash::typed(&text) else {
            self.slash = None;
            return;
        };
        if let Some(s) = self.slash.as_mut().filter(|s| s.tab == id) {
            if !s.retype(query) {
                self.slash = None;
            }
            return;
        }
        let names = self
            .model
            .agent(id)
            .map(|a| a.commands.clone())
            .unwrap_or_default();
        self.slash = slash::Suggest::open(id, names, query);
        if let Some(s) = &mut self.slash {
            s.follow(self.look);
        }
    }

    pub(super) fn slash_msg(&mut self, id: TabId, act: slash::Act) -> Task<Msg> {
        fn mine(v: &mut Option<slash::Suggest>, id: TabId) -> Option<&mut slash::Suggest> {
            v.as_mut().filter(|s| s.tab == id)
        }
        match act {
            slash::Act::Move(delta) => {
                if let Some(s) = mine(&mut self.slash, id) {
                    return s.move_selection(delta);
                }
            }
            slash::Act::Scrolled(port) => {
                if let Some(s) = mine(&mut self.slash, id) {
                    s.scrolled(port);
                }
            }
            slash::Act::Close => {
                if mine(&mut self.slash, id).is_some() {
                    self.slash = None;
                }
            }
            slash::Act::Pick(ix) => {
                if let Some(s) = mine(&mut self.slash, id) {
                    s.select(ix);
                }
                self.take_command(id);
            }
            slash::Act::Accept => self.take_command(id),
        }
        Task::none()
    }

    fn take_command(&mut self, id: TabId) {
        if self.slash.as_ref().is_none_or(|s| s.tab != id) {
            return;
        }
        let Some(s) = self.slash.take() else { return };
        self.set_composer(id, at_end(&format!("/{} ", s.selected())));
    }

    pub(super) fn paste(id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        ctx.pool.task(
            || clipboard::image().map(|p| p.map(Box::new)),
            move |r| {
                Msg::Pasted(
                    id,
                    r.unwrap_or_else(|| Err("the paste job was lost".into())),
                )
            },
        )
    }

    pub(super) fn pasted(
        &mut self,
        id: TabId,
        got: Result<Option<Box<clipboard::Pasted>>, String>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        match got {
            Ok(Some(shot)) => {
                if self.model.tab(id).is_some() {
                    self.state(id).shots.push(*shot);
                }
                Task::none()
            }
            Ok(None) => iced::clipboard::read().map(move |t| Msg::PasteText(id, t)),
            Err(why) => {
                let fx = self.model.note(id, why);
                Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
            }
        }
    }

    pub(super) fn shots_of(&self, id: TabId) -> &[clipboard::Pasted] {
        self.states.get(&id).map_or(&[], |s| s.shots.as_slice())
    }

    pub(super) fn asking_image(&self, id: TabId) -> bool {
        self.asking == Some(id)
    }

    pub(super) fn own_command(
        &mut self,
        id: TabId,
        text: &str,
        ctx: &Ctx<'_>,
    ) -> Option<Task<Msg>> {
        let line = text.trim().strip_prefix('/')?;
        let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let task = match name {
            "model" => self.model_command(id, rest.trim(), ctx),
            "clear" => self.clear_command(id, ctx),
            _ => return None,
        };
        Some(task)
    }

    fn model_command(&mut self, id: TabId, name: &str, ctx: &Ctx<'_>) -> Task<Msg> {
        let named: Vec<String> = match &self.choices {
            Some(Ok(c)) => c.aliases.clone(),
            _ => Vec::new(),
        };
        let offer = if named.is_empty() {
            String::new()
        } else {
            format!(" The harness names {}.", named.join(", "))
        };
        let note = if name.is_empty() {
            let now = self
                .model
                .agent(id)
                .and_then(model::AgentTab::model_name)
                .unwrap_or("not known until the harness starts");
            format!("Model: {now}.{offer}")
        } else if !named.is_empty() && !named.iter().any(|k| k == name) {
            format!("No model named {name}.{offer}")
        } else {
            self.model
                .choose(id, choice::Knob::Model, Some(name.to_owned()));
            format!("Model {name}, from the next message.")
        };
        self.answered(id, note, ctx)
    }

    fn clear_command(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let started = self.model.start_agent(self.harness.name(), false);
        let note = self.answered(id, "Cleared: a new session took over.".to_owned(), ctx);
        Task::batch([note, self.effect(started, ctx)])
    }

    pub(super) fn answered(&mut self, id: TabId, note: String, ctx: &Ctx<'_>) -> Task<Msg> {
        self.set_composer(id, text_editor::Content::new());
        self.slash = None;
        let fx = self.model.note(id, note);
        Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
    }
    pub(super) fn paste_text(&mut self, id: TabId, text: Option<String>) -> Vec<Effect> {
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            let paste = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(text)));
            self.composer_mut(id).perform(paste);
            self.resuggest(id);
        }
        Vec::new()
    }

    pub(super) fn unpaste(&mut self, id: TabId) -> Vec<Effect> {
        if let Some(s) = self.states.get_mut(&id) {
            s.shots.clear();
        }
        self.asking = self.asking.filter(|t| *t != id);
        Vec::new()
    }

    pub(super) fn unpaste_one(&mut self, id: TabId, ix: usize) -> Vec<Effect> {
        let left = self.states.get_mut(&id).map_or(0, |s| {
            if ix < s.shots.len() {
                s.shots.remove(ix);
            }
            s.shots.len()
        });
        if left == 0 {
            self.asking = self.asking.filter(|t| *t != id);
        }
        Vec::new()
    }
}

pub(super) fn at_end(text: &str) -> text_editor::Content {
    let mut content = text_editor::Content::with_text(text);
    content.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
    content
}
