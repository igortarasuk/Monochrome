use std::sync::Arc;
use std::time::Instant;

use iced::Task;
use mono_agents::harness::Attachment;

use super::agent;
use super::archive::Decision;
use super::model::{self, Effect, TabId};
use super::term;
use super::transcript;
use super::{Ctx, Msg, SessionView, Shared};
use crate::views::repo::jobs;
use crate::wiring::Ties;

pub(super) fn end_task(
    ctx: &Ctx<'_>,
    ties: Ties,
    recorder: mono_agents::harness::Recorder,
    model: Option<String>,
    outcome: &'static str,
    before: impl FnOnce() + Send + 'static,
) -> Task<Msg> {
    let (repo, db) = (ctx.repo.clone(), ctx.db.clone());
    ctx.pool.task(
        move || {
            before();
            let end = |s: &mono_core::store::Store| {
                agent::end_row(s, &recorder, model.as_deref(), outcome, &ties)
            };
            let open = repo.filter(|r| jobs::with_store(r, |_| ()).is_some());
            match (open, db) {
                (Some(r), _) => jobs::with_store(&r, end).unwrap_or(Ok(false)),
                (None, Some(db)) => match jobs::open_store_at(&db) {
                    Some(s) => end(&s),
                    None => Err("the store cannot be opened".into()),
                },
                (None, None) => Err("no store to end the session row in".into()),
            }
        },
        |r| Msg::Finished(r.unwrap_or_else(|| Err("the job was lost".into()))),
    )
}

impl SessionView {
    pub(super) fn effect(&mut self, e: Effect, ctx: &Ctx<'_>) -> Task<Msg> {
        match e {
            Effect::StartShell(id) => self.start_shell(id, ctx),
            Effect::StartAgent { id, resolve } => self.start_effect(ctx, id, resolve),
            Effect::Continue { id, text, images } => self.continue_or_return(id, text, images, ctx),
            Effect::Resume { id, paused, answer } => self.resume_paused(id, paused, answer, ctx),
            Effect::Abandon(paused) => ctx.pool.task(
                move || {
                    let why = "closed before it started".to_owned();
                    drop(agent::abandon(&paused, "closed before it started", why));
                },
                |_| Msg::Abandoned,
            ),
            Effect::Layout(job) => self.lay_out(job, ctx),
            Effect::Copy(text) => iced::clipboard::write(text),
            Effect::Finish {
                recorder,
                choice,
                model,
                outcome,
            } => {
                let stored = recorder.clone();
                end_task(ctx, self.ties(ctx), recorder, model, outcome, move || {
                    if let Err(e) = stored.append_picks(&choice.picks()) {
                        tracing::warn!("session picks not stored: {:?}", e.kind());
                    }
                })
            }
            Effect::Decided {
                id,
                allowed,
                delivered,
                tool,
                summary,
                input,
            } => {
                let d = Decision {
                    allowed,
                    delivered,
                    tool,
                    summary,
                    input,
                };
                self.archive_decision(id, &d, ctx)
            }
            Effect::Cache { id, session } => self.read_cache(id, session, ctx),
            Effect::Gateway {
                id,
                session,
                request_ids,
                lookup,
            } => self.read_gate(id, session, request_ids, lookup, ctx),
            Effect::Record { recorder, picks } => ctx.pool.task(
                move || {
                    if let Err(e) = recorder.append_picks(&picks) {
                        tracing::warn!("session picks not stored: {:?}", e.kind());
                    }
                },
                |_| Msg::Finished(Ok(true)),
            ),
            Effect::Learn(l) => self.learn_pass(l, ctx),
            Effect::UndoPass { id, entry, pass } => Self::undo_pass(id, entry, pass, ctx),
            Effect::Retire(w) => Self::retire_tree(w, ctx),
        }
    }
    pub(super) fn start_shell(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let spec = match self.shell_spec(ctx.root, self.cells) {
            Ok(s) => s,
            Err(why) => {
                self.model.shell_failed(id, why);
                return Task::none();
            }
        };
        ctx.pool.task(
            move || term::start(&spec, id).map(Shared::new),
            move |r| {
                let r = r.unwrap_or_else(|| Err("the terminal job was lost".into()));
                Msg::ShellStarted(id, r)
            },
        )
    }

    pub(super) fn continue_or_return(
        &mut self,
        id: TabId,
        text: String,
        images: Vec<Attachment>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let task = self.continue_agent(ctx, id, text, images);
        let failed = self.model.agent(id).is_some_and(|a| {
            matches!(
                a.state,
                model::RunState::Failed(_) | model::RunState::Refused(_)
            )
        });
        if failed {
            self.give_back(id);
        }
        task
    }

