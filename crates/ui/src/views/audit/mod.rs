pub(crate) mod doc;
mod jobs;
pub(crate) mod model;
pub(crate) mod rows;
pub(crate) mod rules;
mod rules_view;
pub(crate) mod shape;
mod timeline_view;
pub(crate) mod trace;
mod view;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iced::{Element, Task};
use mono_agents::audit::AuditStore;
use mono_agents::policy::Gatekeeper;
use mono_core::events::Event;
use mono_core::store::profiles::Profiled;
use mono_core::zone::LocalZone;
use time::OffsetDateTime;

pub(crate) use self::model::{Act, Project};
use self::model::{AuditModel, Effect};
#[cfg(test)]
pub(crate) use self::rules_view::TEST_ID;
#[cfg(test)]
pub(crate) use self::view::{
    BLOCK_IDS, CLEAR_ID, DETAIL_ID, EXPAND_IDS, FILTERS_ID, FULL_ID, NAV_ID, QUERY_ID, RULE_ID,
    RULE_TEXT_ID, nav_width, pair_side, pane_title, widths,
};
use crate::pages::{Ask, Env, Host, Roster, Step, profile_dir};
use crate::pool::Pool;
use crate::theme::Look;
use crate::widgets::virtual_list::{Port, VirtualList};
use crate::wiring::Trust;

const SETTLE: Duration = Duration::from_millis(150);
const STREAM: &str = "audit-stream";
const PANE_LISTS: [&str; 5] = [
    "audit-top-lines",
    "audit-sent-lines",
    "audit-changed-lines",
    "audit-answer-lines",
    "audit-log-lines",
];
const FULL_LIST: &str = "audit-full-lines";
const RULES_LIST: &str = "audit-rules-list";
const HITS_LIST: &str = "audit-rules-hits";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
    Pane(usize, Port),
    Full(Port),
    RulesScrolled(Port),
    HitsScrolled(Port),
    TimelineScrolled(Port),
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

