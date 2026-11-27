mod jobs;
pub(crate) mod model;
#[cfg(test)]
mod tests;
mod view;

use std::path::PathBuf;

use iced::{Element, Task};

use self::model::{Effect, Model};
use crate::theme::Look;
use crate::views::repo::jobs::Pool;

pub(crate) const INPUT_ID: &str = "quick-input";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Start(i64),
}

pub(crate) struct QuickView {
    pool: Pool,
    db: Option<PathBuf>,
    pub(crate) model: Model,
}

impl QuickView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>) -> Self {
        Self {
            pool,
            db,
            model: Model::default(),
        }
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Model(m) => {
                let fx = self.model.update(m);
                Task::batch(fx.into_iter().map(|e| self.effect(e)))
            }
            Msg::Start(_) => Task::none(),
        }
    }

    fn effect(&self, e: Effect) -> Task<Msg> {
        use model::Msg as M;
        fn lost<T>() -> Result<T, String> {
            Err("the quick job stopped".into())
        }
        let db = self.db.clone();
        match e {
            Effect::Load => self.pool.task(
                move || jobs::monos(db.as_deref()),
                |r| Msg::Model(M::Loaded(r.unwrap_or_else(lost))),
            ),
            Effect::Request { mono, repo, prompt } => self.pool.task(
                move || jobs::request(db.as_deref(), mono, repo, &prompt),
                |r| Msg::Model(M::Requested(r.unwrap_or_else(lost))),
            ),
            Effect::Start(id) => Task::done(Msg::Start(id)),
            Effect::Focus => iced::widget::operation::focus(INPUT_ID),
            Effect::Select => iced::widget::operation::select_all(INPUT_ID),
        }
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        view::page(&self.model, l)
    }
}
