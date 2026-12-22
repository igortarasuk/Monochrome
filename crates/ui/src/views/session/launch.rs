use std::time::Instant;

use iced::Task;
use iced::widget::text_editor;
use mono_agents::harness::{Attachment, Profile, Replayed};
use mono_core::domain::SessionId;
use mono_core::settings::Checkout;

use super::agent::{self, AgentLink, AgentSpec, Opened, Started};
use super::composer::at_end;
use super::effects::end_task;
use super::model::{self, Effect, Header, TabId};
use super::{Ctx, Msg, SessionView, Shared, choice, same_profile};

const REMOVED_HOW: &str = "pick another on the Start card or restore it in Settings → Agents";

pub(super) fn fresh_title(fresh: bool, task: Option<&str>, branch: Option<&str>) -> Option<String> {
    if !fresh {
        return None;
    }
    task.map(ToOwned::to_owned)
        .or_else(|| branch.map(|b| crate::views::repo::start::title(Some(b))))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) model: Option<String>,
    pub(crate) profile: Option<Profile>,
    pub(crate) checkout: Checkout,
    pub(crate) mode: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) profiles: Vec<Profile>,
    pub(crate) bypass: bool,
}

impl Launch {
    pub(super) fn profile_name(&self) -> Option<&str> {
        self.profile.as_ref().map(|p| p.name.as_str())
    }

    pub(super) fn profile_of(&self, name: Option<&str>) -> Option<Profile> {
        let name = name?;
        self.profiles.iter().find(|p| p.name == name).cloned()
    }

    pub(super) fn set_profile(&mut self, name: Option<&str>) {
        self.profile = self.profile_of(name);
    }

    pub(crate) fn choice(&self) -> choice::Choice {
        choice::Choice {
            model: self.model.clone(),
            mode: self.mode.clone(),
            effort: self.effort.clone(),
        }
    }

    pub(super) fn set(&mut self, knob: choice::Knob, value: Option<String>) {
        match knob {
            choice::Knob::Model => self.model = value,
            choice::Knob::Mode => self.mode = value,
            choice::Knob::Effort => self.effort = value,
        }
    }
}

pub(crate) type Parked = (
    Option<crate::views::monos::start::MonoStart>,
    Option<Checkout>,
);

pub(crate) fn crowded_line(other: &str, place: &str) -> String {
    format!("main checkout has a live {other} session; started in worktree {place}")
}

