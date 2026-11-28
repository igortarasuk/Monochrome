use iced::Task;

use super::model::{self, TabId};
use super::{Ctx, Msg, SessionView};

const JOB_LOST: &str = "the job was dropped";

impl SessionView {
    pub(super) fn stop_command(
        &mut self,
        id: TabId,
        entry: usize,
        found: Option<(u32, String)>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let Some((agent, command)) = self.model.running_command(id, entry) else {
            return Task::none();
        };
        let (known, told) = match found {
            Some((group, reason)) => (Some(group), model::stopped_by_check(&command, &reason)),
            None => (None, model::stopped_by_owner(&command)),
        };
        let fx = self.model.tell_agent(id, &told);
        let mut tasks: Vec<Task<Msg>> = fx.into_iter().map(|e| self.effect(e, ctx)).collect();
        tasks.push(ctx.pool.task(
            move || {
                use mono_agents::harness::watch;
                let group = match known {
                    Some(g) => g,
                    None => {
                        watch::find(agent, &command, &watch::all())
                            .ok_or("the command has ended already")?
                            .pgid
                    }
                };
                watch::stop(agent, group)
            },
            move |r| Msg::CommandStopped(id, r.unwrap_or_else(|| Err(JOB_LOST.into()))),
        ));
        Task::batch(tasks)
    }

    pub(super) fn check_command(&mut self, id: TabId, entry: usize, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(c) = self.model.command_check(id, entry) else {
            let fx = self
                .model
                .note(id, "Check: this session cannot be copied yet".to_owned());
            return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        };
        let path = self.env.path.clone().unwrap_or_default();
        let fx = self.model.note(id, model::CHECKING_NOTE.to_owned());
        let mut tasks: Vec<Task<Msg>> = fx.into_iter().map(|e| self.effect(e, ctx)).collect();
        tasks.push(ctx.pool.task(
            move || {
                use mono_agents::harness::{claude, watch};
                let runner = claude::one_shot(&path, &c.config_dir)
                    .ok_or("claude is not on PATH or the profile has no absolute directory")?;
                let (pgid, tree) = watch::look(c.pid, &c.command)?;
                let verdict = watch::ask(&watch::Check {
                    runner: &runner,
                    cwd: &c.cwd,
                    conversation: &c.conversation,
                    model: c.model.as_deref(),
                    command: &c.command,
                    tree: &tree,
                })?;
                Ok((pgid, verdict))
            },
            move |r| Msg::CommandChecked(id, entry, r.unwrap_or_else(|| Err(JOB_LOST.into()))),
        ));
        Task::batch(tasks)
    }

    pub(super) fn command_checked(
        &mut self,
        id: TabId,
        entry: usize,
        r: Result<(u32, mono_agents::harness::watch::Verdict), String>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let fx = match r {
            Err(why) => self.model.note(id, format!("Check failed: {why}")),
            Ok((_, v)) if !v.stuck => self
                .model
                .note(id, format!("Check: working — {}", v.reason)),
            Ok((pgid, v)) => {
                let fx = self.model.note(
                    id,
                    format!("Check: stuck — {} Stopping the command.", v.reason),
                );
                let mut tasks: Vec<Task<Msg>> =
                    fx.into_iter().map(|e| self.effect(e, ctx)).collect();
                tasks.push(self.stop_command(id, entry, Some((pgid, v.reason)), ctx));
                return Task::batch(tasks);
            }
        };
        Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
    }
}
