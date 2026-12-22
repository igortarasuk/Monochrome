use std::path::PathBuf;
use std::sync::Arc;

use mono_agents::harness::{Attachment, Profile, Recorder, Replayed, SessionEvent};
use mono_core::domain::SessionId;
use mono_core::layout::splits::Axis;

use super::agent::{AgentLink, Answer, OwnWorktree, Paused};
use super::choice::{Choice, Knob};
use super::transcript::{self, Entry};

use crate::kit::avatar::{self, Face};

mod about;
mod agent_tab;
mod approval;
mod asks;
mod command;
mod events;
mod header;
mod knobs;
mod origin;
mod page_layout;
mod shell;
mod wire;

pub(crate) use self::about::{WORDS_MAX, about_line, describe};
pub(crate) use self::agent_tab::AgentTab;
#[cfg(test)]
pub(crate) use self::approval::ARM;
pub(crate) use self::approval::{ApprovalCard, Detail, QuestionAsk, Tone};
pub(crate) use self::command::{
    CHECK_TIP, CHECKING_NOTE, STOP_TIP, stopped_by_check, stopped_by_owner,
};
pub(crate) use self::header::{Header, elapsed, visible};
pub(crate) use self::shell::ShellTab;

pub(crate) type TabId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    None,
    Terminal(TabId),
    Composer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scrolled {
    Lines(i32),
    To(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RunState {
    Starting,
    Running,
    Done(bool),
    Stopped,
    Failed(String),
    Refused(String),
}

const INTERRUPT_NOTE: &str = "Interrupt sent: the running step stops, the session stays open";

#[derive(Debug)]
pub(crate) enum Kind {
    Shell(ShellTab),
    Agent(Box<AgentTab>),
}

#[derive(Debug)]
pub(crate) struct Tab {
    pub(crate) id: TabId,
    pub(crate) title: String,
    pub(crate) kind: Kind,
    pub(crate) hidden: bool,
}

#[derive(Debug)]
pub(crate) struct LayoutJob {
    pub(crate) id: TabId,
    pub(crate) rev: u64,
    pub(crate) entries: Arc<Vec<Arc<Entry>>>,
    pub(crate) open: transcript::Open,
    pub(crate) cols: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    Next,
    TurnEnd,
    Archive,
}

pub(crate) const LEASE_LOST: &str = "lease lost";

pub(crate) fn refused_line(why: &str) -> String {
    format!("{why}; writes from here are refused")
}

pub(super) const GATE_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Debug)]
pub(crate) enum Effect {
    Cache {
        id: TabId,
        session: String,
    },
    Gateway {
        id: TabId,
        session: String,
        request_ids: Vec<String>,
        lookup: Lookup,
    },
    StartShell(TabId),
    StartAgent {
        id: TabId,
        resolve: bool,
    },
    Continue {
        id: TabId,
        text: String,
        images: Vec<Attachment>,
    },
    Layout(LayoutJob),
    Copy(String),
    Retire(OwnWorktree),
    Resume {
        id: TabId,
        paused: Box<Paused>,
        answer: Answer,
    },
    Abandon(Box<Paused>),
    Finish {
        recorder: Recorder,
        choice: Choice,
        model: Option<String>,
        outcome: &'static str,
    },
    Learn(Learn),
    UndoPass {
        id: TabId,
        entry: usize,
        pass: i64,
    },
    Decided {
        id: TabId,
        allowed: bool,
        delivered: bool,
        tool: String,
        summary: String,
        input: String,
    },
    Record {
        recorder: Recorder,
        picks: mono_agents::harness::Picks,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Learn {
    pub(super) tab: TabId,
    pub(super) session: SessionId,
    pub(super) conversation: String,
    pub(super) cwd: Option<PathBuf>,
    pub(super) model: Option<String>,
    pub(super) profile: Option<Profile>,
    pub(super) then_retire: Option<OwnWorktree>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Origin {
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) gone: Option<PathBuf>,
    pub(crate) profile: Option<Profile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Live {
    pub(crate) tab: TabId,
    pub(crate) session: Option<SessionId>,
    pub(crate) title: String,
    pub(crate) model: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) about: Option<String>,
    pub(crate) profile: Option<String>,
    pub(crate) state: RunState,
    pub(crate) working: bool,
    pub(crate) hidden: bool,
    pub(crate) question: bool,
    pub(crate) avatar: avatar::State,
    pub(crate) face: Face,
    pub(crate) knobs: Vec<(Knob, String)>,
}

const SECOND_OPINION: &str = "Second opinion";

pub(crate) const START_IN_FLIGHT: &str = "an agent is still starting; wait for it";

#[derive(Debug)]
pub(crate) struct SessionModel {
    project: String,
    shell: String,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: Option<TabId>,
    pub(crate) split: Option<(Axis, TabId)>,
    pub(crate) second: bool,
    pub(super) zoomed: bool,
    pub(crate) focus: Focus,
    next: TabId,
    asks: u64,
    pub(super) gate_notice: Option<String>,
    pub(crate) face: Face,
    pub(crate) initials: Option<String>,
}

pub(crate) fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|w| w.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

impl SessionModel {
    pub(super) fn new(project: &str, shell: &str) -> Self {
        Self {
            project: project.to_owned(),
            shell: shell.to_owned(),
            tabs: Vec::new(),
            active: None,
            split: None,
            second: false,
            zoomed: false,
            focus: Focus::None,
            next: 1,
            asks: 0,
            gate_notice: None,
            face: Face {
                animal: avatar::auto_pick(project),
                plate: None,
            },
            initials: None,
        }
    }

    pub(crate) fn rename(&mut self, project: &str) {
        project.clone_into(&mut self.project);
    }

    fn add(&mut self, title: String, kind: Kind) -> TabId {
        let id = self.next;
        self.next += 1;
        self.tabs.push(Tab {
            id,
            title,
            kind,
            hidden: false,
        });
        self.active = Some(id);
        self.second = false;
        id
    }

    pub(crate) fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn shell_mut(&mut self, id: TabId) -> Option<&mut ShellTab> {
        match &mut self.tab_mut(id)?.kind {
            Kind::Shell(s) => Some(s),
            Kind::Agent(_) => None,
        }
    }

    pub(crate) fn gauge(&self) -> Option<super::transcript::draw::Gauge> {
        let Kind::Agent(a) = &self.active_tab()?.kind else {
            return None;
        };
        super::transcript::draw::gauge(&a.header.requests, a.header.window).map(|g| {
            super::transcript::draw::Gauge {
                cost: a.header.cost,
                ..g
            }
        })
    }

    pub(crate) fn agent(&self, id: TabId) -> Option<&AgentTab> {
        match &self.tab(id)?.kind {
            Kind::Agent(a) => Some(a),
            Kind::Shell(_) => None,
        }
    }

    pub(super) fn set_profile(&mut self, id: TabId, profile: Option<Profile>) {
        if let Some(a) = self.agent_mut(id) {
            a.origin.profile = profile.as_ref().map(|p| p.name.clone());
            a.origin.launch_profile = profile;
        }
    }

    fn agent_mut(&mut self, id: TabId) -> Option<&mut AgentTab> {
        match &mut self.tab_mut(id)?.kind {
            Kind::Agent(a) => Some(a),
            Kind::Shell(_) => None,
        }
    }

    pub(super) fn active_tab(&self) -> Option<&Tab> {
        self.tab(self.active?)
    }

    pub(super) fn select(&mut self, id: TabId) {
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        t.hidden = false;
        match self.split {
            Some((_, other)) if other == id => self.second = true,
            _ if self.active == Some(id) => self.second = false,
            Some((axis, _)) if self.second => self.split = Some((axis, id)),
            _ => self.active = Some(id),
        }
        self.see(id);
    }

    fn drop_split(&mut self) -> Option<TabId> {
        self.second = false;
        self.split.take().map(|(_, other)| other)
    }

    fn see(&mut self, id: TabId) {
        if let Some(a) = self.agent_mut(id) {
            a.unseen = false;
        }
    }

    pub(super) fn close(&mut self, id: TabId) -> Vec<Effect> {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else {
            return Vec::new();
        };
        let working = matches!(
            &self.tabs[ix].kind,
            Kind::Agent(a) if a.wire.link.is_some()
                && matches!(a.state, RunState::Starting | RunState::Running)
        );
        let fx = if working {
            self.tabs[ix].hidden = true;
            Vec::new()
        } else {
            self.end_tab(id, ix)
        };
        if self.split.is_some_and(|(_, other)| other == id) {
            self.drop_split();
        }
        if self.active == Some(id) {
            let next = self.drop_split();
            self.active = next.or_else(|| self.neighbour(id, ix));
            if let Some(now) = self.active {
                self.see(now);
            }
        }
        if matches!(self.focus, Focus::Terminal(f) if f == id) {
            self.focus = Focus::None;
        }
        if self.tabs.iter().all(|t| t.hidden) {
            self.zoomed = false;
        }
        fx
    }

    fn neighbour(&self, id: TabId, ix: usize) -> Option<TabId> {
        let open = |t: &&Tab| !t.hidden && t.id != id;
        let after = self.tabs.iter().skip(ix).find(open);
        after
            .or_else(|| self.tabs.iter().take(ix).rev().find(open))
            .map(|t| t.id)
    }

    fn end_tab(&mut self, id: TabId, ix: usize) -> Vec<Effect> {
        let mut fx = self.stop(id);
        let mut tab = self.tabs.remove(ix);
        if let Kind::Agent(a) = &mut tab.kind
            && !a.origin.adopted
            && let Some(w) = a.origin.worktree.take()
        {
            match fx.iter_mut().find_map(|e| match e {
                Effect::Learn(l) => Some(l),
                _ => None,
            }) {
                Some(l) => l.then_retire = Some(w),
                None => fx.push(Effect::Retire(w)),
            }
        }
        if let Kind::Shell(s) = &tab.kind
            && let Some(h) = &s.handle
        {
            h.kill();
        }
        fx
    }

    pub(super) fn split(&mut self, axis: Axis) -> Vec<Effect> {
        let Some(active) = self.active else {
            return vec![self.new_shell()];
        };
        self.second = false;
        if let Some(other) = self
            .tabs
            .iter()
            .filter(|t| !t.hidden)
            .map(|t| t.id)
            .find(|t| *t != active)
        {
            self.split = Some((axis, other));
            self.see(other);
            return Vec::new();
        }
        let fx = self.new_shell();
        if let Some(new) = self.active {
            self.active = Some(active);
            self.split = Some((axis, new));
        }
        vec![fx]
    }

    pub(super) fn unsplit(&mut self) {
        self.drop_split();
    }

    pub(super) fn toggle_mouse(&mut self, id: TabId) {
        if let Some(s) = self.shell_mut(id) {
            s.mouse_off = !s.mouse_off;
        }
    }

    pub(super) fn zoom(&mut self) {
        self.zoomed = !self.zoomed && !self.tabs.is_empty();
    }

    pub(crate) fn set_focus(&mut self, focus: Focus) {
        if let Focus::Terminal(id) = focus {
            if self.split.is_some_and(|(_, other)| other == id) {
                self.second = true;
            } else if self.active == Some(id) {
                self.second = false;
            }
        }
        self.focus = focus;
    }

    pub(super) fn blur(&mut self, id: TabId) {
        if self.focus == Focus::Terminal(id) {
            self.focus = Focus::None;
        }
    }

    pub(crate) fn focused_shell(&self) -> Option<TabId> {
        let Focus::Terminal(id) = self.focus else {
            return None;
        };
        let drawn = matches!(&self.tab(id)?.kind, Kind::Shell(s) if s.frame.is_some());
        (drawn && self.shown(id)).then_some(id)
    }

    pub(crate) fn shown(&self, id: TabId) -> bool {
        self.active == Some(id) || self.split.is_some_and(|(_, o)| o == id)
    }

    pub(crate) fn start_agent(&mut self, harness: &str, resolve: bool) -> Effect {
        let title = format!("{} — {harness}", self.project);
        self.start_titled(title, resolve)
    }

    pub(super) fn start_titled(&mut self, title: String, resolve: bool) -> Effect {
        let id = self.add(title, Kind::Agent(Box::new(AgentTab::new(resolve))));
        self.focus = Focus::Composer;
        Effect::StartAgent { id, resolve }
    }

    pub(super) fn start_fresh(
        &mut self,
        title: String,
        branch: Option<String>,
        model: Option<String>,
    ) -> Result<Effect, &'static str> {
        if self.fresh_starting().is_some() {
            return Err(START_IN_FLIGHT);
        }
        let fx = self.start_titled(title, false);
        if let Some(a) = self.active.and_then(|id| self.agent_mut(id)) {
            a.fresh = true;
            a.origin.branch = branch;
            a.origin.spawn_model = model;
        }
        Ok(fx)
    }

    pub(crate) fn fresh_starting(&self) -> Option<TabId> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a) if a.fresh && a.state == RunState::Starting => Some(t.id),
            _ => None,
        })
    }

    pub(crate) fn retitle(&mut self, id: TabId, title: String) {
        if let Some(t) = self.tab_mut(id) {
            t.title = title;
        }
    }

    pub(crate) fn tab_of(&self, session: SessionId) -> Option<TabId> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a) if a.session == Some(session) => Some(t.id),
            _ => None,
        })
    }

    #[cfg(test)]
    pub(crate) fn age_asks(&mut self, id: TabId, by: std::time::Duration) {
        if let Some(c) = self.agent_mut(id).and_then(|a| a.asks.approval.front_mut()) {
            c.front_since = std::time::Instant::now().checked_sub(by);
        }
    }

    #[cfg(test)]
    pub(super) fn relink(
        &mut self,
        id: TabId,
    ) -> tokio::sync::mpsc::UnboundedReceiver<super::agent::Cmd> {
        let (link, rx) = AgentLink::new();
        if let Some(a) = self.agent_mut(id) {
            a.wire.link = Some(link);
        }
        rx
    }

    #[cfg(test)]
    pub(crate) fn set_session(&mut self, id: TabId, session: SessionId) {
        if let Some(a) = self.agent_mut(id) {
            a.session = Some(session);
        }
    }

    pub(crate) fn takes(&self, session: SessionId) -> Option<TabId> {
        let id = self.tab_of(session)?;
        let a = self.agent(id)?;
        let open = matches!(a.state, RunState::Running | RunState::Done(_));
        (open && a.wire.link.is_some()).then_some(id)
    }

    pub(crate) fn open_stored(
        &mut self,
        title: String,
        session: SessionId,
        replayed: Vec<Replayed>,
        origin: Origin,
    ) -> Vec<Effect> {
        if let Some(id) = self.tab_of(session) {
            self.select(id);
            return Vec::new();
        }
        let mut a = AgentTab::new(false);
        a.session = Some(session);
        a.origin.cwd = origin.cwd;
        a.origin.gone = origin.gone;
        let profile = origin.profile;
        a.origin.profile = profile.as_ref().map(|p| p.name.clone());
        a.origin.launch_profile = profile;
        let mut success = false;
        for r in replayed {
            match r {
                Replayed::Sent(text) => {
                    a.messaged = true;
                    a.note_sent(&text);
                    a.transcript.sent(text);
                }
                Replayed::Picks(p) => {
                    a.knobs.choice = Choice {
                        model: p.model,
                        mode: p.mode,
                        effort: p.effort,
                    };
                    a.knobs.picked = true;
                }
                Replayed::Event(e) => {
                    if let SessionEvent::Done { success: ok, .. } = &e {
                        success = *ok;
                    }
                    a.absorb(&e);
                    a.transcript.push(e);
                }
            }
        }
        if a.origin.gone.is_some() {
            a.transcript.note(super::agent::WORKTREE_DELETED.to_owned());
        }
        a.knobs.reported = Choice::default();
        a.knobs.first = Choice::default();
        a.state = RunState::Done(success && a.origin.gone.is_none());
        a.transcript.close_asks();
        let id = self.add(title, Kind::Agent(Box::new(a)));
        let mut fx = self.relayout(id);
        fx.extend(self.agent(id).and_then(|a| a.gateway(id, Lookup::Archive)));
        fx.extend(self.cache_read(id));
        fx
    }

    pub(super) fn second_opinion(
        &mut self,
        source: TabId,
    ) -> Result<(TabId, Vec<Effect>), &'static str> {
        let a = self.agent(source).ok_or("no such session")?;
        if a.origin.gone.is_some() {
            return Err(super::agent::WORKTREE_DELETED);
        }
        let resume_id = a
            .origin
            .resume_id
            .clone()
            .ok_or("the harness has not named this conversation yet")?;
        let mut b = AgentTab::new(false);
        b.origin.resume_id = Some(resume_id);
        b.origin.fork = true;
        b.origin.cwd.clone_from(&a.origin.cwd);
        b.origin.branch = a.origin.work_branch();
        b.origin.spawn_model = a
            .origin
            .spawn_model
            .clone()
            .or_else(|| a.header.model.clone());
        b.header.model.clone_from(&a.header.model);
        b.origin.profile.clone_from(&a.origin.profile);
        b.origin.launch_profile.clone_from(&a.origin.launch_profile);
        b.knobs.choice = a.knobs.choice.clone();
        b.knobs.picked = true;
        b.transcript = a.transcript.clone();
        b.sent_about.clone_from(&a.sent_about);
        b.commands.clone_from(&a.commands);
        b.messaged = true;
        b.state = RunState::Done(true);
        b.transcript.close_asks();
        let id = self.add(SECOND_OPINION.to_owned(), Kind::Agent(Box::new(b)));
        self.focus = Focus::Composer;
        Ok((id, self.relayout(id)))
    }

    pub(crate) fn live(&self) -> Vec<Live> {
        self.tabs
            .iter()
            .filter_map(|t| match &t.kind {
                Kind::Agent(a) => Some(Live {
                    tab: t.id,
                    session: a.session,
                    title: t.title.clone(),
                    model: a
                        .origin
                        .spawn_model
                        .clone()
                        .or_else(|| a.header.model.clone()),
                    branch: a.origin.work_branch(),
                    about: a.about(),
                    profile: a.origin.profile.clone(),
                    state: a.state.clone(),
                    working: matches!(a.state, RunState::Starting | RunState::Running),
                    hidden: t.hidden,
                    question: a.asks.question_pending(),
                    avatar: a.avatar_state(),
                    face: self.face,
                    knobs: a.knobs.knobs(),
                }),
                Kind::Shell(_) => None,
            })
            .collect()
    }

    pub(super) fn launch_of(&self, id: TabId) -> u64 {
        self.agent(id).map_or(0, |a| a.wire.launch)
    }

    pub(super) fn superseded(&self, id: TabId, launch: u64) -> bool {
        self.agent(id).is_some_and(|a| a.wire.launch != launch)
    }

    pub(super) fn agent_ready(
        &mut self,
        id: TabId,
        link: AgentLink,
        header: Header,
        recorder: Option<Recorder>,
    ) -> Option<u64> {
        let a = self.agent_mut(id)?;
        if a.state != RunState::Starting {
            return None;
        }
        let mut old = std::mem::take(&mut a.header);
        old.fold_run();
        a.header = Header {
            prior_cost: old.prior_cost,
            model: old.model,
            task: header.task.or(old.task),
            workstream: header.workstream.or(old.workstream),
            cost: None,
            context: old.context,
            window: old.window,
            limits: old.limits,
            limits_at: old.limits_at,
            stamp: old.stamp,
            started: old.started.or(header.started),
            last: header.last,
            changed: old.changed,
            requests: old.requests,
        };
        a.wire.link = Some(link);
        a.session = recorder.as_ref().map(Recorder::id).or(a.session);
        a.wire.recorder = recorder;
        a.state = RunState::Running;
        a.wire.run += 1;
        a.wire.seq = 0;
        let run = a.wire.run;
        a.catch_up();
        Some(run)
    }

    pub(super) fn set_choice(&mut self, id: TabId, choice: Choice) {
        if let Some(a) = self.agent_mut(id) {
            a.knobs.choice = choice;
        }
    }

    pub(super) fn spawning(&mut self, id: TabId) -> Choice {
        let Some(a) = self.agent_mut(id) else {
            return Choice::default();
        };
        a.knobs.asked = a.knobs.choice.clone();
        a.knobs.launched = a.knobs.choice.clone();
        a.knobs.first = Choice::default();
        a.knobs.choice.clone()
    }

    pub(super) fn choose(&mut self, id: TabId, knob: Knob, value: Option<String>) {
        if let Some(a) = self.agent_mut(id) {
            a.knobs.choice.set(knob, value);
            a.knobs.reported.set(knob, None);
            a.catch_up();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_gate_notice_for_test(&mut self, text: &str) {
        self.gate_notice = Some(text.to_owned());
    }

    pub(crate) fn title_of_session(&self, session: &str) -> Option<String> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a) if a.session.is_some_and(|s| s.0.to_string() == session) => {
                Some(t.title.clone())
            }
            _ => None,
        })
    }

    pub(super) fn lose(&mut self, session: &str, why: &str) -> Vec<Effect> {
        let found = self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a)
                if a.lost.is_none() && a.session.is_some_and(|s| s.0.to_string() == session) =>
            {
                Some(t.id)
            }
            _ => None,
        });
        let Some(id) = found else {
            return Vec::new();
        };
        if let Some(a) = self.agent_mut(id) {
            a.lost = Some(format!("read-only: {why}"));
            a.refused = Some(refused_line(why));
        }
        self.relayout(id)
    }

    pub(super) fn set_cache(&mut self, id: TabId, cache: Option<mono_agents::audit::CacheState>) {
        if let Some(a) = self.agent_mut(id) {
            a.cache = cache;
        }
    }

    pub(super) fn cache_read(&self, id: TabId) -> Option<Effect> {
        let session = self.agent(id)?.session?;
        Some(Effect::Cache {
            id,
            session: session.0.to_string(),
        })
    }

    pub(crate) fn active_cache(&self) -> Option<&mono_agents::audit::CacheState> {
        match &self.active_tab()?.kind {
            Kind::Agent(a) => a.cache.as_ref(),
            Kind::Shell(_) => None,
        }
    }

    pub(super) fn set_cwd(&mut self, id: TabId, cwd: PathBuf) {
        if let Some(a) = self.agent_mut(id) {
            a.origin.cwd = Some(cwd);
        }
    }

    pub(super) fn runs_in(&self, dir: &std::path::Path) -> bool {
        self.tabs.iter().any(|t| match &t.kind {
            Kind::Agent(a) => {
                matches!(a.state, RunState::Starting | RunState::Running)
                    && a.origin.cwd.as_deref() == Some(dir)
            }
            Kind::Shell(_) => false,
        })
    }

    pub(super) fn profile_in(&self, dir: &std::path::Path) -> Option<String> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a)
                if matches!(a.state, RunState::Starting | RunState::Running)
                    && a.origin.cwd.as_deref() == Some(dir) =>
            {
                a.origin.profile.clone()
            }
            _ => None,
        })
    }

    pub(crate) fn warn(&mut self, id: TabId, text: String) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        a.transcript.warn(text);
        self.relayout(id)
    }

    pub(super) fn live_sessions(&self) -> Vec<SessionId> {
        self.tabs
            .iter()
            .filter_map(|t| match &t.kind {
                Kind::Agent(a) if matches!(a.state, RunState::Starting | RunState::Running) => {
                    a.session
                }
                _ => None,
            })
            .collect()
    }

    pub(crate) fn set_changed(&mut self, id: TabId, n: Option<usize>) {
        if let Some(a) = self.agent_mut(id) {
            a.header.changed = n;
        }
    }

    pub(crate) fn tab_owning(&self, session: SessionId) -> Option<TabId> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a)
                if a.origin
                    .worktree
                    .as_ref()
                    .is_some_and(|w| w.session == session) =>
            {
                Some(t.id)
            }
            _ => None,
        })
    }

    pub(crate) fn set_worktree(&mut self, id: TabId, w: OwnWorktree) {
        if let Some(a) = self.agent_mut(id) {
            a.origin.worktree = Some(w);
        }
    }

    pub(crate) fn adopt_worktree(&mut self, id: TabId, w: OwnWorktree) {
        if let Some(a) = self.agent_mut(id).filter(|a| a.origin.worktree.is_none()) {
            a.origin.worktree = Some(w);
            a.origin.adopted = true;
        }
    }

    pub(super) fn agent_asked(&mut self, id: TabId, paused: Box<Paused>) -> Vec<Effect> {
        self.asks += 1;
        let seq = self.asks;
        match self.agent_mut(id) {
            Some(a) if a.state == RunState::Starting => {
                a.session = paused.session();
                a.asks.waiting = Some((seq, paused));
                Vec::new()
            }
            _ => vec![Effect::Abandon(paused)],
        }
    }

    pub(super) fn answer(&mut self, id: TabId, seq: u64, answer: Answer) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        match a.asks.waiting.take() {
            Some((s, paused)) if s == seq => vec![Effect::Resume { id, paused, answer }],
            other => {
                a.asks.waiting = other;
                Vec::new()
            }
        }
    }

    pub(super) fn notices(&mut self, id: TabId, notices: Vec<String>) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        if notices.is_empty() {
            return Vec::new();
        }
        for message in notices {
            a.transcript.push(SessionEvent::Warning { message });
        }
        self.relayout(id)
    }

    pub(crate) fn learned(
        &mut self,
        id: TabId,
        pass: Option<crate::views::memory::model::PassRow>,
    ) -> Vec<Effect> {
        let (Some(a), Some(pass)) = (self.agent_mut(id), pass) else {
            return Vec::new();
        };
        a.transcript.pass(pass);
        self.relayout(id)
    }

    pub(super) fn undo_pass(&mut self, id: TabId, entry: usize) -> Vec<Effect> {
        let Some(pass) = self.agent(id).and_then(|a| a.transcript.pass_id(entry)) else {
            return Vec::new();
        };
        vec![Effect::UndoPass { id, entry, pass }]
    }

    pub(super) fn pass_undone(
        &mut self,
        id: TabId,
        entry: usize,
        r: Result<String, String>,
    ) -> Vec<Effect> {
        match r {
            Ok(_) => {
                let Some(a) = self.agent_mut(id) else {
                    return Vec::new();
                };
                a.transcript.pass_undone(entry);
                self.relayout(id)
            }
            Err(e) => self.note(id, format!("memory pass not undone: {e}")),
        }
    }

    pub(super) fn note(&mut self, id: TabId, text: String) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        a.transcript.note(text);
        self.relayout(id)
    }

    pub(super) fn branch_outcome(
        &mut self,
        id: TabId,
        r: &Result<mono_agents::session_branch::Outcome, String>,
    ) -> (Option<String>, Vec<Effect>) {
        use mono_agents::session_branch::{DIRTY_WARNING, Outcome, told};
        let Some(a) = self.agent_mut(id) else {
            return (None, Vec::new());
        };
        let (lead, note) = match r {
            Ok(Outcome::Keep) => return (None, Vec::new()),
            Ok(Outcome::Switched(b)) => {
                let was = a.origin.work_branch().unwrap_or_default();
                a.origin.branch = Some(b.clone());
                if let Some(w) = a.origin.worktree.as_mut() {
                    w.branch = Some(b.clone());
                }
                (Some(told(b)), format!("{was} is merged: now on {b}"))
            }
            Ok(Outcome::Dirty) => (None, DIRTY_WARNING.to_owned()),
            Err(why) => (None, format!("branch check failed: {why}")),
        };
        (lead, self.note(id, note))
    }

    pub(super) fn read_only(&mut self, id: TabId) -> Vec<Effect> {
        if let Some(a) = self.agent_mut(id)
            && a.state == RunState::Starting
        {
            a.state = RunState::Done(false);
        }
        self.note(id, super::agent::WORKTREE_DELETED.to_owned())
    }

    pub(super) fn agent_failed(&mut self, id: TabId, error: String) {
        if let Some(a) = self.agent_mut(id)
            && a.state == RunState::Starting
        {
            a.state = RunState::Failed(error);
        }
    }

    pub(super) fn agent_refused(&mut self, id: TabId, why: String) {
        if let Some(a) = self.agent_mut(id)
            && a.state == RunState::Starting
        {
            a.state = RunState::Refused(why);
        }
    }

    pub(crate) fn send(
        &mut self,
        id: TabId,
        text: &str,
        images: Vec<Attachment>,
    ) -> Option<Vec<Effect>> {
        self.send_led(id, None, text, images)
    }

    pub(super) fn send_led(
        &mut self,
        id: TabId,
        lead: Option<&str>,
        text: &str,
        images: Vec<Attachment>,
    ) -> Option<Vec<Effect>> {
        let text = text.trim();
        let wire = lead.map_or_else(|| text.to_owned(), |l| format!("{l}\n\n{text}"));
        let a = self.agent_mut(id)?;
        if (text.is_empty() && images.is_empty()) || !a.sendable() {
            return None;
        }
        let resume = a.resumable();
        match &a.wire.link {
            Some(link) if !resume => {
                link.send(wire.clone(), images.clone());
                a.state = RunState::Running;
            }
            _ => {
                a.state = RunState::Starting;
                a.wire.launch += 1;
            }
        }
        let marks: Vec<String> = images.iter().map(Attachment::mark).collect();
        let shown = if marks.is_empty() {
            text.to_owned()
        } else {
            format!("{}\n{text}", marks.join("\n"))
        };
        a.messaged = true;
        a.learn_due = true;
        let task = a.header.task.is_some();
        let about = a.note_sent(&shown).filter(|_| !task);
        if let Some(l) = lead {
            a.transcript.note(format!("Monochrome to the agent: {l}"));
        }
        a.transcript.sent_queued(shown);
        if let Some(t) = about {
            self.retitle(id, t);
        }
        let mut fx = self.relayout(id);
        if resume {
            fx.push(Effect::Continue {
                id,
                text: wire,
                images,
            });
        }
        Some(fx)
    }

    pub(super) fn set_pid(&mut self, id: TabId, pid: Option<u32>) {
        if let Some(a) = self.agent_mut(id) {
            a.wire.pid = pid;
        }
    }

    pub(super) fn push_queued(&mut self, id: TabId) -> Option<Vec<Effect>> {
        let a = self.agent(id)?;
        (a.state == RunState::Running && a.transcript.has_queued()).then(|| self.interrupt(id))
    }

    pub(super) fn interrupt(&mut self, id: TabId) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let Some(link) = a
            .wire
            .link
            .as_ref()
            .filter(|_| a.state == RunState::Running)
        else {
            return Vec::new();
        };
        link.interrupt();
        let (_, mut fx) = a.drop_asks(id);
        a.transcript.note(INTERRUPT_NOTE.to_owned());
        fx.extend(self.relayout(id));
        fx
    }

    pub(super) fn stop(&mut self, id: TabId) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        if let Some(link) = a.wire.link.take() {
            link.kill();
        }
        a.transcript.unqueue();
        if matches!(a.state, RunState::Running | RunState::Starting) {
            a.state = RunState::Stopped;
        }
        let (had, mut lost) = a.drop_asks(id);
        let waiting = a.asks.waiting.take();
        let mut fx = self.finish(id);
        fx.append(&mut lost);
        if had {
            fx.extend(self.relayout(id));
        }
        fx.extend(waiting.map(|(_, p)| Effect::Abandon(p)));
        fx
    }

    pub(crate) fn resolve_live(&self) -> Option<TabId> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a)
                if a.origin.resolve
                    && matches!(a.state, RunState::Starting | RunState::Running) =>
            {
                Some(t.id)
            }
            _ => None,
        })
    }

    pub(crate) fn resolving(&self) -> bool {
        self.active
            .and_then(|id| self.agent(id))
            .is_some_and(|a| a.origin.resolve)
    }
}

#[cfg(test)]
mod question_tests;

#[cfg(test)]
mod tests;