    pub(super) fn resume_paused(
        &mut self,
        id: TabId,
        paused: Box<agent::Paused>,
        answer: agent::Answer,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let launch = self.model.launch_of(id);
        ctx.pool.task(
            move || {
                (
                    agent::resume(paused, answer).map(Shared::new),
                    Instant::now(),
                )
            },
            move |r| {
                let (r, at) =
                    r.unwrap_or_else(|| (Err("the session job was lost".into()), Instant::now()));
                Msg::AgentStarted(id, launch, r, at)
            },
        )
    }

    pub(super) fn lay_out(&mut self, job: model::LayoutJob, ctx: &Ctx<'_>) -> Task<Msg> {
        let fit = transcript::prose::Fit::of(self.look);
        ctx.pool.task(
            move || {
                let laid = transcript::layout_fit(&job.entries, &job.open, job.cols, Some(fit));
                (job.id, job.rev, Arc::new(laid))
            },
            |r| match r {
                Some((id, rev, laid)) => Msg::Laid(id, rev, laid),
                None => Msg::Finished(Err("a layout job was lost".into())),
            },
        )
    }

    pub(super) fn read_cache(&mut self, id: TabId, session: String, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(store) = self.wiring.audit.clone() else {
            return Task::none();
        };
        let pool = ctx.pool.clone();
        Task::perform(
            async move {
                pool.sleep(model::GATE_WAIT).await;
                pool.run(move || store.cache(&session).ok().flatten()).await
            },
            move |c| Msg::Cached(id, c.flatten().map(Box::new)),
        )
    }

    pub(super) fn read_gate(
        &mut self,
        id: TabId,
        session: String,
        request_ids: Vec<String>,
        lookup: model::Lookup,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let Some(store) = self.wiring.audit.clone() else {
            let why = transcript::gate::NO_ARCHIVE.to_owned();
            return Task::done(Msg::Gated(id, request_ids, Err(why), lookup));
        };
        let wait = (lookup == model::Lookup::TurnEnd).then_some(model::GATE_WAIT);
        let pool = ctx.pool.clone();
        let ids = request_ids.clone();
        Task::perform(
            async move {
                if let Some(d) = wait {
                    pool.sleep(d).await;
                }
                pool.run(move || transcript::gate::read(&store, &session, &ids))
                    .await
            },
            move |found| {
                let found = found.unwrap_or_else(|| Err(transcript::gate::STOPPED.to_owned()));
                Msg::Gated(id, request_ids, found, lookup)
            },
        )
    }

    pub(super) fn learn_pass(&mut self, l: model::Learn, ctx: &Ctx<'_>) -> Task<Msg> {
        let (Some(repo), Some(store_dir)) = (ctx.repo.clone(), ctx.store_dir.clone()) else {
            tracing::warn!("memory pass skipped: no repository or store");
            return Task::none();
        };
        let tab = l.tab;
        let job = agent::LearnJob {
            harness: self.harness.clone(),
            repo,
            store_dir,
            path_env: self.env.path.clone().unwrap_or_default(),
            gate: ctx.gate.clone(),
            learn: l,
        };
        ctx.pool.task(
            move || {
                let r = agent::learn(&job);
                if let Some(w) = &job.learn.then_retire
                    && let Err(e) = agent::retire(&job.repo, job.gate.as_deref(), w)
                {
                    tracing::warn!("worktree {} kept: {e}", w.path.display());
                }
                r
            },
            move |r| Msg::Learned(tab, r.unwrap_or_else(|| Err("the job was lost".into()))),
        )
    }

    pub(super) fn undo_pass(id: TabId, entry: usize, pass: i64, ctx: &Ctx<'_>) -> Task<Msg> {
        let (db, repo) = (
            ctx.db.clone(),
            ctx.repo
                .as_ref()
                .and_then(|r| r.repo_row.as_ref())
                .map(|r| r.id),
        );
        let Some(repo) = repo else {
            return Task::done(Msg::PassUndone(id, entry, Err("no project".into())));
        };
        ctx.pool.task(
            move || crate::views::memory::jobs::undo(db.as_deref(), repo, pass),
            move |r| {
                Msg::PassUndone(
                    id,
                    entry,
                    r.unwrap_or_else(|| Err("the job was lost".into())),
                )
            },
        )
    }

    pub(super) fn retire_tree(w: agent::OwnWorktree, ctx: &Ctx<'_>) -> Task<Msg> {
        let (Some(repo), gate) = (ctx.repo.clone(), ctx.gate.clone()) else {
            tracing::warn!("worktree {} kept: no repository", w.path.display());
            return Task::none();
        };
        let id = w.session;
        ctx.pool.task(
            move || agent::retire(&repo, gate.as_deref(), &w),
            move |r| Msg::Retired(id, r.unwrap_or_else(|| Err("the job was lost".into()))),
        )
    }
}
