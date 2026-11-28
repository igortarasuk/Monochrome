pub(crate) mod jobs;
pub(crate) mod model;
pub(crate) mod pass;
#[cfg(test)]
mod tests;
pub(crate) mod view;

use std::path::PathBuf;

use iced::{Element, Task};
use mono_core::domain::RepoId;
use mono_core::store::profiles::Profiled;
use mono_core::zone::LocalZone;

use self::model::{Effect, MemoryModel, Project};
use crate::pages::{Ask, Env, Host, Keys, Roster, Step, menu_key};
use crate::pool::Pool;
use crate::theme::Look;
use crate::widgets::menu;
use crate::widgets::virtual_list::{Port, VirtualList};
use crate::wiring::Trust;

const LIST_ID: &str = "memory-list";
pub(crate) const SEARCH_ID: &str = "memory-search";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
    OpenSync,
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

pub(crate) struct MemoryView {
    pool: Pool,
    db: Option<PathBuf>,
    zone: LocalZone,
    trust: Trust,
    pub(crate) model: MemoryModel,
    list: VirtualList,
    key: u64,
    who: mono_core::store::profiles::Profiled,
    pub(crate) log_locked: bool,
}

impl MemoryView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>, zone: LocalZone, trust: Trust) -> Self {
        Self {
            pool,
            db,
            zone,
            trust,
            model: MemoryModel::default(),
            list: VirtualList::token(LIST_ID, Look::row2),
            key: 0,
            who: mono_core::store::profiles::Profiled::Any,
            log_locked: false,
        }
    }

    pub(crate) fn set_profile(&mut self, who: mono_core::store::profiles::Profiled) -> Task<Msg> {
        if self.who == who {
            return Task::none();
        }
        self.who = who;
        if self.model.doc.get().is_none() {
            return Task::none();
        }
        self.update(Msg::Model(model::Msg::Reload))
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
            Msg::OpenSync => Task::none(),
        }
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> Task<Msg> {
        let repo = self.model.repo();
        let fx = self.model.update(msg);
        let mut tasks = Vec::new();
        if self.model.repo() != repo {
            self.key += 1;
            tasks.push(self.list.set_source(self.key));
        }
        tasks.extend(fx.into_iter().map(|e| self.effect(e)));
        Task::batch(tasks)
    }

    fn effect(&self, e: Effect) -> Task<Msg> {
        use model::Msg as M;
        let (db, trust) = (self.db.clone(), self.trust.clone());
        let done = |r: Option<Result<String, String>>| Msg::Model(M::Done(r.unwrap_or_else(died)));
        match e {
            Effect::Load {
                generation,
                repo,
                query,
            } => {
                let (zone, who) = (self.zone.clone(), self.who.clone());
                self.pool.task(
                    move || jobs::load(db.as_deref(), (repo, &who), &query, &zone),
                    move |r| {
                        Msg::Model(M::Loaded {
                            generation,
                            repo,
                            result: r.unwrap_or_else(died),
                        })
                    },
                )
            }
            Effect::Run { repo, id, op } => {
                let who = self.who.clone();
                self.pool.task(
                    move || jobs::run(db.as_deref(), (repo, &who), &id, op, &trust),
                    done,
                )
            }
            Effect::SyncPreview { repo, id } => {
                let who = self.who.clone();
                let again = id.clone();
                let item = mono_sync::share::Item::Record(id);
                self.pool.task(
                    move || crate::views::share::load(db.as_deref(), (repo, &who), &item, &trust),
                    move |r| Msg::Model(M::SyncPreviewed(again, r.unwrap_or_else(died))),
                )
            }
            Effect::ShareTo(s) => {
                let who = self.who.clone();
                self.pool.task(
                    move || {
                        crate::views::share::send(
                            db.as_deref(),
                            (s.repo, &who),
                            (&s.item, &s.dest, &s.seen),
                            &trust,
                        )
                    },
                    done,
                )
            }
            Effect::Restructure { repo } => {
                let git_path = self.trust.git_path.clone();
                self.pool.task(
                    move || jobs::restructure(db.as_deref(), &git_path, repo),
                    done,
                )
            }
            Effect::Undo { repo, pass } => self
                .pool
                .task(move || jobs::undo(db.as_deref(), repo, pass), done),
        }
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        view::page(self, l)
    }

    pub(crate) fn takes_keys(&self) -> bool {
        self.model.menu.is_some()
    }

    pub(crate) fn menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let open = self.model.menu.as_ref()?;
        let at = menu::Placement::At(iced::Point::new(open.at.0, open.at.1));
        let view = menu::view_plain(l, self.model.menu_items(), open.nav.clone(), at);
        Some(view.map(|m| Msg::Model(model::Msg::Menu(m))))
    }
}

impl Host for MemoryView {
    type Msg = Msg;

    fn build(env: &Env) -> Self {
        Self::new(
            env.pool.clone(),
            env.db.clone(),
            env.zone.clone(),
            env.wiring.trust(),
        )
    }

    fn look(&mut self, look: Look) {
        self.follow(look);
    }

    fn page(&self, look: Look) -> Element<'_, Msg> {
        self.view(look)
    }

    fn handle(&mut self, msg: Msg, _at: Roster<'_>) -> Step<Msg> {
        match msg {
            Msg::OpenSync => Ask::Settings("Sync").into(),
            m => self.update(m).into(),
        }
    }

    fn opened(&mut self, at: Roster<'_>, _who: &Profiled) -> Step<Msg> {
        self.set_projects(at.list(), at.selected());
        self.open().into()
    }

    fn profile(&mut self, who: &Profiled, _shown: bool) -> Step<Msg> {
        self.set_profile(who.clone()).into()
    }

    fn chord(&self, keys: &Keys<'_>) -> Option<Msg> {
        let key = menu_key(keys.chord)?;
        self.takes_keys()
            .then_some(Msg::Model(model::Msg::MenuKey(key)))
    }

    fn layer(&self, look: Look) -> Option<Element<'_, Msg>> {
        self.menu_view(look)
    }
}
