use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use mono_agents::harness::{Profile, Recorder, SessionEvent};
use mono_core::domain::SessionId;

use super::approval::decided;
use super::{
    ApprovalCard, Effect, Header, LEASE_LOST, Lookup, QuestionAsk, RunState, TabId, WORDS_MAX,
    about_line,
};

use crate::kit::activity::Mark;
use crate::kit::avatar;
use crate::views::session::agent::{AgentLink, OwnWorktree, Paused};
use crate::views::session::choice::{Choice, Knob};
use crate::views::session::transcript::{self, Laid, Transcript};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ModeBefore(pub(super) Option<String>);

#[derive(Debug)]
pub(crate) struct AgentTab {
    pub(super) unseen: bool,
    pub(crate) header: Header,
    pub(crate) transcript: Transcript,
    pub(crate) laid: Arc<Laid>,
    pub(super) laid_rev: u64,
    pub(super) rev: u64,
    pub(super) laying: Option<u64>,
    pub(crate) cols: usize,
    pub(super) link: Option<AgentLink>,
    pub(crate) state: RunState,
    pub(super) seq: u64,
    pub(crate) approval: std::collections::VecDeque<ApprovalCard>,
    pub(crate) resolve: bool,
    pub(crate) fresh: bool,
    pub(crate) branch: Option<String>,
    pub(crate) spawn_model: Option<String>,
    pub(crate) profile: Option<String>,
    pub(crate) launch_profile: Option<Profile>,
    pub(crate) resume_id: Option<String>,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) gone: Option<PathBuf>,
    pub(super) pid: Option<u32>,
    pub(crate) commands: Vec<String>,
    pub(super) run: u64,
    /// Counts the times this tab began starting; a start result carries the
    /// value it was launched under so a stale one is recognised on arrival.
    pub(super) launch: u64,
    pub(crate) choice: Choice,
    pub(crate) picked: bool,
    pub(super) asked: Choice,
    pub(super) launched: Choice,
    pub(super) first: Choice,
    pub(crate) reported: Choice,
    pub(super) messaged: bool,
    pub(super) learn_due: bool,
    pub(crate) session: Option<SessionId>,
    pub(super) recorder: Option<Recorder>,
    pub(crate) worktree: Option<OwnWorktree>,
    pub(super) adopted: bool,
    pub(super) sent_about: Option<String>,
    pub(crate) waiting: Option<(u64, Box<Paused>)>,
    pub(super) answering: std::collections::VecDeque<(ApprovalCard, bool)>,
    pub(super) mode_before: Option<ModeBefore>,
    pub(crate) fork: bool,
    pub(crate) questions: std::collections::HashMap<String, QuestionAsk>,
    pub(crate) picks: Vec<String>,
    pub(crate) typed: String,
    pub(crate) cache: Option<mono_agents::audit::CacheState>,
    pub(crate) lost: Option<String>,
    pub(crate) refused: Option<String>,
}

impl AgentTab {
    pub(super) fn new(resolve: bool) -> Self {
        Self {
            unseen: false,
            header: Header::default(),
            transcript: Transcript::default(),
            laid: Arc::default(),
            laid_rev: 0,
            rev: 0,
            laying: None,
            cols: transcript::DEFAULT_COLS,
            link: None,
            state: RunState::Starting,
            launch: 0,
            seq: 0,
            approval: std::collections::VecDeque::new(),
            questions: std::collections::HashMap::new(),
            picks: Vec::new(),
            typed: String::new(),
            cache: None,
            lost: None,
            refused: None,
            resolve,
            fresh: false,
            branch: None,
            spawn_model: None,
            profile: None,
            launch_profile: None,
            resume_id: None,
            cwd: None,
            gone: None,
            pid: None,
            commands: Vec::new(),
            run: 0,
            choice: Choice::default(),
            picked: false,
            asked: Choice::default(),
            launched: Choice::default(),
            first: Choice::default(),
            reported: Choice::default(),
            messaged: false,
            learn_due: false,
            session: None,
            recorder: None,
            worktree: None,
            adopted: false,
            sent_about: None,
            waiting: None,
            answering: std::collections::VecDeque::new(),
            mode_before: None,
            fork: false,
        }
    }

    pub(crate) fn work_branch(&self) -> Option<String> {
        match &self.worktree {
            Some(w) => w.branch.clone().or_else(|| Some("detached".into())),
            None => self.branch.clone(),
        }
    }

    pub(crate) fn about(&self) -> Option<String> {
        let task = self.header.task.as_deref().and_then(about_line);
        task.or_else(|| self.sent_about.clone())
    }

    pub(crate) fn avatar_state(&self) -> avatar::State {
        use avatar::State;
        match &self.state {
            RunState::Running if self.question_pending() => State::Question,
            RunState::Running if self.asking() => State::Waiting,
            RunState::Starting | RunState::Running => State::Working,
            RunState::Done(true) if self.unseen => State::Done,
            RunState::Done(true) => State::Idle,
            RunState::Done(false) | RunState::Refused(_) => State::Ended,
            RunState::Stopped => State::Stopped,
            RunState::Failed(_) => State::Failed,
        }
    }

    pub(super) fn gateway(&self, id: TabId, lookup: Lookup) -> Option<Effect> {
        let session = self.session?;
        let mut request_ids = self.transcript.pending_gates();
        if lookup == Lookup::Next {
            request_ids.pop();
        }
        (!request_ids.is_empty()).then(|| Effect::Gateway {
            id,
            session: session.0.to_string(),
            request_ids,
            lookup,
        })
    }

