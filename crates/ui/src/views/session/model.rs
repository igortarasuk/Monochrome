use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use mono_agents::approver::{Asked, Pending};
use mono_agents::harness::{
    Attachment, Permission, PermissionAsk, Profile, Question, Recorder, Replayed, SessionEvent,
    Usage,
};
use mono_agents::limits::Limits;
use mono_core::domain::SessionId;
use mono_core::layout::splits::Axis;

use super::agent::{AgentLink, Answer, Out, OwnWorktree, Paused};
use super::choice::{Choice, Knob};
use super::gate::{self, GateAsk};
use super::grid::{Cells, GridSnap};
use super::term::TermHandle;
use super::transcript::{self, Entry, Gate, Laid, Transcript};
use crate::kit::activity::Mark;
use crate::kit::avatar::{self, Face};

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

#[derive(Debug, Default)]
pub(crate) struct ShellTab {
    pub(crate) frame: Option<Arc<GridSnap>>,
    pub(crate) handle: Option<Arc<TermHandle>>,
    pub(crate) error: Option<String>,
    pub(crate) size: Option<Cells>,
    pub(crate) mouse_off: bool,
}

impl ShellTab {
    pub(crate) fn wants_mouse(&self) -> bool {
        self.frame.as_ref().is_some_and(|f| f.mouse.is_some())
    }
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

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Header {
    pub(crate) task: Option<String>,
    pub(crate) workstream: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) cost: Option<f64>,
    pub(crate) prior_cost: f64,
    pub(crate) context: Option<u64>,
    pub(crate) window: Option<u64>,
    pub(crate) limits: Option<Limits>,
    pub(crate) limits_at: Option<i64>,
    pub(crate) stamp: Option<i64>,
    pub(crate) started: Option<Instant>,
    pub(crate) last: Option<Instant>,
    pub(crate) changed: Option<usize>,
    pub(crate) requests: Vec<Usage>,
}

impl Header {
    pub(crate) fn fold_run(&mut self) {
        self.prior_cost += self.cost.take().unwrap_or(0.0);
    }

    pub(crate) fn session_cost(&self) -> Option<f64> {
        (self.prior_cost > 0.0).then(|| self.prior_cost + self.cost.unwrap_or(0.0))
    }

    fn request(&mut self, u: &Usage) {
        match self
            .requests
            .iter_mut()
            .find(|r| r.message_id == u.message_id)
        {
            Some(r) => r.output = u.output.or(r.output),
            None => self.requests.push(u.clone()),
        }
    }

    pub(crate) fn absorb(&mut self, e: &SessionEvent) {
        match e {
            SessionEvent::Started { model, .. } => {
                self.model = Some(model.clone());
                self.fold_run();
            }
            SessionEvent::Cost { usd } => self.cost = Some(*usd),
            SessionEvent::Context { used, window } => {
                self.context = used.or(self.context);
                self.window = window.or(self.window);
            }
            SessionEvent::Limits(l) => {
                self.limits = Some(l.clone());
                self.limits_at = self.stamp.map(|ms| ms.div_euclid(1000));
            }
            SessionEvent::Usage(u) => {
                self.stamp = u.at.or(self.stamp);
                self.request(u);
            }
            _ => {}
        }
    }
}

const BIDI: [char; 12] = [
    '\u{061c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
];

