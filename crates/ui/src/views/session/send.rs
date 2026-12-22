use iced::Task;
use iced::widget::text_editor;
use mono_agents::harness::Attachment;

use super::model::{self, TabId};
use super::{Ctx, Msg, SessionView, agent, cache, guard};

type BranchJob = Box<dyn FnOnce() -> Result<mono_agents::session_branch::Outcome, String> + Send>;

impl SessionView {
    pub(super) fn guard_send(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(text) = self.composer_text(id) else {
            return Task::none();
        };
        if let Some(answer) = self.own_command(id, &text, ctx) {
            return answer;
        }
        let open = self.model.agent(id).is_some_and(model::AgentTab::sendable);
        let shot = !self.shots_of(id).is_empty();
        if (text.trim().is_empty() && !shot) || !open {
            return Task::none();
        }
        if shot && !self.states.get(&id).is_some_and(|s| s.warned) {
            self.asking = Some(id);
            return Task::none();
        }
        if let Some(at) = self.expired_cache(id)
            && self.states.get(&id).and_then(|s| s.cache_ok) != Some(at)
        {
            self.cache_asking = Some(id);
            return Task::none();
        }
        if !self.guards.scan(id, &text) {
            return Task::none();
        }
        let gate = ctx.gate.clone();
        let session = self
            .model
            .agent(id)
            .and_then(|a| a.session)
            .map(|s| s.0.to_string());
        ctx.pool.task(
            {
                let text = text.clone();
                move || guard::sent(gate.as_deref(), session.as_deref(), &text)
            },
            move |s| s.map_or(Msg::GuardLost(id), |s| Msg::Guarded(id, text, s)),
        )
    }

    pub(super) fn dispatch(&mut self, id: TabId, text: &str, ctx: &Ctx<'_>) -> Task<Msg> {
        let shots = self.shots_of(id).to_vec();
        let images: Vec<Attachment> = shots
            .iter()
            .map(|s| Attachment {
                media_type: "image/png".to_owned(),
                bytes: s.png.clone(),
            })
            .collect();
        let check = self.branch_job(id, text, ctx);
        let lead = self.states.get(&id).and_then(|s| s.lead.clone());
        let sent = match &lead {
            Some(l) => self.model.send_led(id, Some(l), text, images.clone()),
            None => self.model.send(id, text, images.clone()),
        };
        let Some(fx) = sent else {
            return Task::none();
        };
        let state = self.state(id);
        state.lead = None;
        for sent in &shots {
            if let Some(at) = state.shots.iter().position(|p| p == sent) {
                state.shots.remove(at);
            }
        }
        state.unsent = Some((text.to_owned(), shots));
        state.composer = Some(text_editor::Content::new());
        let note = self.archive_message(id, text, &images, ctx);
        let jobs = Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        let check = check.map_or_else(Task::none, |job| self.start_check(id, job, ctx));
        Task::batch([note, jobs, self.jump_to_end(id), check])
    }

    fn start_check(&mut self, id: TabId, job: BranchJob, ctx: &Ctx<'_>) -> Task<Msg> {
        self.state(id).checking = true;
        ctx.pool.task(job, move |r| {
            Msg::BranchChecked(id, r.unwrap_or_else(|| Err("the check was lost".into())))
        })
    }

    fn branch_job(&self, id: TabId, text: &str, ctx: &Ctx<'_>) -> Option<BranchJob> {
        if self.states.get(&id).is_some_and(|s| s.checking) {
            return None;
        }
        let repo = ctx.repo.clone()?;
        let a = self.model.agent(id).filter(|a| a.sendable())?;
        let branch = a.origin.work_branch().filter(|b| b != "detached")?;
        let in_main = a.origin.worktree.is_none();
        let cwd = a
            .origin
            .worktree
            .as_ref()
            .map(|w| w.path.clone())
            .or_else(|| a.origin.cwd.clone())
            .unwrap_or_else(|| ctx.root.to_owned());
        let id8 = a
            .session
            .map(|s| {
                let hex = s.0.simple().to_string();
                hex[hex.len() - 8..].to_owned()
            })
            .unwrap_or_default();
        let names = self.fork_job(id, ctx).map(|fork| agent::NameJob {
            fork,
            task: a.about().unwrap_or_else(|| text.to_owned()),
        });
        let (project, git) = (ctx.root.to_owned(), repo.git.clone());
        let default = repo.policy.default_branch.clone();
        let remote = mono_git::base::choose_remote(None, repo.policy.remote.as_deref());
        Some(Box::new(move || {
            use mono_agents::session_branch as sb;
            let req = sb::Request {
                cwd: &cwd,
                project: &project,
                branch: Some(&branch),
                default: &default,
                remote: &remote,
                in_main,
            };
            let name = || names.as_ref().and_then(agent::fork_name);
            sb::check(&git, sb::memo(), &req, &name, &format!("mc/{id8}"))
        }))
    }

