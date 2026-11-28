mod jobs;
pub(crate) mod model;
mod view;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iced::{Element, Subscription, Task};
use mono_agents::secrets::Use;
use mono_core::store::profiles::Profiled;
use mono_core::zone::LocalZone;

use self::model::{Effect, SecretsModel};
use crate::clipboard::Cleared;
use crate::pages::{Env, Host, Roster, Stage, Step, profile_dir};
use crate::pool::Pool;
use crate::theme::Look;
use crate::widgets::virtual_list::{Port, VirtualList};
use crate::wiring::Trust;

const LIST: &str = "secrets-list";
const TRAIL: &str = "secrets-trail";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
    Trail(Port),
    LetGo,
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

pub(crate) struct SecretsView {
    pool: Pool,
    env: jobs::Env,
    zone: LocalZone,
    pub(crate) model: SecretsModel,
    list: VirtualList,
    trail_list: VirtualList,
    clear_after: Duration,
    clearer: Arc<dyn Fn(&str) -> Cleared + Send + Sync>,
}

impl SecretsView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>, zone: LocalZone, trust: Trust) -> Self {
        Self {
            pool,
            env: jobs::Env {
                db,
                gate: trust.gate,
                archive: trust.audit,
            },
            zone,
            model: SecretsModel::default(),
            list: VirtualList::token(LIST, Look::row2),
            trail_list: VirtualList::rows(TRAIL),
            clear_after: model::CLEAR_AFTER,
            clearer: Arc::new(crate::clipboard::clear_if_ours),
        }
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
        self.trail_list.follow(look);
    }

    pub(crate) fn open(&mut self) -> Task<Msg> {
        self.apply(model::Msg::Opened)
    }

    /// Wipes a copied secret that is still waiting for its delayed clear,
    /// when the clipboard still holds it. For the last moments of the app.
    pub(crate) fn clear_pending(&mut self) {
        for v in self.model.take_armed() {
            if let Cleared::Failed(why) = (self.clearer)(v.expose()) {
                tracing::warn!("clipboard not cleared at exit: {why}");
            }
        }
    }

    pub(crate) fn release(&mut self) {
        if self.model.holding() {
            let _ = self.model.update(model::Msg::HoldUp);
        }
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Model(m) => self.apply(m),
            Msg::Scrolled(port) => {
                self.list.scrolled(port);
                Task::none()
            }
            Msg::Trail(port) => {
                self.trail_list.scrolled(port);
                Task::none()
            }
            Msg::LetGo => {
                self.release();
                Task::none()
            }
        }
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> Task<Msg> {
        let shown = self.model.trail().key().cloned();
        let fx = self.model.update(msg);
        let mut tasks = Vec::new();
        if self.model.trail().key() != shown.as_ref() {
            tasks.push(self.trail_list.set_source(self.model.trail().generation()));
        }
        tasks.extend(fx.into_iter().map(|e| self.effect(e)));
        Task::batch(tasks)
    }

    fn effect(&self, e: Effect) -> Task<Msg> {
        use model::Msg as M;
        let env = self.env.clone();
        match e {
            Effect::Read { generation } => self.pool.task(
                move || env.read(),
                move |r| {
                    Msg::Model(M::Read {
                        generation,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::History { generation, key } => {
                let again = key.clone();
                self.pool.task(
                    move || env.history(&key),
                    move |r| {
                        Msg::Model(M::History {
                            generation,
                            key: again,
                            result: r.unwrap_or_else(died),
                        })
                    },
                )
            }
            Effect::Reveal { ticket, key } => {
                let again = key.clone();
                self.pool.task(
                    move || env.reveal(&key, Use::Reveal),
                    move |r| {
                        Msg::Model(M::Revealed {
                            ticket,
                            key: again,
                            result: r.unwrap_or_else(died),
                        })
                    },
                )
            }
            Effect::Copy { key, name } => {
                let again = key.clone();
                self.pool.task(
                    move || env.reveal(&key, Use::Copy),
                    move |r| {
                        Msg::Model(M::Copied {
                            key: again,
                            name,
                            result: r.unwrap_or_else(died),
                        })
                    },
                )
            }
            Effect::Apply { edit, after } => self.pool.task(
                move || env.apply(edit),
                move |r| {
                    Msg::Model(M::Edited {
                        after,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::Write(v) => iced::clipboard::write(v.expose().to_owned()),
            Effect::ClearLater(v) => {
                let wait = self.pool.sleep(self.clear_after);
                Task::future(wait).map(move |()| Msg::Model(M::ClearDue(v.clone())))
            }
            Effect::ClearIfOurs(v) => {
                let clear = Arc::clone(&self.clearer);
                self.pool.task(
                    move || clear(v.expose()),
                    |r| {
                        Msg::Model(M::Cleared(
                            r.unwrap_or_else(|| Cleared::Failed("the clear task died".into())),
                        ))
                    },
                )
            }
        }
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "the signature iced's listen_with takes"
)]
pub(crate) fn let_go_event(
    event: iced::Event,
    _status: iced::event::Status,
    _id: iced::window::Id,
) -> Option<Msg> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left))
        | iced::Event::Window(iced::window::Event::Unfocused) => Some(Msg::LetGo),
        _ => None,
    }
}

impl Host for SecretsView {
    type Msg = Msg;
    const COVERS: bool = true;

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

    fn opened(&mut self, at: Roster<'_>, who: &Profiled) -> Step<Msg> {
        let projects = at
            .searchable()
            .into_iter()
            .map(|(p, _)| model::Project {
                id: p.id,
                name: p.name.clone(),
            })
            .collect();
        self.model.set_projects(projects);
        self.model.set_who(profile_dir(who));
        self.open().into()
    }

    fn profile(&mut self, who: &Profiled, shown: bool) -> Step<Msg> {
        if self.model.set_who(profile_dir(who)) && shown {
            return self.open().into();
        }
        Step::none()
    }

    fn stage(&mut self, stage: Stage) -> Step<Msg> {
        if !stage.now || stage.covered {
            self.release();
        }
        Step::none()
    }

    fn quit(&mut self) {
        self.clear_pending();
    }

    fn listen(&self) -> Option<Subscription<Msg>> {
        self.model
            .holding()
            .then(|| iced::event::listen_with(let_go_event))
    }
}

#[cfg(test)]
mod tests;