pub(crate) fn visible(text: &str) -> String {
    text.chars().fold(String::new(), |mut out, c| {
        if c.is_control() || BIDI.contains(&c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
        out
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommandCheck {
    pub(crate) pid: u32,
    pub(crate) command: String,
    pub(crate) cwd: PathBuf,
    pub(crate) conversation: String,
    pub(crate) model: Option<String>,
    pub(crate) config_dir: PathBuf,
}

pub(crate) const CHECK_TIP: &str = "Check: a copy of this conversation judges whether the command works or hangs; it stops a hung one";
pub(crate) const STOP_TIP: &str = "Stop this command only; the agent goes on and is told why";
pub(crate) const CHECKING_NOTE: &str =
    "Check: a copy of this conversation is looking at the command";

pub(crate) fn stopped_by_owner(command: &str) -> String {
    format!(
        "the engineer stopped your command `{}` because it looked hung. Do not run it again as is; find out why it hung first.",
        first_line(command)
    )
}

pub(crate) fn stopped_by_check(command: &str, reason: &str) -> String {
    format!(
        "a check by a copy of this conversation found your command `{}` stuck: {reason} Monochrome stopped it. Find out why before running it again.",
        first_line(command)
    )
}

fn first_line(command: &str) -> &str {
    command.lines().next().unwrap_or_default().trim()
}

pub(crate) const INTERRUPT_NOTE: &str =
    "Interrupt sent: the running step stops, the session stays open";
pub(crate) const CARD_LINES: usize = 12;
pub(crate) const CARD_CHARS: usize = 2000;
pub(crate) const SUGGEST_CHARS: usize = 200;
pub(crate) const ARM: std::time::Duration = std::time::Duration::from_millis(600);

pub(crate) const DENY_MESSAGE: &str = mono_agents::harness::claude::DENIED;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Muted,
    Alert,
}

impl Tone {
    pub(crate) fn colour(self) -> u32 {
        match self {
            Self::Muted => crate::theme::TEXT_MUTED,
            Self::Alert => crate::theme::REMOVED,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Detail {
    pub(crate) text: String,
    pub(crate) tone: Tone,
}

impl Detail {
    pub(crate) fn muted(text: String) -> Self {
        Self {
            text,
            tone: Tone::Muted,
        }
    }
}

fn suggestion_details(suggestions: &serde_json::Value) -> Vec<Detail> {
    let list = suggestions.as_array().map_or(&[][..], Vec::as_slice);
    list.iter()
        .filter_map(suggestion_text)
        .map(Detail::muted)
        .collect()
}

fn suggestion_text(s: &serde_json::Value) -> Option<String> {
    let strings = |key: &str, each: fn(&serde_json::Value) -> Option<String>| {
        let all: Vec<String> = s[key].as_array()?.iter().filter_map(each).collect();
        (!all.is_empty()).then(|| all.join(", "))
    };
    let said = match s["type"].as_str()? {
        "addRules" => {
            let behavior = s["behavior"].as_str()?;
            if !["allow", "deny", "ask"].contains(&behavior) {
                return None;
            }
            format!("{behavior} {}", strings("rules", rule_text)?)
        }
        "addDirectories" => format!(
            "add directory {}",
            strings("directories", |d| d.as_str().map(visible))?
        ),
        "setMode" => format!("mode {}", visible(s["mode"].as_str()?)),
        _ => return None,
    };
    let line = format!("suggests: {said}");
    Some(match line.char_indices().nth(SUGGEST_CHARS) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    })
}

fn rule_text(r: &serde_json::Value) -> Option<String> {
    let tool = visible(r["toolName"].as_str()?);
    Some(match r["ruleContent"].as_str() {
        Some(content) => format!("{tool}({})", visible(content)),
        None => tool,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ApprovalCard {
    pub(crate) run: u64,
    pub(crate) request_id: String,
    pub(crate) tool: String,
    pub(crate) tool_name: String,
    pub(crate) summary: String,
    pub(crate) input: String,
    pub(crate) cut: bool,
    pub(crate) description: String,
    pub(crate) front_since: Option<Instant>,
    pub(crate) details: Vec<Detail>,
    pub(crate) gate: Option<GateAsk>,
    pub(crate) question: bool,
}

impl ApprovalCard {
    pub(crate) fn of(run: u64, a: &PermissionAsk) -> Self {
        let (input, cut) = card_input(&a.input);
        Self {
            run,
            request_id: a.request_id.clone(),
            tool: a.display_name.clone(),
            tool_name: a.tool_name.clone(),
            question: a.is_question() && !a.questions().is_empty(),
            summary: transcript::summary(&a.input),
            input,
            cut,
            description: a.description.clone(),
            front_since: None,
            details: suggestion_details(&a.suggestions),
            gate: None,
        }
    }

    pub(crate) fn title(&self) -> String {
        if self.gate.is_some() {
            self.tool.clone()
        } else if self.tool_name.is_empty() || self.tool_name == self.tool {
            format!("{} asks for permission", self.tool)
        } else {
            format!("{} ({}) asks for permission", self.tool, self.tool_name)
        }
    }

    fn armed(&self, now: Instant) -> bool {
        self.front_since
            .is_some_and(|t| now.saturating_duration_since(t) >= ARM)
    }
}

const FIRST_KEYS: [&str; 4] = ["file_path", "path", "url", "pattern"];

fn card_input(input: &serde_json::Value) -> (String, bool) {
    let command = input.get("command").and_then(|c| c.as_str());
    let mut whole: Vec<String> = command.map(str::to_owned).into_iter().collect();
    if let Some(map) = input.as_object() {
        let first = |k: &&String| !FIRST_KEYS.contains(&k.as_str());
        let mut keys: Vec<&String> = map.keys().collect();
        keys.sort_by_key(first);
        for k in keys {
            let v = &map[k];
            if k == "description" || (k == "command" && command.is_some()) {
                continue;
            }
            let shown = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            whole.push(format!("{k}: {shown}"));
        }
    } else if command.is_none() {
        whole.push(input.to_string());
    }
    let whole = whole.join("\n");
    let lines: Vec<&str> = whole.lines().collect();
    let mut out = lines[..lines.len().min(CARD_LINES)].join("\n");
    let mut cut = false;
    if let Some((at, _)) = out.char_indices().nth(CARD_CHARS) {
        let more = out[at..].chars().count();
        out.truncate(at);
        let _ = write!(out, "… {more} more characters");
        cut = true;
    }
    if lines.len() > CARD_LINES {
        let more = lines.len() - CARD_LINES;
        let _ = write!(out, "\n… {more} more lines");
        cut = true;
    }
    (out, cut)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ModeBefore(Option<String>);

#[derive(Debug)]
pub(crate) struct AgentTab {
    pub(crate) unseen: bool,
    pub(crate) header: Header,
    pub(crate) transcript: Transcript,
    pub(crate) laid: Arc<Laid>,
    laid_rev: u64,
    rev: u64,
    laying: Option<u64>,
    pub(crate) cols: usize,
    link: Option<AgentLink>,
    pub(crate) state: RunState,
    seq: u64,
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
    pub(crate) pid: Option<u32>,
    pub(crate) commands: Vec<String>,
    run: u64,
    /// Counts the times this tab began starting; a start result carries the
    /// value it was launched under so a stale one is recognised on arrival.
    launch: u64,
    pub(crate) choice: Choice,
    pub(crate) picked: bool,
    asked: Choice,
    launched: Choice,
    first: Choice,
    pub(crate) reported: Choice,
    messaged: bool,
    pub(crate) learn_due: bool,
    pub(crate) session: Option<SessionId>,
    recorder: Option<Recorder>,
    pub(crate) worktree: Option<OwnWorktree>,
    pub(crate) adopted: bool,
    sent_about: Option<String>,
    pub(crate) waiting: Option<(u64, Box<Paused>)>,
    answering: std::collections::VecDeque<(ApprovalCard, bool)>,
    mode_before: Option<ModeBefore>,
    pub(crate) fork: bool,
    pub(crate) questions: std::collections::HashMap<String, QuestionAsk>,
    pub(crate) picks: Vec<String>,
    pub(crate) typed: String,
    pub(crate) cache: Option<mono_agents::audit::CacheState>,
    pub(crate) lost: Option<String>,
    pub(crate) refused: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuestionAsk {
    pub(crate) questions: Vec<Question>,
    pub(crate) given: Vec<(String, String)>,
}

impl AgentTab {
    fn new(resolve: bool) -> Self {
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

    fn gateway(&self, id: TabId, lookup: Lookup) -> Option<Effect> {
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

    fn note_sent(&mut self, text: &str) -> Option<String> {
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

    fn drop_asks(&mut self, id: TabId) -> (bool, Vec<Effect>) {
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
            return Err(super::agent::WORKTREE_DELETED);
        }
        Ok(self.cwd.clone().unwrap_or_else(|| root.to_owned()))
    }

    fn live(&self) -> bool {
        self.link.is_some() && matches!(self.state, RunState::Running | RunState::Done(_))
    }

    fn catch_up(&mut self) {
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

    fn absorb(&mut self, e: &SessionEvent) {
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
                let launch = self.first.get(k).map(|f| super::choice::canon(k, f));
                let picked = self.choice.get(k) != self.launched.get(k);
                let repeat = picked && launch == Some(super::choice::canon(k, v));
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
                let shown = super::choice::shown(k, &self.choice, &self.reported, &self.choice);
                shown.value.map(|v| (k, v))
            })
            .collect()
    }

    pub(crate) fn model_name(&self) -> Option<&str> {
        self.header.model.as_deref().or(self.spawn_model.as_deref())
    }
}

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

pub(crate) const GATE_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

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
    pub(crate) tab: TabId,
    pub(crate) session: SessionId,
    pub(crate) conversation: String,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) model: Option<String>,
    pub(crate) profile: Option<Profile>,
    pub(crate) then_retire: Option<OwnWorktree>,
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
    pub(crate) question: bool,
    pub(crate) avatar: avatar::State,
    pub(crate) face: Face,
    pub(crate) knobs: Vec<(Knob, String)>,
}

pub(crate) const ABOUT_MAX: usize = 60;
pub(crate) const WORDS_MAX: usize = 48;
pub(crate) const SECOND_OPINION: &str = "Second opinion";

const CONTEXT_HEADS: [&str; 14] = [
    "## Mono: ",
    "## Project memory",
    "## Memory",
    "## Projects (git trees)",
    "## Infra",
    "## Tools (",
    "## Recent memory",
    "## Task",
    "## Skills",
    "## Checkout",
    "## Git state",
    "## Review comments",
    "## House rules",
    "## Resolve",
];

fn is_context(line: &str) -> bool {
    CONTEXT_HEADS.iter().any(|h| line.starts_with(h))
}

pub(crate) fn about_line(text: &str) -> Option<String> {
    let mut in_block = false;
    let line = text.lines().map(str::trim).find(|l| {
        if l.is_empty() {
            in_block = false;
            return false;
        }
        if is_mark(l) {
            return false;
        }
        if is_context(l) {
            in_block = true;
            return false;
        }
        !in_block
    })?;
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= ABOUT_MAX {
        return Some(line);
    }
    let cut: String = line.chars().take(ABOUT_MAX - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

fn is_mark(line: &str) -> bool {
    line.starts_with('[') && line.ends_with(']')
}

pub(crate) fn describe(task: Option<&str>, sent: &[String]) -> Option<String> {
    task.and_then(about_line)
        .or_else(|| sent.iter().find_map(|t| about_line(t)))
}

pub(crate) const START_IN_FLIGHT: &str = "an agent is still starting; wait for it";

#[derive(Debug)]
pub(crate) struct SessionModel {
    project: String,
    shell: String,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: Option<TabId>,
    pub(crate) split: Option<(Axis, TabId)>,
    pub(crate) second: bool,
    pub(crate) zoomed: bool,
    pub(crate) focus: Focus,
    next: TabId,
    asks: u64,
    pub(crate) gate_notice: Option<String>,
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
    pub(crate) fn new(project: &str, shell: &str) -> Self {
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
        self.tabs.push(Tab { id, title, kind });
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

    pub(crate) fn set_profile(&mut self, id: TabId, profile: Option<Profile>) {
        if let Some(a) = self.agent_mut(id) {
            a.profile = profile.as_ref().map(|p| p.name.clone());
            a.launch_profile = profile;
        }
    }

    fn agent_mut(&mut self, id: TabId) -> Option<&mut AgentTab> {
        match &mut self.tab_mut(id)?.kind {
            Kind::Agent(a) => Some(a),
            Kind::Shell(_) => None,
        }
    }

    pub(crate) fn active_tab(&self) -> Option<&Tab> {
        self.tab(self.active?)
    }

    pub(crate) fn new_shell(&mut self) -> Effect {
        let title = format!("{} — {}", self.project, self.shell);
        let id = self.add(title, Kind::Shell(ShellTab::default()));
        self.focus = Focus::Terminal(id);
        Effect::StartShell(id)
    }

    pub(crate) fn shell_ready(&mut self, id: TabId, handle: Arc<TermHandle>) -> bool {
        match self.shell_mut(id) {
            Some(s) => {
                s.handle = Some(handle);
                true
            }
            None => false,
        }
    }

    pub(crate) fn shell_failed(&mut self, id: TabId, error: String) {
        if let Some(s) = self.shell_mut(id) {
            s.error = Some(error);
        }
    }

    pub(crate) fn frame(&mut self, id: TabId, frame: Arc<GridSnap>) -> Vec<Effect> {
        let exited = frame.exited.is_some();
        match self.shell_mut(id) {
            Some(s) => s.frame = Some(frame),
            None => return Vec::new(),
        }
        if exited { self.close(id) } else { Vec::new() }
    }

    pub(crate) fn frames_ended(&mut self, id: TabId) -> Vec<Effect> {
        if self.shell_mut(id).is_some_and(|s| s.error.is_none()) {
            return self.close(id);
        }
        Vec::new()
    }

    pub(crate) fn key(&mut self, id: TabId, bytes: Vec<u8>) {
        if let Some(h) = self.shell_mut(id).and_then(|s| s.handle.clone()) {
            h.input(bytes);
        }
    }

    pub(crate) fn scroll(&mut self, id: TabId, by: Scrolled) {
        if let Some(h) = self.shell_mut(id).and_then(|s| s.handle.clone()) {
            match by {
                Scrolled::Lines(n) => h.scroll(n),
                Scrolled::To(offset) => h.scroll_to(offset),
            }
        }
    }

    pub(crate) fn resize(&mut self, id: TabId, cells: Cells) {
        let Some(s) = self.shell_mut(id) else {
            return;
        };
        if s.size == Some(cells) {
            return;
        }
        if let Some(h) = &s.handle {
            h.resize(cells);
            s.size = Some(cells);
        }
    }

    pub(crate) fn copy(text: String) -> Vec<Effect> {
        if text.is_empty() {
            Vec::new()
        } else {
            vec![Effect::Copy(text)]
        }
    }

    pub(crate) fn select(&mut self, id: TabId) {
        if self.tab(id).is_none() {
            return;
        }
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

    pub(crate) fn close(&mut self, id: TabId) -> Vec<Effect> {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else {
            return Vec::new();
        };
        let mut fx = self.stop(id);
        let mut tab = self.tabs.remove(ix);
        if let Kind::Agent(a) = &mut tab.kind
            && !a.adopted
            && let Some(w) = a.worktree.take()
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
        if self.split.is_some_and(|(_, other)| other == id) {
            self.drop_split();
        }
        if self.active == Some(id) {
            let next = self.drop_split();
            self.active = next.or_else(|| {
                let ix = ix.min(self.tabs.len().saturating_sub(1));
                self.tabs.get(ix).map(|t| t.id)
            });
            if let Some(now) = self.active {
                self.see(now);
            }
        }
        if matches!(self.focus, Focus::Terminal(f) if f == id) {
            self.focus = Focus::None;
        }
        if self.tabs.is_empty() {
            self.zoomed = false;
        }
        fx
    }

    pub(crate) fn split(&mut self, axis: Axis) -> Vec<Effect> {
        let Some(active) = self.active else {
            return vec![self.new_shell()];
        };
        self.second = false;
        if let Some(other) = self.tabs.iter().map(|t| t.id).find(|t| *t != active) {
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

    pub(crate) fn unsplit(&mut self) {
        self.drop_split();
    }

    pub(crate) fn toggle_mouse(&mut self, id: TabId) {
        if let Some(s) = self.shell_mut(id) {
            s.mouse_off = !s.mouse_off;
        }
    }

    pub(crate) fn zoom(&mut self) {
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

    pub(crate) fn blur(&mut self, id: TabId) {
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

    pub(crate) fn start_titled(&mut self, title: String, resolve: bool) -> Effect {
        let id = self.add(title, Kind::Agent(Box::new(AgentTab::new(resolve))));
        self.focus = Focus::Composer;
        Effect::StartAgent { id, resolve }
    }

    pub(crate) fn start_fresh(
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
            a.branch = branch;
            a.spawn_model = model;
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
        if let Some(c) = self.agent_mut(id).and_then(|a| a.approval.front_mut()) {
            c.front_since = Instant::now().checked_sub(by);
        }
    }

    #[cfg(test)]
    pub(crate) fn relink(
        &mut self,
        id: TabId,
    ) -> tokio::sync::mpsc::UnboundedReceiver<super::agent::Cmd> {
        let (link, rx) = AgentLink::new();
        if let Some(a) = self.agent_mut(id) {
            a.link = Some(link);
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
        (open && a.link.is_some()).then_some(id)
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
        a.cwd = origin.cwd;
        a.gone = origin.gone;
        let profile = origin.profile;
        a.profile = profile.as_ref().map(|p| p.name.clone());
        a.launch_profile = profile;
        let mut success = false;
        for r in replayed {
            match r {
                Replayed::Sent(text) => {
                    a.messaged = true;
                    a.note_sent(&text);
                    a.transcript.sent(text);
                }
                Replayed::Picks(p) => {
                    a.choice = Choice {
                        model: p.model,
                        mode: p.mode,
                        effort: p.effort,
                    };
                    a.picked = true;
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
        if a.gone.is_some() {
            a.transcript.note(super::agent::WORKTREE_DELETED.to_owned());
        }
        a.reported = Choice::default();
        a.first = Choice::default();
        a.state = RunState::Done(success && a.gone.is_none());
        a.transcript.close_asks();
        let id = self.add(title, Kind::Agent(Box::new(a)));
        let mut fx = self.relayout(id);
        fx.extend(self.agent(id).and_then(|a| a.gateway(id, Lookup::Archive)));
        fx.extend(self.cache_read(id));
        fx
    }

    pub(crate) fn second_opinion(
        &mut self,
        source: TabId,
    ) -> Result<(TabId, Vec<Effect>), &'static str> {
        let a = self.agent(source).ok_or("no such session")?;
        if a.gone.is_some() {
            return Err(super::agent::WORKTREE_DELETED);
        }
        let resume_id = a
            .resume_id
            .clone()
            .ok_or("the harness has not named this conversation yet")?;
        let mut b = AgentTab::new(false);
        b.resume_id = Some(resume_id);
        b.fork = true;
        b.cwd.clone_from(&a.cwd);
        b.branch = a.work_branch();
        b.spawn_model = a.spawn_model.clone().or_else(|| a.header.model.clone());
        b.header.model.clone_from(&a.header.model);
        b.profile.clone_from(&a.profile);
        b.launch_profile.clone_from(&a.launch_profile);
        b.choice = a.choice.clone();
        b.picked = true;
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
                    model: a.spawn_model.clone().or_else(|| a.header.model.clone()),
                    branch: a.work_branch(),
                    about: a.about(),
                    profile: a.profile.clone(),
                    state: a.state.clone(),
                    working: matches!(a.state, RunState::Starting | RunState::Running),
                    question: a.question_pending(),
                    avatar: a.avatar_state(),
                    face: self.face,
                    knobs: a.knobs(),
                }),
                Kind::Shell(_) => None,
            })
            .collect()
    }

    /// The start count a new start result must carry to still be wanted.
    pub(crate) fn launch_of(&self, id: TabId) -> u64 {
        self.agent(id).map_or(0, |a| a.launch)
    }

    /// Whether the tab began starting again since `launch` was handed out.
    pub(crate) fn superseded(&self, id: TabId, launch: u64) -> bool {
        self.agent(id).is_some_and(|a| a.launch != launch)
    }

    pub(crate) fn agent_ready(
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
        a.link = Some(link);
        a.session = recorder.as_ref().map(Recorder::id).or(a.session);
        a.recorder = recorder;
        a.state = RunState::Running;
        a.run += 1;
        a.seq = 0;
        let run = a.run;
        a.catch_up();
        Some(run)
    }

    pub(crate) fn set_choice(&mut self, id: TabId, choice: Choice) {
        if let Some(a) = self.agent_mut(id) {
            a.choice = choice;
        }
    }

    pub(crate) fn spawning(&mut self, id: TabId) -> Choice {
        let Some(a) = self.agent_mut(id) else {
            return Choice::default();
        };
        a.asked = a.choice.clone();
        a.launched = a.choice.clone();
        a.first = Choice::default();
        a.choice.clone()
    }

    pub(crate) fn choose(&mut self, id: TabId, knob: Knob, value: Option<String>) {
        if let Some(a) = self.agent_mut(id) {
            a.choice.set(knob, value);
            a.reported.set(knob, None);
            a.catch_up();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_session_for_test(&mut self, id: TabId, s: SessionId) {
        if let Some(a) = self.agent_mut(id) {
            a.session = Some(s);
        }
    }

    pub(crate) fn title_of_session(&self, session: &str) -> Option<String> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a) if a.session.is_some_and(|s| s.0.to_string() == session) => {
                Some(t.title.clone())
            }
            _ => None,
        })
    }

    pub(crate) fn lose(&mut self, session: &str, why: &str) -> Vec<Effect> {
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

    pub(crate) fn set_cache(&mut self, id: TabId, cache: Option<mono_agents::audit::CacheState>) {
        if let Some(a) = self.agent_mut(id) {
            a.cache = cache;
        }
    }

    pub(crate) fn cache_read(&self, id: TabId) -> Option<Effect> {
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

    pub(crate) fn set_cwd(&mut self, id: TabId, cwd: PathBuf) {
        if let Some(a) = self.agent_mut(id) {
            a.cwd = Some(cwd);
        }
    }

    pub(crate) fn runs_in(&self, dir: &std::path::Path) -> bool {
        self.tabs.iter().any(|t| match &t.kind {
            Kind::Agent(a) => {
                matches!(a.state, RunState::Starting | RunState::Running)
                    && a.cwd.as_deref() == Some(dir)
            }
            Kind::Shell(_) => false,
        })
    }

    pub(crate) fn profile_in(&self, dir: &std::path::Path) -> Option<String> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a)
                if matches!(a.state, RunState::Starting | RunState::Running)
                    && a.cwd.as_deref() == Some(dir) =>
            {
                a.profile.clone()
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

    pub(crate) fn live_sessions(&self) -> Vec<SessionId> {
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
            Kind::Agent(a) if a.worktree.as_ref().is_some_and(|w| w.session == session) => {
                Some(t.id)
            }
            _ => None,
        })
    }

    pub(crate) fn set_worktree(&mut self, id: TabId, w: OwnWorktree) {
        if let Some(a) = self.agent_mut(id) {
            a.worktree = Some(w);
        }
    }

    pub(crate) fn adopt_worktree(&mut self, id: TabId, w: OwnWorktree) {
        if let Some(a) = self.agent_mut(id).filter(|a| a.worktree.is_none()) {
            a.worktree = Some(w);
            a.adopted = true;
        }
    }

    pub(crate) fn agent_asked(&mut self, id: TabId, paused: Box<Paused>) -> Vec<Effect> {
        self.asks += 1;
        let seq = self.asks;
        match self.agent_mut(id) {
            Some(a) if a.state == RunState::Starting => {
                a.session = paused.session();
                a.waiting = Some((seq, paused));
                Vec::new()
            }
            _ => vec![Effect::Abandon(paused)],
        }
    }

    pub(crate) fn answer(&mut self, id: TabId, seq: u64, answer: Answer) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        match a.waiting.take() {
            Some((s, paused)) if s == seq => vec![Effect::Resume { id, paused, answer }],
            other => {
                a.waiting = other;
                Vec::new()
            }
        }
    }

    pub(crate) fn notices(&mut self, id: TabId, notices: Vec<String>) -> Vec<Effect> {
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

    pub(crate) fn undo_pass(&mut self, id: TabId, entry: usize) -> Vec<Effect> {
        let Some(pass) = self.agent(id).and_then(|a| a.transcript.pass_id(entry)) else {
            return Vec::new();
        };
        vec![Effect::UndoPass { id, entry, pass }]
    }

    pub(crate) fn pass_undone(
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

    pub(crate) fn note(&mut self, id: TabId, text: String) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        a.transcript.note(text);
        self.relayout(id)
    }

    pub(crate) fn branch_outcome(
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
                let was = a.work_branch().unwrap_or_default();
                a.branch = Some(b.clone());
                if let Some(w) = a.worktree.as_mut() {
                    w.branch = Some(b.clone());
                }
                (Some(told(b)), format!("{was} is merged: now on {b}"))
            }
            Ok(Outcome::Dirty) => (None, DIRTY_WARNING.to_owned()),
            Err(why) => (None, format!("branch check failed: {why}")),
        };
        (lead, self.note(id, note))
    }

    pub(crate) fn read_only(&mut self, id: TabId) -> Vec<Effect> {
        if let Some(a) = self.agent_mut(id)
            && a.state == RunState::Starting
        {
            a.state = RunState::Done(false);
        }
        self.note(id, super::agent::WORKTREE_DELETED.to_owned())
    }

    pub(crate) fn agent_failed(&mut self, id: TabId, error: String) {
        if let Some(a) = self.agent_mut(id)
            && a.state == RunState::Starting
        {
            a.state = RunState::Failed(error);
        }
    }

    pub(crate) fn agent_refused(&mut self, id: TabId, why: String) {
        if let Some(a) = self.agent_mut(id)
            && a.state == RunState::Starting
        {
            a.state = RunState::Refused(why);
        }
    }

    pub(crate) fn agent_out(
        &mut self,
        id: TabId,
        run: u64,
        seq: u64,
        at: Instant,
        out: Out,
    ) -> Vec<Effect> {
        let shown = self.shown(id);
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let live = matches!(a.state, RunState::Running | RunState::Done(_));
        if run != a.run || seq <= a.seq || !live {
            return Vec::new();
        }
        a.seq = seq;
        a.header.last = Some(at);
        match out {
            Out::Event(e) => {
                if let SessionEvent::Done { success, .. } = &e {
                    a.state = RunState::Done(*success);
                    a.unseen = *success && !shown;
                }
                if matches!(e, SessionEvent::Read) && matches!(a.state, RunState::Done(_)) {
                    a.state = RunState::Running;
                }
                if let SessionEvent::PermissionAsked(ask) = &e
                    && a.approval.iter().all(|c| c.request_id != ask.request_id)
                {
                    let mut card = ApprovalCard::of(run, ask);
                    card.front_since = a.approval.is_empty().then_some(at);
                    if ask.is_question() && !ask.questions().is_empty() {
                        let asked = QuestionAsk {
                            questions: ask.questions(),
                            given: Vec::new(),
                        };
                        a.questions.insert(ask.request_id.clone(), asked);
                    }
                    a.approval.push_back(card);
                }
                let mut fx = Vec::new();
                if let SessionEvent::Error { message } = &e
                    && message == mono_agents::harness::claude::BYPASS_NOT_LAUNCHED
                    && let Some(ModeBefore(before)) = a.mode_before.take()
                {
                    a.choice.mode.clone_from(&before);
                    a.asked.mode = before;
                    fx.extend(a.recorder.as_ref().map(|r| Effect::Record {
                        recorder: r.clone(),
                        picks: a.asked.picks(),
                    }));
                }
                let ended = matches!(e, SessionEvent::Done { .. });
                let asked = ended || matches!(e, SessionEvent::Usage(_));
                a.absorb(&e);
                a.transcript.push(e);
                if asked {
                    let lookup = if ended { Lookup::TurnEnd } else { Lookup::Next };
                    fx.extend(a.gateway(id, lookup));
                }
                if ended {
                    fx.extend(a.session.map(|s| Effect::Cache {
                        id,
                        session: s.0.to_string(),
                    }));
                }
                fx.extend(self.relayout(id));
                return fx;
            }
            Out::Sent(Ok(())) | Out::Interrupted(Ok(())) => return Vec::new(),
            Out::Answered(r) => {
                let Some((card, allowed)) = a.answering.pop_front() else {
                    return Vec::new();
                };
                let delivered = r.is_ok();
                if let Err(why) = r {
                    a.transcript.push(SessionEvent::Error {
                        message: format!("answer not sent: {why}"),
                    });
                    a.transcript.lose(&card.request_id);
                } else {
                    a.transcript.decide(&card.request_id, allowed);
                }
                let mut fx = vec![decided(id, card, allowed, delivered)];
                fx.extend(self.relayout(id));
                return fx;
            }
            Out::Asked(Ok(())) => {
                return match &a.recorder {
                    Some(r) => vec![Effect::Record {
                        recorder: r.clone(),
                        picks: a.asked.picks(),
                    }],
                    None => Vec::new(),
                };
            }
            Out::Sent(Err(why)) => a.transcript.push(SessionEvent::Error {
                message: format!("message not sent: {why}"),
            }),
            Out::Asked(Err(why)) => a.transcript.push(SessionEvent::Error {
                message: format!("change not sent: {why}"),
            }),
            Out::Interrupted(Err(why)) => a.transcript.push(SessionEvent::Error {
                message: format!("interrupt not sent: {why}"),
            }),
            Out::Ended => {
                if a.state == RunState::Running {
                    a.state = RunState::Done(false);
                }
                a.link = None;
                a.transcript.unqueue();
                let (had, mut lost) = a.drop_asks(id);
                let mut fx = self.finish(id);
                fx.append(&mut lost);
                if had {
                    fx.extend(self.relayout(id));
                }
                return fx;
            }
        }
        self.relayout(id)
    }

    pub(crate) fn permit(
        &mut self,
        id: TabId,
        run: u64,
        request_id: &str,
        allowed: bool,
        now: Instant,
    ) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let first = a.approval.front();
        let current =
            first.is_some_and(|c| c.run == run && c.request_id == request_id && c.armed(now));
        if current && first.is_some_and(|c| c.gate.is_some()) {
            let gate = a.approval.pop_front().and_then(|c| c.gate);
            let late = gate.and_then(|g| g.answer(allowed)) == Some(false);
            if let Some(next) = a.approval.front_mut() {
                next.front_since = Some(now);
            }
            return if late {
                self.note(id, gate::TOO_LATE.to_owned())
            } else {
                Vec::new()
            };
        }
        if run != a.run || !a.live() || !current {
            return Vec::new();
        }
        if allowed && a.question_pending() {
            return Vec::new();
        }
        let (Some(card), Some(link)) = (a.approval.pop_front(), a.link.as_ref()) else {
            return Vec::new();
        };
        a.questions.remove(&card.request_id);
        let answer = if allowed {
            Permission::Allow
        } else {
            Permission::Deny {
                message: DENY_MESSAGE.to_owned(),
            }
        };
        link.answer(card.request_id.clone(), answer);
        a.answering.push_back((card, allowed));
        if let Some(next) = a.approval.front_mut() {
            next.front_since = Some(now);
        }
        Vec::new()
    }

    pub(crate) fn answer_question(
        &mut self,
        id: TabId,
        run: u64,
        request_id: &str,
        answer: &str,
        now: Instant,
    ) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let current = a
            .approval
            .front()
            .is_some_and(|c| c.run == run && c.request_id == request_id && c.armed(now));
        if run != a.run || !a.live() || !current || answer.trim().is_empty() {
            return Vec::new();
        }
        let Some(asked) = a.questions.get_mut(request_id) else {
            return Vec::new();
        };
        let Some(next) = asked.questions.get(asked.given.len()) else {
            return Vec::new();
        };
        asked
            .given
            .push((next.question.clone(), answer.trim().to_owned()));
        if asked.given.len() < asked.questions.len() {
            return Vec::new();
        }
        let given = a.questions.remove(request_id).map(|q| q.given);
        let (Some(card), Some(link), Some(given)) =
            (a.approval.pop_front(), a.link.as_ref(), given)
        else {
            return Vec::new();
        };
        a.transcript.answered(&card.request_id, &given);
        link.answer(card.request_id.clone(), Permission::Answer(given));
        a.answering.push_back((card, true));
        if let Some(next) = a.approval.front_mut() {
            next.front_since = Some(now);
        }
        Vec::new()
    }

    pub(crate) fn answer_card(
        &mut self,
        id: TabId,
        run: u64,
        request_id: &str,
        answer: &str,
        now: Instant,
    ) -> Vec<Effect> {
        let fx = self.answer_question(id, run, request_id, answer, now);
        if let Some(a) = self.agent_mut(id) {
            a.picks.clear();
            a.typed.clear();
        }
        fx
    }

    pub(crate) fn pick(&mut self, id: TabId, label: String) {
        if let Some(a) = self.agent_mut(id) {
            match a.picks.iter().position(|p| *p == label) {
                Some(at) => {
                    a.picks.remove(at);
                }
                None => a.picks.push(label),
            }
        }
    }

    pub(crate) fn type_answer(&mut self, id: TabId, text: String) {
        if let Some(a) = self.agent_mut(id) {
            a.typed = text;
        }
    }

    pub(crate) fn gate_target(&self, asked: &Asked, fallback: bool) -> Option<(TabId, bool)> {
        if let Some(id) = asked.session().and_then(|s| self.tab_of(s)) {
            return Some((id, true));
        }
        if !fallback {
            return None;
        }
        let active = self.active.filter(|id| self.agent(*id).is_some());
        let any = || self.tabs.iter().find(|t| matches!(t.kind, Kind::Agent(_)));
        active.or_else(|| any().map(|t| t.id)).map(|id| (id, false))
    }

    pub(crate) fn offer(&mut self, (id, own): (TabId, bool), pending: Pending, now: Instant) {
        let Some(a) = self.agent_mut(id) else {
            return;
        };
        let mut card = gate::card(a.run, pending, !own);
        card.front_since = a.approval.is_empty().then_some(now);
        a.approval.push_back(card);
    }

    pub(crate) fn close_gate(&mut self, gate: u64, now: Instant) -> bool {
        for t in &mut self.tabs {
            let Kind::Agent(a) = &mut t.kind else {
                continue;
            };
            let at = a
                .approval
                .iter()
                .position(|c| c.gate.as_ref().is_some_and(|g| g.id == gate));
            let Some(at) = at else {
                continue;
            };
            a.approval.remove(at);
            if at == 0
                && let Some(next) = a.approval.front_mut()
            {
                next.front_since = Some(now);
            }
            return true;
        }
        false
    }

    fn finish(&mut self, id: TabId) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let outcome = match a.state {
            RunState::Done(true) => "done",
            RunState::Stopped => "stopped",
            _ => "ended",
        };
        let Some(recorder) = a.recorder.take() else {
            return Vec::new();
        };
        let due = std::mem::take(&mut a.learn_due);
        let learn = a.resume_id.clone().filter(|_| due).map(|conversation| {
            Effect::Learn(Learn {
                tab: id,
                session: recorder.id(),
                conversation,
                cwd: a.cwd.clone(),
                model: a.spawn_model.clone().or_else(|| a.header.model.clone()),
                profile: a.launch_profile.clone(),
                then_retire: None,
            })
        });
        let finish = Effect::Finish {
            recorder,
            choice: a.choice.clone(),
            model: a.header.model.clone(),
            outcome,
        };
        std::iter::once(finish).chain(learn).collect()
    }

    fn relayout(&mut self, id: TabId) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        a.rev += 1;
        if a.laying.is_some() {
            return Vec::new();
        }
        vec![Self::job(id, a)]
    }

    fn job(id: TabId, a: &mut AgentTab) -> Effect {
        a.laying = Some(a.rev);
        let (entries, open) = a.transcript.input();
        Effect::Layout(LayoutJob {
            id,
            rev: a.rev,
            entries,
            open,
            cols: a.cols,
        })
    }

    pub(crate) fn laid(&mut self, id: TabId, rev: u64, laid: Arc<Laid>) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        if a.laying == Some(rev) {
            a.laying = None;
        }
        if rev > a.laid_rev {
            a.laid_rev = rev;
            a.laid = laid;
        }
        if a.laying.is_none() && a.rev > a.laid_rev {
            vec![Self::job(id, a)]
        } else {
            Vec::new()
        }
    }

    pub(crate) fn toggle(&mut self, id: TabId, entry: usize) -> Vec<Effect> {
        let folded = self
            .agent_mut(id)
            .is_some_and(|a| a.transcript.toggle(entry));
        if folded {
            self.relayout(id)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn gated(
        &mut self,
        id: TabId,
        ids: &[String],
        found: Result<Vec<(String, Option<Gate>)>, String>,
        lookup: Lookup,
    ) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let found = match found {
            Ok(found) => found,
            Err(why) => ids
                .iter()
                .map(|r| (r.clone(), Some(Gate::Unread(why.clone()))))
                .collect(),
        };
        let mut changed = false;
        for (request_id, gate) in found {
            let gate = match gate {
                Some(g) => g,
                None if lookup == Lookup::Archive => Gate::Missing,
                None => continue,
            };
            changed |= a.transcript.set_gate(&request_id, gate);
        }
        if changed {
            self.relayout(id)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn toggle_run(&mut self, id: TabId, first: usize) -> Vec<Effect> {
        let folded = self
            .agent_mut(id)
            .is_some_and(|a| a.transcript.toggle_run(first));
        if folded {
            self.relayout(id)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn cols(&mut self, id: TabId, cols: usize) -> Vec<Effect> {
        match self.agent_mut(id) {
            Some(a) if a.cols != cols && cols > 0 => {
                a.cols = cols;
                self.relayout(id)
            }
            _ => Vec::new(),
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

    pub(crate) fn send_led(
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
        match &a.link {
            Some(link) if !resume => {
                link.send(wire.clone(), images.clone());
                a.state = RunState::Running;
            }
            _ => {
                a.state = RunState::Starting;
                a.launch += 1;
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

    pub(crate) fn set_pid(&mut self, id: TabId, pid: Option<u32>) {
        if let Some(a) = self.agent_mut(id) {
            a.pid = pid;
        }
    }

    pub(crate) fn running_command(&self, id: TabId, entry: usize) -> Option<(u32, String)> {
        let a = self.agent(id)?;
        a.link.as_ref()?;
        Some((a.pid?, a.transcript.command_at(entry)?))
    }

    pub(crate) fn command_check(&self, id: TabId, entry: usize) -> Option<CommandCheck> {
        let (pid, command) = self.running_command(id, entry)?;
        let a = self.agent(id)?;
        Some(CommandCheck {
            pid,
            command,
            cwd: a.cwd.clone()?,
            conversation: a.resume_id.clone()?,
            model: a.header.model.clone().or_else(|| a.spawn_model.clone()),
            config_dir: a.launch_profile.as_ref()?.config_dir.clone(),
        })
    }

    pub(crate) fn tell_agent(&mut self, id: TabId, text: &str) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let Some(link) = a.link.as_ref() else {
            return Vec::new();
        };
        link.send(text.to_owned(), Vec::new());
        a.transcript
            .told(format!("Monochrome to the agent: {text}"));
        self.relayout(id)
    }

    pub(crate) fn push_queued(&mut self, id: TabId) -> Option<Vec<Effect>> {
        let a = self.agent(id)?;
        (a.state == RunState::Running && a.transcript.has_queued()).then(|| self.interrupt(id))
    }

    pub(crate) fn interrupt(&mut self, id: TabId) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let Some(link) = a.link.as_ref().filter(|_| a.state == RunState::Running) else {
            return Vec::new();
        };
        link.interrupt();
        let (_, mut fx) = a.drop_asks(id);
        a.transcript.note(INTERRUPT_NOTE.to_owned());
        fx.extend(self.relayout(id));
        fx
    }

    pub(crate) fn stop(&mut self, id: TabId) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        if let Some(link) = a.link.take() {
            link.kill();
        }
        a.transcript.unqueue();
        if matches!(a.state, RunState::Running | RunState::Starting) {
            a.state = RunState::Stopped;
        }
        let (had, mut lost) = a.drop_asks(id);
        let waiting = a.waiting.take();
        let mut fx = self.finish(id);
        fx.append(&mut lost);
        if had {
            fx.extend(self.relayout(id));
        }
        fx.extend(waiting.map(|(_, p)| Effect::Abandon(p)));
        fx
    }

    pub(crate) fn paste_target(&self) -> Option<(TabId, bool)> {
        let live = |t: &Tab| match &t.kind {
            Kind::Shell(s) if s.handle.is_some() => {
                Some((t.id, s.frame.as_ref().is_some_and(|f| f.bracketed)))
            }
            _ => None,
        };
        let focused = self.focused_shell().and_then(|id| self.tab(id));
        focused
            .and_then(live)
            .or_else(|| self.tabs.iter().rev().find_map(live))
    }

    pub(crate) fn paste_target_of(&self, id: TabId) -> Option<bool> {
        match &self.tab(id)?.kind {
            Kind::Shell(s) if s.handle.is_some() => {
                Some(s.frame.as_ref().is_some_and(|f| f.bracketed))
            }
            _ => None,
        }
    }

    pub(crate) fn shells(&self) -> Vec<Arc<TermHandle>> {
        self.tabs
            .iter()
            .filter_map(|t| match &t.kind {
                Kind::Shell(s) => s.handle.clone(),
                Kind::Agent(_) => None,
            })
            .collect()
    }

    pub(crate) fn resolve_live(&self) -> Option<TabId> {
        self.tabs.iter().find_map(|t| match &t.kind {
            Kind::Agent(a)
                if a.resolve && matches!(a.state, RunState::Starting | RunState::Running) =>
            {
                Some(t.id)
            }
            _ => None,
        })
    }

    pub(crate) fn resolving(&self) -> bool {
        self.active
            .and_then(|id| self.agent(id))
            .is_some_and(|a| a.resolve)
    }
}

fn decided(id: TabId, card: ApprovalCard, allowed: bool, delivered: bool) -> Effect {
    Effect::Decided {
        id,
        allowed,
        delivered,
        tool: card.tool,
        summary: card.summary,
        input: card.input,
    }
}

pub(crate) fn elapsed(from: Instant, to: Instant) -> String {
    let s = to.saturating_duration_since(from).as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
    }
}

#[cfg(test)]
mod question_tests;

#[cfg(test)]
mod tests;
