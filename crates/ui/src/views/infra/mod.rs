pub(crate) mod harness;
mod jobs;
pub(crate) mod model;
#[cfg(test)]
mod tests;
mod view;

use std::path::PathBuf;

use iced::{Element, Task};
use mono_core::domain::RepoId;
use mono_core::store::profiles::Profiled;

use self::model::{Effect, InfraModel, Pane, Project};
use crate::pages::{Env, Host, Roster, Step};
use crate::pool::Pool;
use crate::theme::Look;
use crate::widgets::virtual_list::{Port, VirtualList};

const LIST_ID: &str = "infra-list";
pub(crate) const FILTER_ID: &str = "infra-filter";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

pub(crate) struct InfraView {
    pool: Pool,
    db: Option<PathBuf>,
    pub(crate) model: InfraModel,
    list: VirtualList,
    key: u64,
}

impl InfraView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>) -> Self {
        Self {
            pool,
            db,
            model: InfraModel::default(),
            list: VirtualList::token(LIST_ID, Look::row2),
            key: 0,
        }
    }

    pub(crate) fn set_projects(&mut self, list: Vec<(RepoId, String)>, current: Option<RepoId>) {
        let list = list
            .into_iter()
            .map(|(id, name)| Project { id, name })
            .collect();
        self.model.set_projects(list, current);
    }

    pub(crate) fn open(&mut self) -> Task<Msg> {
        self.apply(model::Msg::Opened)
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Model(m) => self.apply(m),
            Msg::Scrolled(p) => {
                self.list.scrolled(p);
                Task::none()
            }
        }
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> Task<Msg> {
        let before: (Option<RepoId>, Pane) = (self.model.repo(), self.model.pane);
        let fx = self.model.update(msg);
        let mut tasks = Vec::new();
        if (self.model.repo(), self.model.pane) != before {
            self.key += 1;
            tasks.push(self.list.set_source(self.key));
        }
        tasks.extend(fx.into_iter().map(|e| self.effect(e)));
        Task::batch(tasks)
    }

    fn effect(&self, e: Effect) -> Task<Msg> {
        use model::Msg as M;
        let db = self.db.clone();
        let done = |r: Option<Result<String, String>>| Msg::Model(M::Done(r.unwrap_or_else(died)));
        match e {
            Effect::Load { generation, repo } => self.pool.task(
                move || jobs::load(db.as_deref(), repo),
                move |r| {
                    Msg::Model(M::Loaded {
                        generation,
                        repo,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::SaveNode(n) => self
                .pool
                .task(move || jobs::save_node(db.as_deref(), &n), done),
            Effect::DeleteNode(id) => self
                .pool
                .task(move || jobs::delete_node(db.as_deref(), id), done),
            Effect::SaveTool(t) => self
                .pool
                .task(move || jobs::save_tool(db.as_deref(), &t), done),
            Effect::DeleteTool(id) => self
                .pool
                .task(move || jobs::delete_tool(db.as_deref(), id), done),
        }
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        view::page(self, l)
    }
}

impl Host for InfraView {
    type Msg = Msg;

    fn build(env: &Env) -> Self {
        Self::new(env.pool.clone(), env.db.clone())
    }

    fn look(&mut self, look: Look) {
        self.follow(look);
    }

    fn page(&self, look: Look) -> Element<'_, Msg> {
        self.view(look)
    }

    fn handle(&mut self, msg: Msg, _at: Roster<'_>) -> Step<Msg> {
        self.update(msg).into()
    }

    fn opened(&mut self, at: Roster<'_>, _who: &Profiled) -> Step<Msg> {
        self.set_projects(at.list(), at.selected());
        self.open().into()
    }
}