    pub(crate) fn activity(&self) -> (Mark, String) {
        if self.lost.is_some() {
            return (Mark::Failed, LEASE_LOST.to_owned());
        }
        let (mark, words) = match &self.state {
            RunState::Starting => (Mark::Thinking, "starting…"),
            RunState::Running if self.question_pending() => (Mark::Question, "Question"),
            RunState::Running if self.asking() => (Mark::Waiting, "waiting for you"),
            RunState::Running => match self.transcript.running() {
                Some((name, what)) => {
                    let words = format!("{name} {what}");
                    return (
                        Mark::Tool,
                        crate::tabs::elide_middle(words.trim(), WORDS_MAX),
                    );
                }
                None => (Mark::Thinking, "working…"),
            },
            RunState::Done(true) => (Mark::Done, "done"),
            RunState::Failed(_) => (Mark::Failed, "failed"),
            RunState::Refused(_) => (Mark::Idle, "refused"),
            RunState::Done(false) => (Mark::Idle, "ended"),
            RunState::Stopped => (Mark::Idle, "stopped"),
        };
        (mark, words.to_owned())
    }

    pub(super) fn note_sent(&mut self, text: &str) -> Option<String> {
        if self.sent_about.is_some() {
            return None;
        }
        self.sent_about = about_line(text);
        self.sent_about.clone()
    }

    pub(crate) fn sendable(&self) -> bool {
        if self.lost.is_some() {
            return false;
        }
        let live =
            self.link.is_some() && matches!(self.state, RunState::Running | RunState::Done(_));
        (live && !self.asking()) || self.resumable()
    }

    pub(crate) fn question_pending(&self) -> bool {
        self.approval
            .front()
            .is_some_and(|c| self.questions.contains_key(&c.request_id))
    }

    pub(crate) fn asking(&self) -> bool {
        !self.approval.is_empty() || !self.answering.is_empty()
    }

    pub(super) fn drop_asks(&mut self, id: TabId) -> (bool, Vec<Effect>) {
        let had = self.asking();
        let front = self.approval.front().map(|c| c.request_id.clone());
        self.approval.retain(|c| match &c.gate {
            Some(g) if !g.own => true,
            Some(g) => {
                g.end_run();
                false
            }
            None => false,
        });
        if let Some(c) = self.approval.front_mut()
            && Some(&c.request_id) != front.as_ref()
        {
            c.front_since = Some(Instant::now());
        }
        self.transcript.close_asks();
        self.questions.clear();
        let lost = self.answering.drain(..);
        let fx = lost.map(|(c, allowed)| decided(id, c, allowed, false));
        (had, fx.collect())
    }

    pub(crate) fn resumable(&self) -> bool {
        let ended = matches!(
            self.state,
            RunState::Done(_) | RunState::Stopped | RunState::Failed(_) | RunState::Refused(_)
        );
        ended
            && self.link.is_none()
            && self.waiting.is_none()
            && self.resume_id.is_some()
            && self.gone.is_none()
    }

    pub(crate) fn resume_cwd(&self, root: &std::path::Path) -> Result<PathBuf, &'static str> {
        if self.gone.is_some() {
            return Err(crate::views::session::agent::WORKTREE_DELETED);
        }
        Ok(self.cwd.clone().unwrap_or_else(|| root.to_owned()))
    }

    pub(super) fn live(&self) -> bool {
        self.link.is_some() && matches!(self.state, RunState::Running | RunState::Done(_))
    }

    pub(super) fn catch_up(&mut self) {
        let Some(link) = self.link.as_ref().filter(|_| self.live()) else {
            return;
        };
        for c in self.choice.changes(&self.asked) {
            link.control(c.clone());
            if matches!(c, mono_agents::harness::Change::Mode(_)) {
                self.mode_before = Some(ModeBefore(self.asked.mode.clone()));
            }
            self.asked.apply(&c);
        }
    }

    pub(super) fn absorb(&mut self, e: &SessionEvent) {
        if let SessionEvent::Started {
            model,
            mode,
            session,
            commands,
        } = e
        {
            for (k, v) in [(Knob::Model, model), (Knob::Mode, mode)] {
                if self.first.get(k).is_none() && !v.is_empty() {
                    self.first.set(k, Some(v.clone()));
                }
                let launch = self
                    .first
                    .get(k)
                    .map(|f| crate::views::session::choice::canon(k, f));
                let picked = self.choice.get(k) != self.launched.get(k);
                let repeat = picked && launch == Some(crate::views::session::choice::canon(k, v));
                let kept = !v.is_empty() && !repeat;
                self.reported.set(k, kept.then(|| v.clone()));
            }
            if mono_agents::harness::is_conversation_id(session) {
                self.resume_id = Some(session.clone());
                self.fork = false;
            }
            if !commands.is_empty() {
                self.commands.clone_from(commands);
            }
        }
        self.header.absorb(e);
    }

    pub(crate) fn unasked(&self, k: Knob) -> bool {
        self.asked.get(k).is_none() && self.choice.get(k).is_none()
    }

    pub(crate) fn run_no(&self) -> u64 {
        self.run
    }

    pub(crate) fn knobs(&self) -> Vec<(Knob, String)> {
        [Knob::Model, Knob::Effort, Knob::Mode]
            .into_iter()
            .filter_map(|k| {
                let shown = crate::views::session::choice::shown(
                    k,
                    &self.choice,
                    &self.reported,
                    &self.choice,
                );
                shown.value.map(|v| (k, v))
            })
            .collect()
    }

    pub(crate) fn model_name(&self) -> Option<&str> {
        self.header.model.as_deref().or(self.spawn_model.as_deref())
    }
}
