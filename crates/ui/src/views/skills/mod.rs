mod jobs;
pub(crate) mod model;
#[cfg(test)]
mod tests;
mod view;

use std::path::PathBuf;

use iced::{Element, Task};
use mono_core::domain::RepoId;
use mono_core::events::Event;
use mono_core::store::profiles::Profiled;
use mono_core::zone::LocalZone;

use self::model::{Effect, Project, SkillsModel};
use crate::pages::{Env, Host, Roster, Step};
use crate::pool::Pool;
use crate::theme::Look;
use crate::widgets::virtual_list::{Port, VirtualList};
use crate::wiring::Trust;

const LIST_ID: &str = "skills-list";
const LINES_ID: &str = "skills-lines";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
    LinesScrolled(Port),
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

pub(crate) struct SkillsView {
    pool: Pool,
    db: Option<PathBuf>,
    zone: LocalZone,
    trust: Trust,
    pub(crate) model: SkillsModel,
    list: VirtualList,
    lines: VirtualList,
    keys: (u64, u64),
    who: mono_core::store::profiles::Profiled,
}

impl SkillsView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>, zone: LocalZone, trust: Trust) -> Self {
        Self {
            pool,
            db,
            zone,
            trust,
            model: SkillsModel::default(),
            list: VirtualList::token(LIST_ID, Look::row2),
            lines: VirtualList::rows(LINES_ID),
            keys: (0, 0),
            who: mono_core::store::profiles::Profiled::Any,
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

    pub(crate) fn on_bus(&mut self, event: &Event) -> Task<Msg> {
        match event {
            Event::SkillsStale { repo, .. } => self.apply(model::Msg::Stale(*repo)),
            _ => Task::none(),
        }
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
        self.lines.follow(look);
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Model(m) => self.apply(m),
            Msg::Scrolled(p) => {
                self.list.scrolled(p);
                Task::none()
            }
            Msg::LinesScrolled(p) => {
                self.lines.scrolled(p);
                Task::none()
            }
        }
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> Task<Msg> {
        let (repo, picked) = (self.model.repo(), self.model.selected);
        let fx = self.model.update(msg);
        let mut tasks = Vec::new();
        if self.model.repo() != repo {
            self.keys.0 += 1;
            tasks.push(self.list.set_source(self.keys.0));
        }
        if self.model.selected != picked || self.model.repo() != repo {
            self.keys.1 += 1;
            tasks.push(self.lines.set_source(self.keys.1));
        }
        tasks.extend(fx.into_iter().map(|e| self.effect(e)));
        Task::batch(tasks)
    }

    fn effect(&self, e: Effect) -> Task<Msg> {
        let (db, trust) = (self.db.clone(), self.trust.clone());
        match e {
            Effect::Load { generation, repo } => {
                let (zone, who) = (self.zone.clone(), self.who.clone());
                self.pool.task(
                    move || jobs::load(db.as_deref(), (repo, &who), (&zone, &trust.git_path)),
                    move |r| {
                        Msg::Model(model::Msg::Loaded {
                            generation,
                            repo,
                            result: r.unwrap_or_else(died),
                        })
                    },
                )
            }
            Effect::Run { repo, id, op, seen } => {
                let who = self.who.clone();
                self.pool.task(
                    move || jobs::run(db.as_deref(), (repo, &who), id, op, &seen, &trust),
                    |r| Msg::Model(model::Msg::Done(r.unwrap_or_else(died))),
                )
            }
            Effect::Preview { repo, id } => {
                let who = self.who.clone();
                let item = mono_sync::share::Item::Skill(id);
                self.pool.task(
                    move || crate::views::share::load(db.as_deref(), (repo, &who), &item, &trust),
                    move |r| Msg::Model(model::Msg::Previewed(id, r.unwrap_or_else(died))),
                )
            }
            Effect::Share(s) => {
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
                    |r| Msg::Model(model::Msg::Done(r.unwrap_or_else(died))),
                )
            }
        }
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        view::page(self, l)
    }
}

impl Host for SkillsView {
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
        self.update(msg).into()
    }

    fn opened(&mut self, at: Roster<'_>, _who: &Profiled) -> Step<Msg> {
        self.set_projects(at.list(), at.selected());
        self.open().into()
    }

    fn profile(&mut self, who: &Profiled, _shown: bool) -> Step<Msg> {
        self.set_profile(who.clone()).into()
    }

    fn bus(&mut self, event: &Event) -> Step<Msg> {
        self.on_bus(event).into()
    }
}