    pub(super) fn give_back(&mut self, id: TabId) {
        let Some((text, shots)) = self.states.get_mut(&id).and_then(|s| s.unsent.take()) else {
            return;
        };
        let content = self.composer_mut(id);
        if content.text().trim().is_empty() {
            *content = text_editor::Content::with_text(&text);
        }
        if !shots.is_empty() && self.shots_of(id).is_empty() {
            self.state(id).shots = shots;
        }
    }

    pub(super) fn expired_cache(&self, id: TabId) -> Option<time::OffsetDateTime> {
        let c = self.model.agent(id)?.cache.as_ref()?;
        cache::expired_at(c, time::OffsetDateTime::now_utc())
    }

    pub(super) fn asking_cache(&self, id: TabId) -> Option<&mono_agents::audit::CacheState> {
        if self.cache_asking != Some(id) {
            return None;
        }
        self.model.agent(id)?.cache.as_ref()
    }

    pub(super) fn cache_fresh(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        self.cache_asking = None;
        let draft = self.composer_text(id).unwrap_or_default();
        let title = self
            .model
            .tab(id)
            .map_or_else(String::new, |t| t.title.clone());
        self.set_composer(id, text_editor::Content::new());
        self.start_prompted(ctx, title, &draft)
    }
    pub(super) fn cache_resume(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        self.cache_asking = None;
        if let Some(at) = self.expired_cache(id) {
            self.state(id).cache_ok = Some(at);
        }
        self.guard_send(id, ctx)
    }

    pub(super) fn leases_lost(&mut self, lost: &[(String, String)], ctx: &Ctx<'_>) -> Task<Msg> {
        let fx: Vec<_> = lost
            .iter()
            .flat_map(|(s, why)| self.model.lose(s, why))
            .collect();
        Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
    }

    pub(super) fn send_pressed(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let empty = self.composer_text(id).is_none_or(|t| t.trim().is_empty())
            && self.shots_of(id).is_empty();
        if empty && let Some(fx) = self.model.push_queued(id) {
            return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        }
        self.guard_send(id, ctx)
    }

    pub(super) fn branch_checked(
        &mut self,
        id: TabId,
        r: &Result<mono_agents::session_branch::Outcome, String>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        if let Some(s) = self.states.get_mut(&id) {
            s.checking = false;
        }
        let (lead, fx) = self.model.branch_outcome(id, r);
        if let Some(l) = lead
            && self.model.tab(id).is_some()
        {
            self.state(id).lead = Some(l);
        }
        Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
    }

    pub(super) fn store_guarded(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let (Some(values), Some(gate)) = (self.guards.store(id), ctx.gate.clone()) else {
            return Task::none();
        };
        let session = self
            .model
            .agent(id)
            .and_then(|a| a.session)
            .map(|s| s.0.to_string());
        ctx.pool.task(
            move || gate.store_composer_secrets(session.as_deref(), &values),
            move |r| Msg::GuardStored(id, r.unwrap_or_else(|| Err("the job was lost".into()))),
        )
    }

    pub(super) fn force_send(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let fx = self.model.interrupt(id);
        let mut tasks: Vec<Task<Msg>> = fx.into_iter().map(|e| self.effect(e, ctx)).collect();
        tasks.push(self.guard_send(id, ctx));
        Task::batch(tasks)
    }
}
