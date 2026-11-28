#[cfg(test)]
pub(crate) mod captured;
mod detail_view;
mod jobs;
pub(crate) mod model;
mod size;
mod view;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::widgets::virtual_list::Port;
use iced::widget::text_editor;
use iced::{Element, Task};
use mono_core::events::Event;
use mono_core::store::profiles::Profiled;

use self::model::detail::{Handoff, ProjectChoice};
use self::model::{CalendarAction, CalendarModel, Editor};
use self::size::{SizeKey, Sizes, measure};
#[cfg(test)]
pub(crate) use self::view::HEADER_ID;
use self::view::Lists;
pub(crate) use self::view::Pane;
use crate::pages::{Ask, Env, Host, Roster, Stage, Step};
use crate::pool::Pool;
use crate::theme::Look;
use mono_core::domain::RepoId;

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Pane, Port),
    Closing(text_editor::Action),
    Comment(text_editor::Action),
    Measured(SizeKey, Arc<HashMap<String, f32>>),
    SendToAgent(Handoff),
    Planner,
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

pub(crate) struct CalendarView {
    pool: Pool,
    db: Option<PathBuf>,
    pub(crate) model: CalendarModel,
    lists: Lists,
    offset: time::UtcOffset,
    search_path: Option<std::ffi::OsString>,
    look: Look,
    closing: text_editor::Content,
    comment: text_editor::Content,
    sizes: Sizes,
    measuring: Option<SizeKey>,
}

fn job<T: Send + 'static>(
    pool: &Pool,
    f: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(Option<T>) -> model::Msg + Send + 'static,
) -> Task<Msg> {
    pool.task(f, move |r| Msg::Model(done(r)))
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

impl CalendarView {
    #[allow(clippy::disallowed_methods, reason = "boot-time read")]
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>, offset: time::UtcOffset) -> Self {
        Self {
            pool,
            db,
            model: CalendarModel::default(),
            lists: Lists::new(),
            offset,
            search_path: std::env::var_os("PATH"),
            look: Look::DEFAULT,
            closing: text_editor::Content::new(),
            comment: text_editor::Content::new(),
            sizes: Sizes::default(),
            measuring: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_search_path(mut self, path: std::ffi::OsString) -> Self {
        self.search_path = Some(path);
        self
    }

    pub(crate) fn open(&mut self) -> Task<Msg> {
        if self.db.is_none() {
            return self.apply(model::Msg::NoStore);
        }
        self.apply(model::Msg::Opened)
    }

    pub(crate) fn set_projects(&mut self, list: Vec<(RepoId, String)>, current: Option<RepoId>) {
        let list = list
            .into_iter()
            .map(|(id, name)| ProjectChoice { id, name })
            .collect();
        self.model.set_projects(list, current);
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> Task<Msg> {
        let fx = self.model.update(msg);
        let mut tasks: Vec<Task<Msg>> = fx.into_iter().map(|e| self.effect(e)).collect();
        tasks.push(self.remeasure());
        Task::batch(tasks)
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Model(m) => self.apply(m),
            Msg::Scrolled(pane, v) => {
                self.lists.scrolled(pane, v);
                self.remeasure()
            }
            Msg::Closing(action) => {
                let edit = action.is_edit();
                self.closing.perform(action);
                if edit {
                    return self.apply(model::Msg::ClosingEdited(self.closing.text()));
                }
                Task::none()
            }
            Msg::Comment(action) => {
                let edit = action.is_edit();
                self.comment.perform(action);
                if edit {
                    return self.apply(model::Msg::CommentEdited(self.comment.text()));
                }
                Task::none()
            }
            Msg::Measured(key, heights) => {
                if self.measuring == Some(key) {
                    self.measuring = None;
                    self.sizes = Sizes {
                        key: Some(key),
                        heights,
                    };
                }
                Task::none()
            }
            Msg::SendToAgent(_) | Msg::Planner => Task::none(),
        }
    }

    fn clear(&mut self, editor: Editor) {
        match editor {
            Editor::Closing => self.closing = text_editor::Content::new(),
            Editor::Comment => self.comment = text_editor::Content::new(),
        }
    }

    fn size_key(&self) -> Option<SizeKey> {
        let room = self.lists.card_room()?;
        let generation = self.model.doc.get().map(|_| self.model.doc.generation())?;
        Some(SizeKey::new(generation, room, self.look))
    }

    fn remeasure(&mut self) -> Task<Msg> {
        let (Some(key), Some(doc)) = (self.size_key(), self.model.doc.get().cloned()) else {
            return Task::none();
        };
        if self.sizes.key == Some(key) || self.measuring == Some(key) {
            return Task::none();
        }
        self.measuring = Some(key);
        let look = self.look;
        self.pool.task(
            move || measure(look, &doc, key.room()),
            move |r| Msg::Measured(key, Arc::new(r.unwrap_or_default())),
        )
    }

    pub(crate) fn perform(&mut self, action: CalendarAction) -> Task<Msg> {
        self.apply(model::Msg::Action(action))
    }

    pub(crate) fn available(&self, action: CalendarAction) -> bool {
        self.model.available(action)
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.look = look;
        self.lists.follow(look);
    }
}

impl Host for CalendarView {
    type Msg = Msg;
    const COVERS: bool = true;

    fn build(env: &Env) -> Self {
        Self::new(env.pool.clone(), env.db.clone(), env.offset)
    }

    fn look(&mut self, look: Look) {
        self.follow(look);
    }

    fn page(&self, look: Look) -> Element<'_, Msg> {
        self.view(look)
    }

    fn handle(&mut self, msg: Msg, _at: Roster<'_>) -> Step<Msg> {
        match msg {
            Msg::SendToAgent(handoff) => Ask::SendToAgent(handoff).into(),
            Msg::Planner => Ask::Planner.into(),
            m => self.update(m).into(),
        }
    }

    fn opened(&mut self, at: Roster<'_>, _who: &Profiled) -> Step<Msg> {
        self.set_projects(at.list(), at.selected());
        self.open().into()
    }

    fn bus(&mut self, event: &Event) -> Step<Msg> {
        match event {
            Event::WeekPlan(plan) => self.apply(model::Msg::Offered(plan.clone())).into(),
            _ => Step::none(),
        }
    }

    fn stage(&mut self, stage: Stage) -> Step<Msg> {
        if stage.was != stage.now {
            return self.apply(model::Msg::Visible(stage.now)).into();
        }
        Step::none()
    }

    fn escape(&self) -> Option<Msg> {
        Some(Msg::Model(model::Msg::Escape))
    }
}

#[cfg(test)]
mod tests;