impl SessionView {
    pub(crate) fn start_fresh(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        branch: Option<String>,
    ) -> Result<Task<Msg>, &'static str> {
        let before = self.model.active;
        let model = self.launch.model.clone();
        let fx = self.model.start_fresh(title, branch, model)?;
        if let model::Effect::StartAgent { id, .. } = &fx {
            self.set_composer(*id, text_editor::Content::new());
        }
        let started = self.effect(fx, ctx);
        let source = self.shown_after(before);
        Ok(Task::batch([started, source]))
    }

    pub(crate) fn open_stored(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        session: SessionId,
        replayed: Vec<Replayed>,
        origin: model::Origin,
    ) -> Task<Msg> {
        let before = self.model.active;
        let existed = self.model.tab_of(session).is_some();
        let fx = self.model.open_stored(title, session, replayed, origin);
        if let Some(id) = self.model.active {
            self.composer_mut(id);
            let own = self.model.agent(id).is_some_and(|a| a.knobs.picked);
            if !existed && !own {
                let ran = self.model.agent(id).and_then(|a| a.header.model.clone());
                let choice = choice::Choice {
                    model: ran.or_else(|| self.launch.model.clone()),
                    ..self.launch.choice()
                };
                self.model.set_choice(id, choice);
            }
        }
        let laid = Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        let source = self.shown_after(before);
        Task::batch([laid, source])
    }

    pub(crate) fn resolve(&mut self, ctx: &Ctx<'_>) -> Task<Msg> {
        let before = self.model.active;
        let fx = self.model.start_agent(self.harness.name(), true);
        if let model::Effect::StartAgent { id, .. } = &fx {
            self.set_composer(*id, text_editor::Content::new());
        }
        let started = self.effect(fx, ctx);
        let source = self.shown_after(before);
        Task::batch([started, source])
    }

    pub(crate) fn start_mono(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        mono: crate::views::monos::start::MonoStart,
    ) -> Task<Msg> {
        self.mono_next = Some(mono);
        let started = self.start_prompted(ctx, title, "");
        self.mono_next = None;
        started
    }

    pub(crate) fn start_handed(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        prompt: &str,
        checkout: Checkout,
    ) -> Task<Msg> {
        self.handed = Some(checkout);
        let started = self.start_prompted(ctx, title, prompt);
        self.handed = None;
        started
    }

    pub(super) fn start_prompted(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        prompt: &str,
    ) -> Task<Msg> {
        let before = self.model.active;
        let fx = self.model.start_titled(title, false);
        if let model::Effect::StartAgent { id, .. } = &fx {
            self.set_composer(*id, at_end(prompt));
        }
        let started = self.effect(fx, ctx);
        let source = self.shown_after(before);
        Task::batch([started, source])
    }

    pub(crate) fn park(&mut self, title: String, prompt: &str, how: Parked) -> Task<Msg> {
        let before = self.model.active;
        if let model::Effect::StartAgent { id, .. } = self.model.start_titled(title, false) {
            self.set_composer(id, at_end(prompt));
            self.parked = Some((id, how));
        }
        self.shown_after(before)
    }

    pub(crate) fn unpark(&mut self, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some((id, (mono, handed))) = self.parked.take() else {
            return Task::none();
        };
        if self.model.agent(id).is_none() {
            return Task::none();
        }
        self.mono_next = mono;
        self.handed = handed;
        let started = self.effect(model::Effect::StartAgent { id, resolve: false }, ctx);
        self.mono_next = None;
        self.handed = None;
        started
    }

    pub(crate) fn unpark_failed(&mut self, why: String) {
        if let Some((id, _)) = self.parked.take() {
            self.model.agent_failed(id, why);
        }
    }

    pub(super) fn agent_started(
        &mut self,
        id: TabId,
        launch: u64,
        r: Result<Shared<Started>, agent::Failed>,
        at: Instant,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let stale = self.model.superseded(id, launch);
        let opened = match r.map(|s| s.take()) {
            Ok(Some(Started::Opened(o))) => *o,
            Ok(Some(Started::Asked(p))) if stale => {
                return self.effect(Effect::Abandon(p), ctx);
            }
            Err(_) if stale => return Task::none(),
            Ok(Some(Started::Asked(p))) => {
                let fx = self.model.agent_asked(id, p);
                return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
            }
            Ok(None) => return Task::none(),
            Err(e) if e.cause == agent::Cause::WorktreeDeleted => {
                let fx = self.model.read_only(id);
                self.give_back(id);
                return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
            }
            Err(e) if e.cause == agent::Cause::Refused => {
                self.model.agent_refused(id, e.text);
                self.give_back(id);
                return Task::none();
            }
            Err(e) => {
                self.model.agent_failed(id, e.text);
                self.give_back(id);
                return Task::none();
            }
        };
        if let Some(s) = self.states.get_mut(&id) {
            s.unsent = None;
        }
        let Opened {
            session,
            recorder,
            task,
            workstream,
            opening,
            worktree,
            notices,
            notes,
            cwd,
        } = opened;
        let fresh = self.model.agent(id).is_some_and(|a| a.fresh);
        let own = worktree.as_ref().and_then(|w| w.branch.as_deref());
        if let Some(title) = fresh_title(fresh, task.as_deref(), own) {
            self.model.retitle(id, title);
        }
        if let Some(text) = opening
            && let Some(c) = self.states.get_mut(&id).and_then(|s| s.composer.as_mut())
            && c.text().trim().is_empty()
        {
            *c = text_editor::Content::with_text(&text);
        }
        let header = Header {
            task,
            workstream: workstream.or_else(|| own.map(str::to_owned)),
            started: Some(at),
            last: Some(at),
            ..Header::default()
        };
        let (link, rx) = AgentLink::new();
        let kept = recorder.clone();
        let ready = if stale {
            None
        } else {
            self.model.agent_ready(id, link, header, recorder)
        };
        let Some(run) = ready else {
            let (repo, gate) = (ctx.repo.clone(), ctx.gate.clone());
            let gone = move || {
                drop(session);
                if let (Some(r), Some(w)) = (repo, worktree) {
                    let _ = agent::retire(&r, gate.as_deref(), &w);
                }
            };
            return match kept {
                Some(r) => end_task(
                    ctx,
                    self.ties(ctx),
                    r,
                    None,
                    "closed before it started",
                    gone,
                ),
                None => Task::perform(ctx.pool.run(gone), |_| ()).discard(),
            };
        };
        let mut told = Vec::new();
        if let Some(other) = self.states.get_mut(&id).and_then(|s| s.crowded.take()) {
            let place = cwd
                .strip_prefix(ctx.root)
                .unwrap_or(&cwd)
                .display()
                .to_string();
            told.extend(self.model.warn(id, crowded_line(&other, &place)));
        }
        self.model.set_cwd(id, cwd);
        if let Some(w) = worktree {
            self.model.set_worktree(id, w);
        }
        told.extend(self.model.notices(id, notices));
        told.extend(self.model.cache_read(id));
        for text in notes {
            told.extend(self.model.note(id, text));
        }
        let told = Task::batch(told.into_iter().map(|e| self.effect(e, ctx)));
        self.model.set_pid(id, session.pid());
        let pool = ctx.pool.clone();
        let drive = Task::run(agent::drive(session, rx, pool), move |(seq, at, out)| {
            Msg::Agent(id, run, seq, at, out)
        });
        Task::batch([told, drive])
    }

    fn open_task(ctx: &Ctx<'_>, id: TabId, launch: u64, spec: AgentSpec) -> Task<Msg> {
        ctx.pool.task(
            move || (agent::open(spec).map(Shared::new), Instant::now()),
            move |r| {
                let (r, at) =
                    r.unwrap_or_else(|| (Err("the session job was lost".into()), Instant::now()));
                Msg::AgentStarted(id, launch, r, at)
            },
        )
    }

    pub(super) fn continue_agent(
        &mut self,
        ctx: &Ctx<'_>,
        id: TabId,
        text: String,
        images: Vec<Attachment>,
    ) -> Task<Msg> {
        let gone = self.model.agent(id).and_then(|a| {
            let name = a.origin.profile.as_deref();
            choice::is_removed(&self.launch.profiles, name).then(|| name.map(str::to_owned))
        });
        if let Some(name) = gone.flatten() {
            let why = format!(
                "profile {name} was removed; restore it in Settings → Agents or start a new session"
            );
            self.model.agent_failed(id, why);
            return Task::none();
        }
        let (Some(repo), Some(snapshot)) = (ctx.repo.clone(), ctx.snapshot.clone()) else {
            self.model
                .agent_failed(id, "the repository is not open yet".into());
            return Task::none();
        };
        let Some(a) = self.model.agent(id) else {
            return Task::none();
        };
        let Some(conversation) = a.origin.resume_id.clone() else {
            let why = "the harness never named this conversation".into();
            self.model.agent_failed(id, why);
            return Task::none();
        };
        let Ok(cwd) = a.origin.resume_cwd(ctx.root) else {
            let fx = self.model.read_only(id);
            return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        };
        let resume = agent::Continue {
            conversation,
            session: a.session,
            cwd,
            text,
            fork: a.origin.fork,
        };
        let profile = a.origin.launch_profile.clone();
        let choice = self.model.spawning(id);
        let spec = AgentSpec {
            harness: self.harness.clone(),
            repo,
            snapshot,
            resolve: false,
            send_opening: true,
            title: self
                .model
                .tab(id)
                .map(|t| t.title.clone())
                .unwrap_or_default(),
            model: choice.model,
            mode: choice.mode,
            effort: choice.effort,
            profile,
            store_dir: ctx.store_dir.clone(),
            path_env: self.env.path.clone().unwrap_or_default(),
            mcp_command: self.env.mcp_command.clone(),
            now: time::OffsetDateTime::now_utc(),
            checkout: Checkout::Current,
            from_default: false,
            gate: ctx.gate.clone(),
            ties: self.ties(ctx),
            main_busy: None,
            live: self.model.live_sessions(),
            resume: Some(resume),
            mono: None,
            images,
        };
        Self::open_task(ctx, id, self.model.launch_of(id), spec)
    }

    pub(super) fn start_effect(&mut self, ctx: &Ctx<'_>, id: TabId, resolve: bool) -> Task<Msg> {
        let launch = crate::views::monos::start::launch(&self.launch, self.mono_next.as_ref());
        self.model.set_choice(id, launch.choice());
        let name = launch.profile_name();
        let removed = choice::is_removed(&launch.profiles, name);
        if let Some(n) = name.filter(|_| removed) {
            let why = format!("profile {n} was removed; {REMOVED_HOW}");
            self.model.agent_failed(id, why);
            return Task::none();
        }
        let (Some(repo), Some(snapshot)) = (ctx.repo.clone(), ctx.snapshot.clone()) else {
            self.model
                .agent_failed(id, "the repository is not open yet".into());
            return Task::none();
        };
        if launch.profile.is_none() {
            let why = mono_agents::harness::profiles::NO_PROFILE.to_owned();
            self.model.agent_failed(id, why);
            return Task::none();
        }
        let tracked = snapshot.tracked();
        let handed = self.handed.take();
        let wanted = handed.unwrap_or(self.launch.checkout);
        let fresh = self.model.agent(id).is_some_and(|a| a.fresh);
        let title = self.model.tab(id).map(|t| t.title.clone());
        let profile = launch.profile.clone();
        self.model.set_profile(id, profile.clone());
        let mine = profile.as_ref().map_or("", |p| p.name.as_str());
        let crowded = (wanted == Checkout::Current && tracked && !resolve)
            .then(|| self.model.profile_in(ctx.root))
            .flatten()
            .filter(|p| !same_profile(Some(p), mine));
        if let Some(p) = &crowded {
            self.state(id).crowded = Some(p.clone());
        }
        let choice = self.model.spawning(id);
        let spec = AgentSpec {
            harness: self.harness.clone(),
            repo,
            snapshot,
            resolve,
            send_opening: !fresh,
            title: title.unwrap_or_default(),
            model: choice.model,
            mode: choice.mode,
            effort: choice.effort,
            profile,
            store_dir: ctx.store_dir.clone(),
            path_env: self.env.path.clone().unwrap_or_default(),
            mcp_command: self.env.mcp_command.clone(),
            now: time::OffsetDateTime::now_utc(),
            checkout: if crowded.is_some() {
                Checkout::Worktree
            } else if resolve || !tracked {
                Checkout::Current
            } else {
                wanted
            },
            from_default: handed == Some(Checkout::Worktree) && tracked && !resolve,
            gate: ctx.gate.clone(),
            ties: self.ties(ctx),
            main_busy: self.main_busy(ctx),
            live: self.model.live_sessions(),
            resume: None,
            images: Vec::new(),
            mono: self.mono_next.take(),
        };
        Self::open_task(ctx, id, self.model.launch_of(id), spec)
    }

    pub(super) fn main_busy(&self, ctx: &Ctx<'_>) -> Option<String> {
        if ctx.dirty_buffers {
            return Some("an editor has unsaved changes".to_owned());
        }
        self.model
            .runs_in(ctx.root)
            .then(|| "a session runs in the main checkout".to_owned())
    }

    pub(crate) fn fork_job(&self, id: TabId, ctx: &Ctx<'_>) -> Option<agent::ForkJob> {
        let repo = ctx.repo.clone()?;
        let a = self.model.agent(id)?;
        let cwd = a
            .origin
            .worktree
            .as_ref()
            .map(|w| w.path.clone())
            .or_else(|| a.origin.cwd.clone())
            .unwrap_or_else(|| ctx.root.to_owned());
        Some(agent::ForkJob {
            harness: self.harness.clone(),
            repo,
            store_dir: ctx.store_dir.clone()?,
            path_env: self.env.path.clone().unwrap_or_default(),
            gate: ctx.gate.clone(),
            session: a.session?,
            conversation: a.origin.resume_id.clone()?,
            cwd,
            model: a
                .origin
                .spawn_model
                .clone()
                .or_else(|| a.header.model.clone()),
            profile: a.origin.launch_profile.clone(),
        })
    }
}
