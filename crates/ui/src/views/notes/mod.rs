pub(crate) mod jobs;
pub(crate) mod model;
#[cfg(test)]
mod tests;
mod view;

use std::path::PathBuf;

use iced::widget::text_editor;
use iced::{Element, Task};
use mono_core::domain::{RepoId, SessionId};
use mono_core::store::profiles::Profiled;
use mono_core::zone::LocalZone;

use self::model::{Effect, NotesModel, Project};
use crate::pages::{Ask, Env, Host, Roster, Step};
use crate::pool::Pool;
use crate::theme::Look;
use crate::widgets::virtual_list::{Port, VirtualList};
use crate::wiring::Trust;

const LIST_ID: &str = "notes-list";
const BODY_ID: &str = "notes-body";
pub(crate) const SEARCH_ID: &str = "notes-search";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
    BodyScrolled(Port),
    Editor(text_editor::Action),
    Save,
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Session { repo: RepoId, id: SessionId },
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

pub(crate) struct NotesView {
    pool: Pool,
    db: Option<PathBuf>,
    zone: LocalZone,
    trust: Trust,
    pub(crate) model: NotesModel,
    list: VirtualList,
    body: VirtualList,
    pub(crate) editor: text_editor::Content,
    look: Look,
    key: u64,
    who: mono_core::store::profiles::Profiled,
}

impl NotesView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>, zone: LocalZone, trust: Trust) -> Self {
        Self {
            pool,
            db,
            zone,
            trust,
            model: NotesModel::default(),
            list: VirtualList::token(LIST_ID, Look::row2),
            body: VirtualList::rows(BODY_ID).tracking_width(),
            editor: text_editor::Content::new(),
            look: Look::DEFAULT,
            key: 0,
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
        self.update(Msg::Model(model::Msg::Reload)).0
    }

    pub(crate) fn set_projects(&mut self, list: Vec<(RepoId, String)>, current: Option<RepoId>) {
        let list = list
            .into_iter()
            .map(|(id, name)| Project { id, name })
            .collect();
        self.model.set_projects(list, current);
    }

    pub(crate) fn open(&mut self) -> Task<Msg> {
        self.apply(model::Msg::Opened).0
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.look = look;
        self.list.follow(look);
        self.body.follow(look);
    }

    pub(crate) fn update(&mut self, msg: Msg) -> (Task<Msg>, Vec<Act>) {
        match msg {
            Msg::Model(m) => self.apply(m),
            Msg::Scrolled(p) => {
                self.list.scrolled(p);
                (Task::none(), Vec::new())
            }
            Msg::BodyScrolled(p) => {
                self.body.scrolled(p);
                let cols = crate::views::session::view::columns(self.look, p.width);
                self.apply(model::Msg::Cols(cols))
            }
            Msg::Editor(a) => {
                self.editor.perform(a);
                (Task::none(), Vec::new())
            }
            Msg::Save => {
                let body = self.editor.text().trim_end().to_owned();
                self.apply(model::Msg::Save(body))
            }
        }
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> (Task<Msg>, Vec<Act>) {
        let repo = self.model.repo();
        let fx = self.model.update(msg);
        let mut tasks = Vec::new();
        let mut acts = Vec::new();
        if self.model.repo() != repo {
            self.key += 1;
            tasks.push(self.list.set_source(self.key));
        }
        for e in fx {
            match e {
                Effect::OpenSession { repo, session } => {
                    acts.push(Act::Session { repo, id: session });
                }
                Effect::Fill(body) => self.editor = text_editor::Content::with_text(&body),
                e => tasks.push(self.effect(e)),
            }
        }
        (Task::batch(tasks), acts)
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
            Effect::Render {
                id,
                generation,
                body,
                cols,
            } => self.pool.task(
                move || jobs::render(id, generation, &body, cols),
                move |r| match r {
                    Some(r) => Msg::Model(M::Rendered(r)),
                    None => Msg::Model(M::Done(died())),
                },
            ),
            Effect::Run { repo, id, op } => {
                let who = self.who.clone();
                self.pool.task(
                    move || jobs::run(db.as_deref(), (repo, &who), id, op, &trust),
                    done,
                )
            }
            Effect::Preview { repo, id } => {
                let who = self.who.clone();
                let item = mono_sync::share::Item::Note(id);
                self.pool.task(
                    move || crate::views::share::load(db.as_deref(), (repo, &who), &item, &trust),
                    move |r| Msg::Model(M::Previewed(id, r.unwrap_or_else(died))),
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
                    done,
                )
            }
            Effect::Save {
                repo,
                id,
                title,
                body,
                kind,
            } => self.pool.task(
                move || jobs::save(db.as_deref(), repo, id, (&title, &body, &kind)),
                done,
            ),
            Effect::Copy(text) => iced::clipboard::write(text),
            Effect::Fill(_) | Effect::OpenSession { .. } => Task::none(),
        }
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        view::page(self, l)
    }
}

impl Host for NotesView {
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
        let (task, acts) = self.update(msg);
        let asks = acts
            .into_iter()
            .map(|act| match act {
                Act::Session { repo, id } => Ask::Session { repo, id },
            })
            .collect();
        Step::with(task, asks)
    }

    fn opened(&mut self, at: Roster<'_>, _who: &Profiled) -> Step<Msg> {
        self.set_projects(at.list(), at.selected());
        self.open().into()
    }

    fn profile(&mut self, who: &Profiled, _shown: bool) -> Step<Msg> {
        self.set_profile(who.clone()).into()
    }
}