pub(crate) struct AuditView {
    pool: Pool,
    store: Option<Arc<AuditStore>>,
    db: Option<PathBuf>,
    zone: LocalZone,
    gate: Option<Arc<Gatekeeper>>,
    git_path: std::ffi::OsString,
    pub(crate) model: AuditModel,
    stream: VirtualList,
    panes: [VirtualList; 5],
    laid: [rows::Laid; 5],
    full_list: VirtualList,
    full_laid: rows::Laid,
    look: Look,
    rules_list: VirtualList,
    hits_list: VirtualList,
    timeline: VirtualList,
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

impl AuditView {
    pub(crate) fn new(pool: Pool, trust: Trust, db: Option<PathBuf>, zone: LocalZone) -> Self {
        Self {
            pool,
            store: trust.audit,
            db,
            zone,
            gate: trust.gate,
            git_path: trust.git_path,
            model: AuditModel::default(),
            stream: VirtualList::token(STREAM, Look::row2),
            panes: PANE_LISTS.map(|id| VirtualList::rows(id).tracking_width()),
            laid: Default::default(),
            full_list: VirtualList::rows(FULL_LIST).tracking_width(),
            full_laid: rows::Laid::default(),
            look: Look::default(),
            rules_list: VirtualList::token(RULES_LIST, Look::row2),
            hits_list: VirtualList::rows(HITS_LIST),
            timeline: VirtualList::token(timeline_view::TIMELINE_ID, Look::row_h),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_gate(mut self, gate: Arc<Gatekeeper>) -> Self {
        self.gate = Some(gate);
        self
    }

    #[cfg(test)]
    pub(crate) fn stream_visible(&self) -> std::ops::Range<usize> {
        self.stream.visible(self.model.rows().len())
    }

    #[cfg(test)]
    pub(crate) fn full_wraps(&self) -> usize {
        self.full_laid.extra.len()
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.stream.follow(look);
        self.rules_list.follow(look);
        self.hits_list.follow(look);
        self.timeline.follow(look);
        self.full_list.follow(look);
        for p in &mut self.panes {
            p.follow(look);
        }
        self.look = look;
        self.relayout();
    }

    fn relayout(&mut self) {
        let l = self.look;
        let s = self.model.selected();
        for p in model::Pane::ALL {
            let width = self.panes[p.ix()].width();
            self.laid[p.ix()].refresh(l, s, p, width);
        }
        match s.and_then(|s| s.full) {
            Some(p) => self.full_laid.refresh(l, s, p, self.full_list.width()),
            None => self.full_laid = rows::Laid::default(),
        }
    }

    pub(crate) fn update(&mut self, msg: Msg) -> (Task<Msg>, Vec<Act>) {
        let out = self.handle(msg);
        self.relayout();
        out
    }

    fn handle(&mut self, msg: Msg) -> (Task<Msg>, Vec<Act>) {
        match msg {
            Msg::Model(m) => self.apply(m),
            Msg::Scrolled(port) => {
                self.stream.scrolled(port);
                let max = (port.content - port.height).max(0.0);
                self.apply(model::Msg::Scrolled {
                    offset: port.offset,
                    max,
                })
            }
            Msg::Pane(ix, port) => {
                if let Some(p) = self.panes.get_mut(ix) {
                    p.scrolled(port);
                }
                (Task::none(), Vec::new())
            }
            Msg::Full(port) => {
                self.full_list.scrolled(port);
                (Task::none(), Vec::new())
            }
            Msg::RulesScrolled(port) => {
                self.rules_list.scrolled(port);
                (Task::none(), Vec::new())
            }
            Msg::HitsScrolled(port) => {
                self.hits_list.scrolled(port);
                (Task::none(), Vec::new())
            }
            Msg::TimelineScrolled(port) => {
                self.timeline.scrolled(port);
                (Task::none(), Vec::new())
            }
        }
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> (Task<Msg>, Vec<Act>) {
        let opening = matches!(msg, model::Msg::Opened);
        let generation = self.model.generation();
        let picked = self.model.selected().map(|s| s.id);
        let full = self.model.selected().and_then(|s| s.full);
        let tested = self.model.rules().test_key();
        let fx = self.model.update(msg);
        let mut tasks = Vec::new();
        if opening {
            let (store, db, zone) = (self.store.clone(), self.db.clone(), self.zone.clone());
            tasks.push(self.pool.task(
                move || jobs::sessions_seen(store.as_deref(), db.as_deref(), &zone),
                |r| Msg::Model(model::Msg::Picks(r.unwrap_or_else(died))),
            ));
        }
        if self.model.rules().test_key() != tested {
            tasks.push(self.hits_list.set_source(self.model.rules().test_key()));
        }
        if self.model.generation() != generation {
            tasks.push(self.stream.set_source(self.model.generation()));
            tasks.push(self.timeline.set_source(self.model.generation()));
        }
        let now = self.model.selected().map(|s| s.id);
        if now != picked {
            let key = now.and_then(|id| u64::try_from(id).ok()).unwrap_or(0);
            for p in &mut self.panes {
                tasks.push(p.set_source(key));
            }
        }
        let shown = self.model.selected().and_then(|s| Some((s.id, s.full?)));
        if shown.map(|(_, p)| p) != full
            && let Some((id, p)) = shown
        {
            let key = u64::try_from(id).unwrap_or(0) * 8 + u64::try_from(p.ix()).unwrap_or(0) + 1;
            tasks.push(self.full_list.set_source(key));
        }
        self.relayout();
        let mut acts = Vec::new();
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
        let store = self.store.clone();
        let zone = self.zone.clone();
        match e {
            Effect::Query { generation, query } => self.pool.task(
                move || {
                    let now = OffsetDateTime::now_utc();
                    jobs::query(store.as_deref(), &query, None, now, &zone)
                },
                move |r| {
                    Msg::Model(M::Read {
                        generation,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::Live {
                generation,
                query,
                after,
            } => self.pool.task(
                move || {
                    let now = OffsetDateTime::now_utc();
                    jobs::live(store.as_deref(), &query, after, now, &zone)
                },
                move |r| {
                    Msg::Model(M::Lived {
                        generation,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::Detail { generation, id } => self.pool.task(
                move || jobs::detail(store.as_deref(), id).map(|d| d.map(Box::new)),
                move |r| {
                    Msg::Model(M::Detailed {
                        generation,
                        id,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::Commit {
                generation,
                id,
                root,
                path,
                at,
            } => {
                let db = self.db.clone();
                let git_path = self.git_path.clone();
                self.pool.task(
                    move || jobs::commit(db.as_deref(), &git_path, &root, path.as_deref(), &at),
                    move |r| {
                        Msg::Model(M::Committed {
                            generation,
                            id,
                            result: r.unwrap_or_else(died),
                        })
                    },
                )
            }
            Effect::Facts { generation, id } => self.pool.task(
                move || jobs::facts(store.as_deref(), id).map(Box::new),
                move |r| {
                    Msg::Model(M::Facted {
                        generation,
                        id,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::Traffic {
                generation,
                session,
            } => self.pool.task(
                move || jobs::traffic(store.as_deref(), &session),
                move |r| {
                    Msg::Model(M::Trafficked {
                        generation,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::Trace {
                generation,
                session,
            } => self.pool.task(
                move || jobs::trace(store.as_deref(), &session),
                move |r| {
                    Msg::Model(M::Traced {
                        generation,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::Upstream => {
                let db = self.db.clone();
                self.pool.task(
                    move || jobs::upstream(db.as_deref()),
                    |r| Msg::Model(M::Upstream(r.flatten())),
                )
            }
            Effect::Preview {
                id,
                ticket,
                rule,
                texts,
            } => self.pool.task(
                move || jobs::preview(&rule, &texts),
                move |r| {
                    Msg::Model(M::Previewed {
                        id,
                        ticket,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            Effect::SaveRule {
                id,
                ticket,
                target,
                rule,
            } => {
                let (db, gate) = (self.db.clone(), self.gate.clone());
                self.pool.task(
                    move || jobs::save_rule(db.as_deref(), gate.as_deref(), &target, rule),
                    move |r| {
                        Msg::Model(M::RuleSaved {
                            id,
                            ticket,
                            result: r.unwrap_or_else(died),
                        })
                    },
                )
            }
            Effect::Rules(e) => self.rules_effect(e),
            Effect::Settle(ticket) => {
                Task::future(self.pool.sleep(SETTLE)).map(move |()| Msg::Model(M::Settled(ticket)))
            }
            Effect::End => {
                let n = self.model.rows().len();
                if n == 0 {
                    Task::none()
                } else {
                    self.stream.reveal(0, n)
                }
            }
            Effect::Act(_) => Task::none(),
        }
    }

    fn rules_effect(&mut self, e: rules::Effect) -> Task<Msg> {
        use rules::Msg as R;
        let db = self.db.clone();
        let back = |m: R| Msg::Model(model::Msg::Rules(m));
        match e {
            rules::Effect::Load { job, scope } => self.pool.task(
                move || jobs::load_rules(db.as_deref(), scope),
                move |r| {
                    back(R::Loaded {
                        job,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            rules::Effect::Write {
                job,
                scope,
                base,
                rules,
            } => self.pool.task(
                move || jobs::save_rules(db.as_deref(), scope, &base, &rules),
                move |r| {
                    back(R::Written {
                        job,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
            rules::Effect::Remask => {
                let (store, gate) = (self.store.clone(), self.gate.clone());
                self.pool.task(
                    move || jobs::remask_archive(store.as_deref(), db.as_deref(), gate.as_deref()),
                    move |r| back(R::Remasked(r.unwrap_or_else(died))),
                )
            }
            rules::Effect::Test {
                ticket,
                rules,
                text,
            } => self.pool.task(
                move || jobs::test_rules(&rules, &text),
                move |r| {
                    back(R::Tested {
                        ticket,
                        result: r.unwrap_or_else(died),
                    })
                },
            ),
        }
    }
}

fn ask_of(act: Act) -> Ask {
    match act {
        Act::Session { repo, id } => Ask::Session { repo, id },
        Act::Copy(text) => Ask::Copy(text),
    }
}

impl AuditView {
    fn asking(&mut self, msg: model::Msg) -> Step<Msg> {
        let (task, acts) = self.apply(msg);
        Step::with(task, acts.into_iter().map(ask_of).collect())
    }
}

impl Host for AuditView {
    type Msg = Msg;
    const COVERS: bool = true;

    fn build(env: &Env) -> Self {
        Self::new(
            env.pool.clone(),
            env.wiring.trust(),
            env.db.clone(),
            env.zone.clone(),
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
        Step::with(task, acts.into_iter().map(ask_of).collect())
    }

    fn opened(&mut self, at: Roster<'_>, who: &Profiled) -> Step<Msg> {
        let projects = at
            .searchable()
            .into_iter()
            .map(|(p, _)| Project {
                id: p.id,
                name: p.name.clone(),
                root: p.path.clone(),
            })
            .collect();
        self.model.set_projects(projects);
        self.model.set_who(profile_dir(who));
        self.asking(model::Msg::Opened)
    }

    fn profile(&mut self, who: &Profiled, _shown: bool) -> Step<Msg> {
        self.model.set_who(profile_dir(who));
        Step::none()
    }

    fn bus(&mut self, event: &Event) -> Step<Msg> {
        match event {
            Event::Audit(_) => self.asking(model::Msg::Arrived),
            _ => Step::none(),
        }
    }

    fn closed(&mut self) {
        let _ = self.model.update(model::Msg::Closed);
    }

    fn escape(&self) -> Option<Msg> {
        Some(Msg::Model(model::Msg::Escape))
    }
}

#[cfg(test)]
mod tests;
