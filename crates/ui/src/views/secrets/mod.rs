mod jobs;
pub(crate) mod model;
mod view;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iced::Task;
use mono_agents::secrets::Use;
use time::UtcOffset;

use self::model::{Effect, SecretsModel};
use crate::clipboard::Cleared;
use crate::theme::Look;
use crate::views::repo::jobs::Pool;
use crate::widgets::virtual_list::{Port, VirtualList};

const LIST: &str = "secrets-list";
const TRAIL: &str = "secrets-trail";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
    Trail(Port),
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

pub(crate) struct SecretsView {
    pool: Pool,
    env: jobs::Env,
    offset: UtcOffset,
    pub(crate) model: SecretsModel,
    list: VirtualList,
    trail_list: VirtualList,
    clear_after: Duration,
    clearer: Arc<dyn Fn(&str) -> Cleared + Send + Sync>,
}

impl SecretsView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>, offset: UtcOffset) -> Self {
        let wiring = crate::wiring::current();
        Self {
            pool,
            env: jobs::Env {
                db,
                gate: wiring.gate,
                archive: wiring.audit,
            },
            offset,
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

#[cfg(test)]
mod tests;
