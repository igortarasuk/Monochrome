use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use iced::futures::{Stream, stream};
use iced::{Subscription, Task};
use mono_agents::forge::{PipelineCache, Snapshot as Pipelines};
use mono_core::diagnostics::{DiagnosticsCache, Snapshot as Lints};

use super::{App, Message, keyed};
use crate::pool::Pool;
use crate::refresher;
use crate::views::repo::model as repo_model;

#[derive(Clone)]
pub(super) struct PipelineWatch(pub(super) Arc<PipelineCache>);

impl Hash for PipelineWatch {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "mono-pipeline-cache".hash(state);
    }
}

pub(super) fn pipeline_events(watch: &PipelineWatch) -> impl Stream<Item = Message> + use<> {
    let mut rx = watch.0.subscribe();
    rx.mark_changed();
    stream::unfold(rx, |mut rx| async move {
        rx.changed().await.ok()?;
        let found = rx.borrow_and_update().clone();
        Some((Message::Pipelines(found), rx))
    })
}

#[derive(Clone)]
pub(super) struct DiagnosticsWatch(pub(super) Arc<DiagnosticsCache>);

impl Hash for DiagnosticsWatch {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "mono-diagnostics-cache".hash(state);
    }
}

pub(super) fn diagnostics_events(watch: &DiagnosticsWatch) -> impl Stream<Item = Message> + use<> {
    let mut rx = watch.0.subscribe();
    rx.mark_changed();
    stream::unfold(rx, |mut rx| async move {
        rx.changed().await.ok()?;
        let found = rx.borrow_and_update().clone();
        Some((Message::Diagnostics(found), rx))
    })
}

pub(super) fn refresh_period(pool: &Pool, db: PathBuf) -> Task<Message> {
    pool.task(
        move || refresher::read_period(&db),
        |period| Message::RefreshPeriod(period.unwrap_or_default()),
    )
}

impl App {
    pub(super) fn sync_refresher(&mut self) -> Task<Message> {
        let repos = self.rail.model.projects().into_iter().map(|(id, _)| id);
        let key = self
            .background
            .refresh
            .as_ref()
            .and_then(|period| refresher::wanted(period, self.db.is_some(), repos.collect()));
        let Some(db) = self.db.clone() else {
            return Task::none();
        };
        let mr = self.background.refresher.want(key.clone());
        let ci = self.background.pipeline_refresher.want(key);
        let (bus, runners, handle) = (
            self.bus.0.clone(),
            self.background.runners.clone(),
            self.pool.0.clone(),
        );
        let search = self.agents.launch.search_path();
        let mut tasks = Vec::new();
        if let Some((seq, key)) = mr {
            let (db, bus, runners, handle) =
                (db.clone(), bus.clone(), runners.clone(), handle.clone());
            let search = search.clone();
            tasks.push(Task::perform(
                self.pool
                    .run(move || refresher::start(&db, &search, bus, runners, &key, &handle)),
                move |r| {
                    Message::RefresherStarted(seq, r.unwrap_or(Err("the start job died".into())))
                },
            ));
        }
        if let Some((seq, key)) = ci {
            let cache = self.background.pipeline_cache.clone();
            tasks.push(Task::perform(
                self.pool.run(move || {
                    refresher::pipeline::start(&db, &search, &bus, runners, cache, &key, &handle)
                }),
                move |r| {
                    let died = Err("the start job died".into());
                    Message::PipelineRefresherStarted(seq, r.unwrap_or(died))
                },
            ));
        }
        Task::batch(tasks)
    }

    pub(super) fn pipelines_found(&mut self, found: Pipelines) -> Task<Message> {
        self.background.pipelines = found;
        let now = self.background.pipelines.clone();
        let alerts = self.ci_alerts(&now);
        let shown = Task::batch(self.projects.iter_mut().map(|(id, v)| {
            let entry = self.background.pipelines.get(id).cloned().map(Box::new);
            keyed(*id, v.apply(repo_model::Msg::Pipeline(entry)))
        }));
        Task::batch([shown, alerts])
    }

    pub(super) fn lints_found(&mut self, found: Lints) -> Task<Message> {
        self.background.lints = found;
        Task::batch(self.projects.iter_mut().map(|(id, v)| {
            let entry = self.background.lints.get(id).cloned().map(Box::new);
            keyed(*id, v.apply(repo_model::Msg::Diagnostics(entry)))
        }))
    }
    pub(super) fn refresher_started(
        &mut self,
        seq: u64,
        result: Result<refresher::Started, String>,
    ) -> Task<Message> {
        match result {
            Ok(started) => self.background.refresher.started(seq, started),
            Err(why) => {
                tracing::warn!("merge request refresher: {why}");
                self.background.refresher.failed(seq);
            }
        }
        Task::none()
    }

    pub(super) fn pipeline_refresher_started(
        &mut self,
        seq: u64,
        result: Result<refresher::Started, String>,
    ) -> Task<Message> {
        match result {
            Ok(started) => self.background.pipeline_refresher.started(seq, started),
            Err(why) => {
                tracing::warn!("pipeline refresher: {why}");
                self.background.pipeline_refresher.failed(seq);
            }
        }
        Task::none()
    }
}

pub(super) fn watches(app: &App) -> Subscription<Message> {
    Subscription::batch([
        Subscription::run_with(
            PipelineWatch(app.background.pipeline_cache.clone()),
            pipeline_events,
        ),
        Subscription::run_with(
            DiagnosticsWatch(app.background.diag_cache.clone()),
            diagnostics_events,
        ),
    ])
}
