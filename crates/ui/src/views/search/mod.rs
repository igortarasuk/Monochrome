mod jobs;
pub(crate) mod model;
mod view;

use std::path::PathBuf;

use crate::widgets::virtual_list::Port;
use iced::{Element, Task};
use mono_core::store::profiles::Profiled;

pub(crate) use self::model::{Act, Known};
use self::model::{Effect, Kind, SearchModel};
#[cfg(test)]
pub(crate) use self::view::{MODES_ID, QUERY_ID};
use crate::keymap;
use crate::pages::{Ask, Env, Host, Keys, Page, Roster, Step, profile_dir};
use crate::pool::Pool;
use crate::theme::Look;
use crate::widgets::virtual_list::VirtualList;

const SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

const LIST: &str = "global-search-list";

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

pub(crate) struct SearchView {
    pool: Pool,
    db: Option<PathBuf>,
    who: Option<String>,
    git_path: std::ffi::OsString,
    pub(crate) model: SearchModel,
    list: VirtualList,
    look: Look,
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

impl SearchView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>) -> Self {
        Self {
            pool,
            db,
            who: None,
            git_path: std::ffi::OsString::new(),
            model: SearchModel::default(),
            list: VirtualList::rows(LIST),
            look: Look::default(),
        }
    }

    #[must_use]
    pub(crate) fn with_git_path(mut self, path: std::ffi::OsString) -> Self {
        self.git_path = path;
        self
    }

    pub(crate) fn set_profile(&mut self, who: Option<String>) {
        self.who = who;
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
        self.look = look;
    }

    pub(crate) fn update(&mut self, msg: Msg, known: &[Known]) -> (Task<Msg>, Vec<Act>) {
        match msg {
            Msg::Model(m) => self.apply(m, known),
            Msg::Scrolled(v) => {
                self.list.scrolled(v);
                (Task::none(), Vec::new())
            }
        }
    }

    pub(crate) fn apply(&mut self, msg: model::Msg, known: &[Known]) -> (Task<Msg>, Vec<Act>) {
        let epoch = self.model.epoch();
        let fx = self.model.update(msg, known);
        let mut tasks = Vec::new();
        let mut acts = Vec::new();
        if self.model.epoch() != epoch {
            tasks.push(self.list.set_source(self.model.epoch()));
        }
        for e in fx {
            match e {
                Effect::Act(a) => acts.push(a),
                e => tasks.push(self.effect(e)),
            }
        }
        (Task::batch(tasks), acts)
    }

    fn effect(&mut self, e: Effect) -> Task<Msg> {
        use model::Msg as M;
        let db = self.db.clone();
        let git_path = self.git_path.clone();
        match e {
            Effect::List {
                repo,
                generation,
                root,
            } => self.pool.task(
                move || jobs::list(db.as_deref(), &git_path, &root),
                move |r| {
                    Msg::Model(M::Listed {
                        repo,
                        generation,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::Rank(job) => {
                let seq = job.seq;
                self.pool.task(
                    move || jobs::rank(&job),
                    move |r| {
                        Msg::Model(match r {
                            Some(out) => M::Files {
                                seq,
                                out: Box::new(out),
                            },
                            None => M::Died(Kind::File),
                        })
                    },
                )
            }
            Effect::Sessions { seq, query, cancel } => {
                let who = self.who.clone();
                self.pool.task(
                    move || jobs::sessions(db.as_deref(), &query, &cancel, who.as_deref()),
                    move |r| {
                        Msg::Model(match r {
                            Some(result) => M::Sessions { seq, result },
                            None => M::Died(Kind::Session),
                        })
                    },
                )
            }
            Effect::Focus => iced::widget::operation::focus(view::QUERY_ID),
            Effect::Settle(ticket) => {
                Task::future(self.pool.sleep(SETTLE)).map(move |()| Msg::Model(M::Settled(ticket)))
            }
            Effect::Reveal(ix) => {
                let heights = view::heights(self.look, self.model.rows());
                self.list.reveal_sized(ix, &heights)
            }
            Effect::Act(_) => Task::none(),
        }
    }
}

fn known(at: Roster<'_>) -> Vec<Known> {
    at.searchable()
        .into_iter()
        .map(|(p, group)| Known {
            id: p.id,
            name: p.name.clone(),
            group: group.map(str::to_owned),
            root: p.path.clone(),
            generation: at.generation(p.id),
        })
        .collect()
}

fn ask_of(act: Act) -> Ask {
    match act {
        Act::Project(repo) => Ask::ShowProject {
            repo,
            close: Some(Page::Search),
        },
        Act::File { repo, path } => Ask::ShowFile { repo, path },
        Act::Session { repo, .. } => Ask::Sessions { repo },
    }
}

impl Host for SearchView {
    type Msg = Msg;
    const COVERS: bool = true;

    fn build(env: &Env) -> Self {
        Self::new(env.pool.clone(), env.db.clone()).with_git_path(env.wiring.launch.search_path())
    }

    fn look(&mut self, look: Look) {
        self.follow(look);
    }

    fn page(&self, look: Look) -> Element<'_, Msg> {
        self.view(look)
    }

    fn handle(&mut self, msg: Msg, at: Roster<'_>) -> Step<Msg> {
        let (task, acts) = self.update(msg, &known(at));
        Step::with(task, acts.into_iter().map(ask_of).collect())
    }

    fn opened(&mut self, at: Roster<'_>, _who: &Profiled) -> Step<Msg> {
        self.handle(Msg::Model(model::Msg::Opened), at)
    }

    fn profile(&mut self, who: &Profiled, _shown: bool) -> Step<Msg> {
        self.set_profile(profile_dir(who));
        Step::none()
    }

    fn chord(&self, keys: &Keys<'_>) -> Option<Msg> {
        if keys.overlay {
            return None;
        }
        if let Some(mode) = keymap::search_mode_for(keys.chord) {
            return Some(Msg::Model(model::Msg::Mode(mode)));
        }
        keymap::search_page_nav(keys.chord, keys.captured)
            .map(|nav| Msg::Model(model::Msg::Key(nav)))
    }

    fn escape(&self) -> Option<Msg> {
        Some(Msg::Model(model::Msg::Clear))
    }
}

#[cfg(test)]
mod tests;
