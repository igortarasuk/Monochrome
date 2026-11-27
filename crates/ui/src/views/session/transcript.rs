use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use mono_agents::harness::{Hunk, SessionEvent, Task, TaskChange, TaskStatus};
use mono_git::parse::diff::LineKind;

use crate::icons::ui::Ui;
use crate::views::repo::diff;

mod compact;
pub(crate) mod draw;
pub(crate) mod gate;
mod md;
pub(crate) mod note;
pub(crate) mod prose;

pub(crate) use gate::{Gate, Request};
pub(crate) use md::{Pill, Seg};

pub(crate) const BODY_LINES: usize = 200;
pub(crate) const ANSWERED: &str = "Answered: ";
pub(crate) const HIDDEN_THINKING: &str = "Thinking · text not sent by the engine";
pub(crate) const DEFAULT_COLS: usize = 100;
pub(crate) const NEST_COLS: usize = SLOT_COLS + 1;
pub(crate) const SUBAGENT_TOOLS: [&str; 2] = ["Agent", "Task"];
pub(crate) const UNNAMED: &str = "Subagent";

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Entry {
    Text(String),
    User(String),
    Thinking(String),
    Call {
        name: String,
        input: String,
        summary: String,
        result: Option<(String, bool)>,
    },
    Result {
        content: String,
        is_error: bool,
    },
    Diff {
        path: String,
        hunks: Vec<Hunk>,
    },
    Cost(f64),
    Done {
        success: bool,
        text: String,
    },
    Error(String),
    Warning(String),
    Note(String),
    Ask {
        request_id: String,
        tool: String,
        summary: String,
        input: String,
        description: String,
        state: AskState,
        answer: Option<String>,
    },
    Request(Box<Request>),
    Child(Box<Card>),
    Pass {
        pass: Box<crate::views::memory::model::PassRow>,
        undone: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardState {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Card {
    pub(crate) description: String,
    pub(crate) kind: String,
    pub(crate) model: Option<String>,
    pub(crate) steps: u64,
    pub(crate) calls: u64,
    pub(crate) failed: u64,
    pub(crate) state: CardState,
    pub(crate) background: bool,
    pub(crate) last_tool: Option<String>,
    pub(crate) children: Vec<usize>,
    pub(crate) command: Option<String>,
}

impl Card {
    fn of(input: &serde_json::Value) -> Self {
        let field = |k: &str| input[k].as_str().unwrap_or_default().trim().to_owned();
        let description = Some(field("description"))
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| UNNAMED.to_owned());
        Self {
            description,
            kind: field("subagent_type"),
            model: None,
            steps: 0,
            calls: 0,
            failed: 0,
            state: CardState::Running,
            background: input["run_in_background"].as_bool().unwrap_or(false),
            last_tool: None,
            children: Vec::new(),
            command: input["command"]
                .as_str()
                .filter(|c| !c.trim().is_empty())
                .map(str::to_owned),
        }
    }

    fn stoppable(&self) -> bool {
        self.state == CardState::Running && !self.background && self.command.is_some()
    }

    pub(crate) fn step_count(&self) -> u64 {
        self.steps.max(self.calls)
    }

    fn end(&mut self, failed: bool) {
        if failed {
            self.state = CardState::Failed;
        } else if self.state == CardState::Running {
            self.state = CardState::Done;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AskState {
    Waiting,
    Allowed,
    Denied,
    Unanswered,
}

impl AskState {
    fn line(self) -> (&'static str, Tone) {
        match self {
            Self::Waiting => ("waiting for the engineer", Tone::Ask),
            Self::Allowed => ("allowed by the engineer", Tone::Good),
            Self::Denied => ("denied by the engineer", Tone::Bad),
            Self::Unanswered => ("not answered", Tone::Muted),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Open {
    pub(crate) entries: HashSet<usize>,
    pub(crate) shut_thoughts: HashSet<usize>,
    pub(crate) shut_runs: HashSet<usize>,
    pub(crate) gates: HashSet<usize>,
    pub(crate) full: HashSet<usize>,
    pub(crate) took: HashMap<usize, u64>,
    pub(crate) spans: HashMap<usize, (i64, i64)>,
    pub(crate) started: HashMap<usize, i64>,
    pub(crate) queued: HashSet<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Transcript {
    entries: Arc<Vec<Arc<Entry>>>,
    open: HashSet<usize>,
    shut_thoughts: HashSet<usize>,
    shut_runs: HashSet<usize>,
    gates: HashSet<usize>,
    full: HashSet<usize>,
    requests: HashMap<String, usize>,
    times: HashMap<String, (Option<i64>, Option<i64>)>,
    parent: HashMap<usize, usize>,
    calls: HashMap<String, usize>,
    asks: HashMap<String, usize>,
    cards: HashMap<String, usize>,
    folds: HashMap<usize, bool>,
    live: Option<(usize, bool)>,
    queued: std::collections::VecDeque<usize>,
}

impl Transcript {
    pub(crate) fn push(&mut self, event: SessionEvent) {
        self.push_in(event, None);
    }

    fn push_in(&mut self, event: SessionEvent, owner: Option<usize>) {
        let entry = match event {
            SessionEvent::Started { .. }
            | SessionEvent::Context { .. }
            | SessionEvent::Limits(_) => return,
            SessionEvent::Read => {
                self.queued.pop_front();
                return;
            }
            SessionEvent::At { id, at, result } => {
                let t = self.times.entry(id).or_default();
                if result {
                    t.1 = Some(at);
                } else {
                    t.0 = Some(at);
                }
                return;
            }
            SessionEvent::Usage(_) if owner.is_some() => return,
            SessionEvent::Usage(u) => return self.request(*u),
            SessionEvent::Child { parent, event } => {
                let card = self.card_for(&parent);
                return self.push_in(*event, Some(card));
            }
            SessionEvent::Task(t) => return self.task(*t),
            SessionEvent::Delta { thinking, text } => return self.delta(thinking, &text),
            SessionEvent::Text { text } if self.finish(false, &text, owner) => return,
            SessionEvent::Thinking { text } if self.finish(true, &text, owner) => return,
            SessionEvent::Text { text } => Entry::Text(text),
            SessionEvent::Thinking { text } => Entry::Thinking(text),
            SessionEvent::ToolCall { id, name, input } => {
                let ix = self.entries.len();
                self.calls.insert(id.clone(), ix);
                if let Some(c) = owner.and_then(|o| self.card_mut(o)) {
                    c.calls += 1;
                    c.last_tool = Some(name.clone());
                }
                if SUBAGENT_TOOLS.contains(&name.as_str()) {
                    self.cards.insert(id, ix);
                    Entry::Child(Box::new(Card::of(&input)))
                } else {
                    Entry::Call {
                        summary: picked(&input),
                        input: format!("{input:#}"),
                        name,
                        result: None,
                    }
                }
            }
            SessionEvent::ToolResult {
                id,
                content,
                is_error,
            } => {
                if let Some(&ix) = self.calls.get(&id) {
                    if self.cards.get(&id) == Some(&ix) {
                        return self.close_card(ix, content, is_error);
                    }
                    if let Entry::Call { result, .. } =
                        Arc::make_mut(&mut Arc::make_mut(&mut self.entries)[ix])
                    {
                        *result = Some((content, is_error));
                        if let Some(c) = owner.and_then(|o| self.card_mut(o))
                            && is_error
                        {
                            c.failed += 1;
                        }
                        return;
                    }
                }
                Entry::Result { content, is_error }
            }
            SessionEvent::Diff { path, hunks } => Entry::Diff { path, hunks },
            SessionEvent::Cost { usd } => Entry::Cost(usd),
            SessionEvent::Done { success, text } => Entry::Done { success, text },
            SessionEvent::Error { message } => Entry::Error(message),
            SessionEvent::Warning { message } => Entry::Warning(message),
            SessionEvent::PermissionAsked(a) => {
                self.asks.insert(a.request_id.clone(), self.entries.len());
                Entry::Ask {
                    summary: summary(&a.input),
                    input: format!("{:#}", a.input),
                    request_id: a.request_id,
                    tool: a.display_name,
                    description: a.description,
                    state: AskState::Waiting,
                    answer: None,
                }
            }
            SessionEvent::PermissionAnswered {
                request_id,
                allowed,
            } => {
                self.decide(&request_id, allowed);
                return;
            }
        };
        self.append(entry, owner);
    }

    fn delta(&mut self, thinking: bool, text: &str) {
        if let Some((ix, kind)) = self.live
            && kind == thinking
            && let Some(e) = Arc::make_mut(&mut self.entries).get_mut(ix)
            && let Entry::Text(t) | Entry::Thinking(t) = Arc::make_mut(e)
        {
            t.push_str(text);
            return;
        }
        let entry = if thinking {
            Entry::Thinking(text.to_owned())
        } else {
            Entry::Text(text.to_owned())
        };
        let ix = self.append(entry, None);
        self.live = Some((ix, thinking));
    }

    fn finish(&mut self, thinking: bool, whole: &str, owner: Option<usize>) -> bool {
        let Some((ix, _)) = self.live.filter(|(_, k)| owner.is_none() && *k == thinking) else {
            return false;
        };
        self.live = None;
        if let Some(e) = Arc::make_mut(&mut self.entries).get_mut(ix)
            && let Entry::Text(t) | Entry::Thinking(t) = Arc::make_mut(e)
        {
            whole.clone_into(t);
        }
        true
    }

    fn append(&mut self, entry: Entry, owner: Option<usize>) -> usize {
        let ix = self.entries.len();
        Arc::make_mut(&mut self.entries).push(Arc::new(entry));
        if let Some(o) = owner
            && let Some(c) = self.card_mut(o)
        {
            c.children.push(ix);
            self.parent.insert(ix, o);
        }
        ix
    }

    fn card_mut(&mut self, ix: usize) -> Option<&mut Card> {
        match Arc::make_mut(Arc::make_mut(&mut self.entries).get_mut(ix)?) {
            Entry::Child(c) => Some(c),
            _ => None,
        }
    }

    fn card_for(&mut self, id: &str) -> usize {
        if let Some(&ix) = self.cards.get(id) {
            return ix;
        }
        let ix = if let Some(ix) = self.calls.get(id).copied() {
            let entries = Arc::make_mut(&mut self.entries);
            let e = Arc::make_mut(&mut entries[ix]);
            let input = match e {
                Entry::Call { input, .. } => serde_json::from_str(input).unwrap_or_default(),
                _ => serde_json::Value::Null,
            };
            *e = Entry::Child(Box::new(Card::of(&input)));
            ix
        } else {
            let card = Entry::Child(Box::new(Card::of(&serde_json::Value::Null)));
            let ix = self.append(card, None);
            self.calls.insert(id.to_owned(), ix);
            ix
        };
        self.cards.insert(id.to_owned(), ix);
        ix
    }

    fn close_card(&mut self, ix: usize, content: String, is_error: bool) {
        let Some(c) = self.card_mut(ix) else {
            return;
        };
        if c.background && !is_error {
            return;
        }
        c.end(is_error);
        self.append(Entry::Result { content, is_error }, Some(ix));
    }

    fn task(&mut self, t: Task) {
        if let TaskChange::Handback(report) = t.change {
            if let Some(&ix) = self.cards.get(&t.tool_use_id) {
                self.hand_back(ix, report);
            }
            return;
        }
        let ix = self.card_for(&t.tool_use_id);
        let Some(c) = self.card_mut(ix) else {
            return;
        };
        match t.change {
            TaskChange::Started {
                description,
                subagent_type,
                background,
            } => {
                if !description.trim().is_empty() {
                    c.description = description;
                }
                if !subagent_type.is_empty() {
                    c.kind = subagent_type;
                }
                c.background |= background;
            }
            TaskChange::Progress { steps, last_tool } => {
                c.steps = c.steps.max(steps);
                if !last_tool.is_empty() {
                    c.last_tool = Some(last_tool);
                }
            }
            TaskChange::Status(TaskStatus::Running) | TaskChange::Handback(_) => {}
            TaskChange::Status(TaskStatus::Completed) => c.end(false),
            TaskChange::Status(TaskStatus::Ended(_)) => c.end(true),
            TaskChange::Model(m) => {
                c.model.get_or_insert(m);
            }
        }
    }

    fn hand_back(&mut self, ix: usize, report: String) {
        let last = match self.entries.get(ix).map(|e| &**e) {
            Some(Entry::Child(c)) => c.children.last().copied(),
            _ => return,
        };
        let framed = last.filter(|l| {
            matches!(
                self.entries.get(*l).map(|e| &**e),
                Some(Entry::Result {
                    is_error: false,
                    ..
                })
            )
        });
        match framed {
            Some(l) => Arc::make_mut(&mut self.entries)[l] = Arc::new(Entry::Text(report)),
            None => {
                self.append(Entry::Text(report), Some(ix));
            }
        }
    }

    fn card_open(&self, ix: usize) -> bool {
        let running = matches!(
            self.entries.get(ix).map(|e| &**e),
            Some(Entry::Child(c)) if c.state == CardState::Running
        );
        self.folds.get(&ix).copied().unwrap_or(running)
    }

    fn siblings(&self, ix: usize) -> Vec<usize> {
        if let Some(Entry::Child(c)) = self.parent.get(&ix).map(|p| &*self.entries[*p]) {
            return c.children.clone();
        }
        let top = |j: &usize| !self.parent.contains_key(j);
        (0..self.entries.len()).filter(top).collect()
    }

    fn heads_run(&self, ix: usize) -> bool {
        if !self.entries.get(ix).is_some_and(|e| command(e)) {
            return false;
        }
        let list = self.siblings(ix);
        let Some(at) = list.iter().position(|j| *j == ix) else {
            return false;
        };
        let e = |j: &usize| &*self.entries[*j];
        let mut before = list[..at].iter().rev().take_while(|j| run_member(e(j)));
        let call_before = before.any(|j| command(e(j)));
        !call_before && run_span(&self.entries, &list[at..]) > 0
    }

    fn request(&mut self, u: mono_agents::harness::Usage) {
        if let Some(&ix) = self.requests.get(&u.message_id) {
            if let Entry::Request(r) = Arc::make_mut(&mut Arc::make_mut(&mut self.entries)[ix]) {
                r.usage.output = u.output.or(r.usage.output);
            }
            return;
        }
        let n = self.requests.len() + 1;
        let ix = self.append(
            Entry::Request(Box::new(Request {
                n,
                usage: u.clone(),
                gate: Gate::Pending,
            })),
            None,
        );
        self.requests.insert(u.message_id, ix);
    }

    pub(crate) fn pending_gates(&self) -> Vec<String> {
        let mut ixs: Vec<usize> = self.requests.values().copied().collect();
        ixs.sort_unstable();
        ixs.into_iter()
            .filter_map(|ix| match &*self.entries[ix] {
                Entry::Request(r) if r.gate.asked_again() => r.usage.request_id.clone(),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn set_gate(&mut self, request_id: &str, gate: Gate) -> bool {
        let found = self.requests.values().copied().find(|ix| {
            matches!(&*self.entries[*ix], Entry::Request(r) if r.usage.request_id.as_deref() == Some(request_id))
        });
        let Some(ix) = found else {
            return false;
        };
        if let Entry::Request(r) = Arc::make_mut(&mut Arc::make_mut(&mut self.entries)[ix]) {
            r.gate = gate;
        }
        true
    }

    pub(crate) fn sent(&mut self, text: String) {
        self.live = None;
        Arc::make_mut(&mut self.entries).push(Arc::new(Entry::User(text)));
    }

    pub(crate) fn sent_queued(&mut self, text: String) {
        self.sent(text);
        self.queued.push_back(self.entries.len() - 1);
    }

    pub(crate) fn has_queued(&self) -> bool {
        !self.queued.is_empty()
    }

    pub(crate) fn unqueue(&mut self) -> bool {
        let had = !self.queued.is_empty();
        self.queued.clear();
        had
    }

    pub(crate) fn decide(&mut self, request_id: &str, allowed: bool) -> bool {
        let state = if allowed {
            AskState::Allowed
        } else {
            AskState::Denied
        };
        self.set_ask(request_id, state)
    }

    pub(crate) fn lose(&mut self, request_id: &str) -> bool {
        self.set_ask(request_id, AskState::Unanswered)
    }

    pub(crate) fn close_asks(&mut self) {
        let ids: Vec<String> = self.asks.keys().cloned().collect();
        for id in ids {
            self.set_ask(&id, AskState::Unanswered);
        }
    }

    fn set_ask(&mut self, request_id: &str, to: AskState) -> bool {
        let Some(&ix) = self.asks.get(request_id) else {
            return false;
        };
        let entries = Arc::make_mut(&mut self.entries);
        if let Some(Entry::Ask { state, .. }) = entries.get_mut(ix).map(Arc::make_mut)
            && *state == AskState::Waiting
        {
            *state = to;
            self.asks.remove(request_id);
            return true;
        }
        false
    }

    pub(crate) fn answered(&mut self, request_id: &str, given: &[(String, String)]) -> bool {
        let Some(&ix) = self.asks.get(request_id) else {
            return false;
        };
        let words: Vec<&str> = given.iter().map(|(_, a)| a.as_str()).collect();
        let entries = Arc::make_mut(&mut self.entries);
        if let Some(Entry::Ask { state, answer, .. }) = entries.get_mut(ix).map(Arc::make_mut)
            && *state == AskState::Waiting
        {
            *state = AskState::Allowed;
            *answer = Some(words.join("; "));
            self.asks.remove(request_id);
            return true;
        }
        false
    }

    pub(crate) fn warn(&mut self, text: String) {
        Arc::make_mut(&mut self.entries).push(Arc::new(Entry::Warning(text)));
    }

    pub(crate) fn note(&mut self, text: String) {
        Arc::make_mut(&mut self.entries).push(Arc::new(Entry::Note(text)));
    }

    pub(crate) fn told(&mut self, text: String) {
        self.note(text);
        self.queued.push_back(self.entries.len() - 1);
    }

    pub(crate) fn command_at(&self, entry: usize) -> Option<String> {
        match &**self.entries.get(entry)? {
            Entry::Call {
                name,
                input,
                result: None,
                ..
            } if name == BASH_TOOL => {
                let v: serde_json::Value = serde_json::from_str(input).ok()?;
                v["command"].as_str().map(str::to_owned)
            }
            Entry::Child(c) if c.stoppable() => c.command.clone(),
            _ => None,
        }
    }

    pub(crate) fn pass(&mut self, pass: crate::views::memory::model::PassRow) {
        let entry = Entry::Pass {
            pass: Box::new(pass),
            undone: false,
        };
        Arc::make_mut(&mut self.entries).push(Arc::new(entry));
    }

    pub(crate) fn pass_id(&self, ix: usize) -> Option<i64> {
        match self.entries.get(ix).map(|e| &**e) {
            Some(Entry::Pass {
                pass,
                undone: false,
            }) => Some(pass.id),
            _ => None,
        }
    }

    pub(crate) fn pass_undone(&mut self, ix: usize) -> bool {
        let entries = Arc::make_mut(&mut self.entries);
        if let Some(Entry::Pass { undone, .. }) = entries.get_mut(ix).map(Arc::make_mut) {
            *undone = true;
            return true;
        }
        false
    }

    pub(crate) fn toggle(&mut self, ix: usize) -> bool {
        match self.entries.get(ix).map(|e| &**e) {
            Some(Entry::Child(_)) => {
                self.folds.insert(ix, !self.card_open(ix));
                true
            }
            Some(Entry::Thinking(t)) if !t.trim().is_empty() => {
                flip(&mut self.shut_thoughts, ix);
                true
            }
            Some(
                Entry::Call { .. }
                | Entry::Request(_)
                | Entry::Pass { .. }
                | Entry::Ask {
                    answer: Some(_), ..
                },
            ) => {
                flip(&mut self.open, ix);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn toggle_run(&mut self, first: usize) -> bool {
        if matches!(
            self.entries.get(first).map(|e| &**e),
            Some(Entry::Request(_))
        ) {
            flip(&mut self.gates, first);
            return true;
        }
        let top: Vec<usize> = (0..self.entries.len())
            .filter(|ix| !self.parent.contains_key(ix))
            .collect();
        if compact::plan(&self.entries, &top)
            .iter()
            .any(|f| f.head == first)
        {
            flip(&mut self.full, first);
            return true;
        }
        let head = self.heads_run(first);
        if head {
            flip(&mut self.shut_runs, first);
        }
        head
    }

    pub(crate) fn input(&self) -> (Arc<Vec<Arc<Entry>>>, Open) {
        let mut entries = self.open.clone();
        entries.extend(self.cards.values().filter(|ix| self.card_open(**ix)));
        let open = Open {
            entries,
            shut_thoughts: self.shut_thoughts.clone(),
            shut_runs: self.shut_runs.clone(),
            gates: self.gates.clone(),
            full: self.full.clone(),
            took: self.took(),
            spans: self.spans(),
            started: self.started(),
            queued: self.queued.iter().copied().collect(),
        };
        (self.entries.clone(), open)
    }

    fn started(&self) -> HashMap<usize, i64> {
        self.calls
            .iter()
            .filter_map(|(id, ix)| match self.times.get(id).copied()? {
                (Some(start), None) => Some((*ix, start)),
                _ => None,
            })
            .collect()
    }

    fn spans(&self) -> HashMap<usize, (i64, i64)> {
        self.calls
            .iter()
            .filter_map(|(id, ix)| {
                let (Some(start), Some(end)) = self.times.get(id).copied()? else {
                    return None;
                };
                Some((*ix, (start, end)))
            })
            .collect()
    }

    fn took(&self) -> HashMap<usize, u64> {
        self.calls
            .iter()
            .filter_map(|(id, ix)| {
                let (Some(start), Some(end)) = self.times.get(id).copied()? else {
                    return None;
                };
                Some((*ix, u64::try_from(end - start).ok()?))
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn running(&self) -> Option<(&str, &str)> {
        let last = (0..self.entries.len())
            .rev()
            .find(|ix| !self.parent.contains_key(ix))?;
        match &*self.entries[last] {
            Entry::Call {
                name,
                summary,
                result: None,
                ..
            } => Some((name, summary)),
            Entry::Child(c) if c.state == CardState::Running => Some((&c.kind, &c.description)),
            _ => None,
        }
    }
}

const SUMMARY_KEYS: [&str; 7] = [
    "command",
    "file_path",
    "path",
    "pattern",
    "url",
    "description",
    "prompt",
];

pub(crate) fn summary(input: &serde_json::Value) -> String {
    one_line(&picked(input))
}

fn picked(input: &serde_json::Value) -> String {
    let field = SUMMARY_KEYS
        .iter()
        .find_map(|k| input.get(*k).and_then(|v| v.as_str()));
    match field {
        Some(s) => s.to_owned(),
        None if input.is_null() => String::new(),
        None => input.to_string(),
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) const BASH_TOOL: &str = "Bash";

#[cfg(target_os = "macos")]
pub(crate) const QUEUED_LINE: &str =
    "queued: the agent has not read this yet · Ctrl+Enter interrupts and sends now";

#[cfg(not(target_os = "macos"))]
pub(crate) const QUEUED_LINE: &str =
    "queued: the agent has not read this yet · Ctrl+Enter again interrupts and sends it now";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Muted,
    Thinking,
    Error,
    Warn,
    Good,
    Bad,
    User,
    Ask,
    Answered,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Line {
        text: String,
        tone: Tone,
        indent: bool,
        cont: bool,
    },
    Md {
        segs: Vec<Seg>,
        tone: Tone,
        code: bool,
        cont: Option<usize>,
    },
    Fold {
        entry: usize,
        label: String,
        open: bool,
        tone: Tone,
    },
    Run {
        first: usize,
        label: String,
        open: bool,
        tone: Tone,
    },
    Tool {
        entry: usize,
        name: String,
        summary: String,
        took: String,
        started: Option<i64>,
        mark: &'static str,
        open: bool,
    },
    Diff(diff::Row),
    Gap,
    Card(Box<CardRow>),
    Pass {
        entry: usize,
        label: String,
        open: bool,
        undone: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CardRow {
    pub(crate) entry: usize,
    pub(crate) icon: Ui,
    pub(crate) title: String,
    pub(crate) model: Option<String>,
    pub(crate) steps: Option<String>,
    pub(crate) failed: Option<String>,
    pub(crate) state: CardState,
    pub(crate) background: Option<String>,
    pub(crate) open: bool,
    pub(crate) acts: bool,
}

pub(crate) const SLOT_COLS: usize = 2;
const ACT_COLS: usize = 16;
const TITLE_MIN: usize = 8;
const MODEL_MAX: usize = 24;

impl CardState {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

impl CardRow {
    pub(crate) fn parts(&self) -> Vec<&str> {
        let mut out = vec![self.title.as_str()];
        out.extend(self.model.as_deref());
        out.extend(self.steps.as_deref());
        out.extend(self.failed.as_deref());
        out.push(self.state.word());
        out.extend(self.background.as_deref());
        out
    }
}

pub(crate) fn card_icon(kind: &str) -> Ui {
    match kind {
        "Explore" => Ui::MagnifyingGlass,
        "Plan" => Ui::TreeStructure,
        _ => Ui::Robot,
    }
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    let keep: String = s.chars().take(n.saturating_sub(1)).collect();
    format!("{keep}…")
}

pub(crate) fn card_row(entry: usize, c: &Card, open: bool, cols: usize) -> CardRow {
    let n = c.step_count();
    let mut row = CardRow {
        entry,
        icon: if c.command.is_some() {
            Ui::Terminal
        } else {
            card_icon(&c.kind)
        },
        title: head_line(&c.description),
        model: c.model.as_ref().map(|m| format!(" {} ", cut(m, MODEL_MAX))),
        steps: (n > 0).then(|| format!("{n} step{}", if n == 1 { "" } else { "s" })),
        failed: (c.failed > 0).then(|| format!("{} failed", c.failed)),
        state: c.state,
        background: c.background.then(|| " background ".to_owned()),
        open,
        acts: c.stoppable(),
    };
    let acts = if row.acts { ACT_COLS } else { 0 };
    let room = |r: &CardRow| {
        let parts = r.parts();
        let others: usize = parts[1..].iter().map(|p| p.chars().count() + 1).sum();
        cols.saturating_sub(2 * SLOT_COLS + 4 + others + acts)
    };
    let want = row.title.chars().count().min(TITLE_MIN);
    for drop in [0, 1, 2] {
        if room(&row) >= want {
            break;
        }
        match drop {
            0 => row.background = None,
            1 => row.model = None,
            _ => row.steps = None,
        }
    }
    row.title = cut(&row.title, room(&row).max(1));
    row
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Laid {
    pub(crate) rows: Vec<Row>,
    pub(crate) diff_lines: Vec<String>,
    pub(crate) diff_paths: Vec<String>,
    pub(crate) starts: Vec<usize>,
    pub(crate) depth: Vec<usize>,
    pub(crate) blocks: Vec<(usize, String)>,
    pub(crate) bubbles: Vec<Bubble>,
    pub(crate) extra: Vec<(usize, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Mine,
    Model,
    Note(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bubble {
    pub(crate) first: usize,
    pub(crate) last: usize,
    pub(crate) side: Side,
    pub(crate) at: usize,
    pub(crate) width: usize,
}

pub(crate) const BUBBLE_PAD: usize = 1;
const BUBBLE_SHARE: usize = 72;

pub(crate) fn bubble_cols(side: Side, cols: usize) -> usize {
    let room = match side {
        Side::Mine | Side::Model => ((cols + 2 * draw::GUTTER_COLS) * BUBBLE_SHARE / 100).min(cols),
        Side::Note(_) => cols,
    };
    room.saturating_sub(2 * BUBBLE_PAD).max(8)
}

pub(crate) const LINE_PX: u16 = 20;
const ROW_PX: u16 = 24;
pub(crate) const EDGE_PX: u16 = 7;
const GAP_PX: u16 = 8;
const GAP_MSGS_PX: u16 = 12;
pub(crate) const THOUGHT_LEAD: usize = 2;

pub(crate) const BODY_LINE_PX: u16 = 18;
pub(crate) const BODY_EDGE_PX: u16 = 9;
pub(crate) const BODY_PAD_PX: u16 = 10;

pub(crate) fn is_body(row: &Row) -> bool {
    matches!(row, Row::Line { indent: true, tone, .. } if *tone != Tone::Thinking)
}

pub(crate) fn body_edges(laid: &Laid, ix: usize) -> Option<(bool, bool)> {
    if !laid.rows.get(ix).is_some_and(is_body) {
        return None;
    }
    let first = ix == 0 || !laid.rows.get(ix - 1).is_some_and(is_body);
    let last = !laid.rows.get(ix + 1).is_some_and(is_body);
    Some((first, last))
}

fn extra(laid: &Laid) -> Vec<(usize, u16)> {
    let mut out = Vec::new();
    for (ix, row) in laid.rows.iter().enumerate() {
        if let Some((first, last)) = body_edges(laid, ix) {
            let h = BODY_LINE_PX + BODY_EDGE_PX * (u16::from(first) + u16::from(last));
            out.push((ix, h));
            continue;
        }
        let mut h = match row {
            Row::Fold { .. }
            | Row::Run { .. }
            | Row::Tool { .. }
            | Row::Pass { .. }
            | Row::Card(_) => ROW_PX,
            Row::Gap if ix > 0 => {
                let msgs = laid.bubble_of(ix - 1).is_some() && laid.bubble_of(ix + 1).is_some();
                if msgs { GAP_MSGS_PX } else { GAP_PX }
            }
            _ => LINE_PX,
        };
        if let Some(b) = laid.bubble_of(ix) {
            h += EDGE_PX * (u16::from(b.first == ix) + u16::from(b.last == ix));
        }
        if h != LINE_PX {
            out.push((ix, h));
        }
    }
    out
}

pub(crate) fn small(row: &Row) -> bool {
    matches!(
        row,
        Row::Fold { .. } | Row::Run { .. } | Row::Tool { .. } | Row::Pass { .. } | Row::Line { .. }
    )
}

pub(crate) fn pitch(l: crate::theme::Look) -> f32 {
    (l.row_h() * f32::from(LINE_PX) / f32::from(ROW_PX)).round()
}

pub(crate) fn scale(l: crate::theme::Look) -> f32 {
    pitch(l) / f32::from(LINE_PX)
}

pub(crate) fn extra_at(l: crate::theme::Look, laid: &Laid) -> Vec<(usize, f32)> {
    let k = scale(l);
    laid.extra
        .iter()
        .map(|(ix, h)| (*ix, f32::from(*h) * k))
        .collect()
}

pub(crate) fn height_of(l: crate::theme::Look, laid: &Laid, ix: usize) -> f32 {
    let base = laid
        .extra
        .binary_search_by_key(&ix, |e| e.0)
        .map_or(LINE_PX, |at| laid.extra[at].1);
    f32::from(base) * scale(l)
}

impl Laid {
    pub(crate) fn bubble_of(&self, ix: usize) -> Option<&Bubble> {
        let at = self.bubbles.partition_point(|b| b.last < ix);
        self.bubbles.get(at).filter(|b| b.first <= ix)
    }
}

impl Laid {
    pub(crate) fn depth_of(&self, ix: usize) -> usize {
        self.depth.get(ix).copied().unwrap_or(0)
    }

    pub(crate) fn anchor(&self, row: usize) -> Option<(usize, usize)> {
        self.starts
            .iter()
            .enumerate()
            .filter(|(_, s)| **s <= row)
            .max_by_key(|(e, s)| (**s, std::cmp::Reverse(*e)))
            .map(|(e, s)| (e, row - s))
    }

    pub(crate) fn row_of(&self, (entry, into): (usize, usize)) -> Option<usize> {
        let start = *self.starts.get(entry)?;
        let end = self
            .starts
            .iter()
            .filter(|s| **s > start)
            .min()
            .copied()
            .unwrap_or(self.rows.len());
        Some((start + into).min(end.saturating_sub(1)).max(start))
    }
}

pub(crate) fn wrap(text: &str, cols: usize) -> Vec<(String, bool)> {
    let cols = cols.max(8);
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r').replace('\t', "    ");
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            out.push((String::new(), false));
            continue;
        }
        let mut at = 0;
        while at < chars.len() {
            let end = (at + cols).min(chars.len());
            let cut = if end == chars.len() {
                end
            } else {
                chars[at..end]
                    .iter()
                    .rposition(|c| *c == ' ')
                    .map_or(end, |p| at + p + 1)
            };
            out.push((chars[at..cut].iter().collect(), at > 0));
            at = cut;
        }
    }
    out
}

fn capped(lines: Vec<(String, bool)>) -> Vec<(String, bool)> {
    let n = lines.len();
    if n <= BODY_LINES {
        return lines;
    }
    let mut kept: Vec<_> = lines.into_iter().take(BODY_LINES).collect();
    kept.push((format!("… {} more lines", n - BODY_LINES), false));
    kept
}

fn outcome(result: Option<&(String, bool)>) -> &'static str {
    match result {
        None => "…",
        Some((_, false)) => "✓",
        Some((_, true)) => "✗",
    }
}

pub(crate) fn seconds(ms: u64) -> String {
    format!("{}.{} s", ms / 1000, ms % 1000 / 100)
}

fn call_head(summary: &str, name: &str, cols: usize) -> String {
    let fixed = name.chars().count() + 1 + 6;
    cut(&head_line(summary), cols.saturating_sub(fixed).max(1))
}

fn head_line(text: &str) -> String {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let mut head = one_line(lines.next().unwrap_or_default());
    if lines.next().is_some() {
        head.push_str(" …");
    }
    head
}

fn flip(set: &mut HashSet<usize>, ix: usize) {
    if !set.remove(&ix) {
        set.insert(ix);
    }
}

fn command(e: &Entry) -> bool {
    matches!(e, Entry::Call { name, .. } if name != compact::NOTE_TOOL)
}

fn run_member(e: &Entry) -> bool {
    command(e) || matches!(e, Entry::Diff { .. })
}

fn run_span(entries: &[Arc<Entry>], ixs: &[usize]) -> usize {
    if !ixs.first().is_some_and(|i| command(&entries[*i])) {
        return 0;
    }
    let span = ixs.iter().take_while(|i| run_member(&entries[**i])).count();
    let calls = ixs[..span]
        .iter()
        .filter(|i| command(&entries[**i]))
        .count();
    if calls < 2 { 0 } else { span }
}

fn run_label(members: &[&Entry]) -> (String, Tone) {
    let results: Vec<_> = members
        .iter()
        .filter_map(|e| match e {
            Entry::Call { result, .. } => Some(result.as_ref()),
            _ => None,
        })
        .collect();
    let calls = results.len();
    let (mut pending, mut failed) = (false, false);
    for r in results {
        pending |= r.is_none();
        failed |= matches!(r, Some((_, true)));
    }
    let mark = if failed {
        "✗"
    } else if pending {
        "…"
    } else {
        "✓"
    };
    let tone = if failed { Tone::Error } else { Tone::Muted };
    (format!("{calls} commands  {mark}"), tone)
}

pub(crate) fn layout(entries: &[Arc<Entry>], open: &Open, cols: usize) -> Laid {
    layout_fit(entries, open, cols, None)
}

fn turn_over(entries: &[Arc<Entry>], top: &[usize]) -> bool {
    top.iter()
        .rev()
        .take_while(|ix| !matches!(&*entries[**ix], Entry::User(_)))
        .any(|ix| matches!(&*entries[*ix], Entry::Done { .. }))
}

pub(crate) fn layout_fit(
    entries: &[Arc<Entry>],
    open: &Open,
    cols: usize,
    fit: Option<prose::Fit>,
) -> Laid {
    let inner: HashSet<usize> = entries
        .iter()
        .filter_map(|e| match &**e {
            Entry::Child(c) => Some(c.children.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    let mut lay = Lay {
        entries,
        open,
        cols,
        last_msg: None,
        asked: Vec::new(),
        fit,
        out: Laid {
            starts: vec![0; entries.len()],
            ..Laid::default()
        },
    };
    let top: Vec<usize> = (0..entries.len())
        .filter(|ix| !inner.contains(ix))
        .collect();
    lay.top(&top);
    if turn_over(entries, &top) {
        lay.gateway();
    } else {
        let end = lay.out.rows.len().saturating_sub(1);
        for ix in std::mem::take(&mut lay.asked) {
            lay.out.starts[ix] = end;
        }
    }
    lay.out.extra = extra(&lay.out);
    lay.out
}

struct Lay<'a> {
    entries: &'a [Arc<Entry>],
    open: &'a Open,
    cols: usize,
    last_msg: Option<bool>,
    asked: Vec<usize>,
    fit: Option<prose::Fit>,
    out: Laid,
}

impl Lay<'_> {
    fn top(&mut self, top: &[usize]) {
        let plan = compact::plan(self.entries, top);
        let hidden: HashSet<usize> = plan
            .iter()
            .filter(|f| !self.open.full.contains(&f.head))
            .flat_map(|f| f.work.iter().filter(|ix| !f.keep.contains(ix)))
            .copied()
            .collect();
        let mut counter = 0;
        for &ix in top {
            if matches!(&*self.entries[ix], Entry::User(_)) {
                self.gateway();
            }
            if let Some(f) = plan.iter().find(|f| f.head == ix) {
                counter = self.counter(f);
            }
            if hidden.contains(&ix) {
                self.out.starts[ix] = counter;
                continue;
            }
            self.entry(ix, 0);
        }
    }

    fn counter(&mut self, f: &compact::Fold) -> usize {
        self.sep(false);
        let at = self.out.rows.len();
        let spans = f.work.iter().filter_map(|ix| self.open.spans.get(ix));
        let from = spans.clone().map(|s| s.0).min();
        let to = spans.map(|s| s.1).max();
        let took = from
            .zip(to)
            .and_then(|(a, b)| u64::try_from(b - a).ok())
            .map(|ms| format!(" · {}", seconds(ms)))
            .unwrap_or_default();
        self.out.rows.push(Row::Run {
            first: f.head,
            label: format!("{}{took}", f.summary),
            open: self.open.full.contains(&f.head),
            tone: Tone::Muted,
        });
        self.out.depth.push(0);
        at
    }

    fn sep(&mut self, msg: bool) {
        let after = self.last_msg.replace(msg);
        if after.is_some_and(|prev| prev || msg) && !self.out.rows.is_empty() {
            self.out.rows.push(Row::Gap);
            self.out.depth.push(0);
        }
    }

    fn work_cols(&self, cols: usize) -> usize {
        self.fit.as_ref().map_or(cols, |f| f.small_cols(cols))
    }

    fn gateway(&mut self) {
        let asked = std::mem::take(&mut self.asked);
        let Some(&first) = asked.first() else {
            return;
        };
        let reqs: Vec<&Request> = asked
            .iter()
            .filter_map(|ix| match &*self.entries[*ix] {
                Entry::Request(r) => Some(&**r),
                _ => None,
            })
            .collect();
        self.sep(false);
        let head = self.out.rows.len();
        let open = self.open.gates.contains(&first);
        self.out.rows.push(Row::Run {
            first,
            label: gate::turn_label(&reqs),
            open,
            tone: Tone::Muted,
        });
        self.out.depth.push(0);
        for &ix in &asked {
            self.out.starts[ix] = head;
        }
        if !open {
            return;
        }
        let cols = self.work_cols(self.cols.saturating_sub(NEST_COLS));
        for &ix in &asked {
            let Entry::Request(r) = &*self.entries[ix] else {
                continue;
            };
            self.out.starts[ix] = self.out.rows.len();
            let unfolded = self.open.entries.contains(&ix);
            let rows = &mut self.out.rows;
            rows.push(Row::Fold {
                entry: ix,
                label: r.label(),
                open: unfolded,
                tone: Tone::Muted,
            });
            if unfolded {
                gate_body(rows, &r.gate, cols);
            }
            self.out.depth.resize(self.out.rows.len(), 1);
        }
    }

    fn bubble(&mut self, from: usize, side: Side) {
        let Some(last) = self.out.rows.len().checked_sub(1).filter(|l| *l >= from) else {
            return;
        };
        let width = match side {
            Side::Note(_) => self.cols,
            Side::Mine | Side::Model => {
                let longest = (from..=last).map(|r| self.row_cols(r)).max().unwrap_or(0);
                (longest + 2 * BUBBLE_PAD).min(self.cols)
            }
        };
        let at = match side {
            Side::Model | Side::Note(_) => 0,
            Side::Mine => self.cols - width,
        };
        self.out.bubbles.push(Bubble {
            first: from,
            last,
            side,
            at,
            width,
        });
    }

    fn row_cols(&self, r: usize) -> usize {
        match (&self.fit, self.out.rows.get(r)) {
            (Some(fit), Some(row @ Row::Md { segs, .. })) if prose::prose(row) => {
                fit.cols(prose::x_of(fit, segs, usize::MAX))
            }
            _ => row_text(&self.out, r).chars().count(),
        }
    }

    fn prose(&self, text: &str, tone: Tone, indent: usize, cols: usize) -> Vec<Row> {
        md::rows_fit(text, tone, indent, cols, self.fit.as_ref())
    }

    fn said_by_me(&mut self, text: &str, cols: usize) {
        let seg = [Seg {
            text: text.to_owned(),
            ..Seg::default()
        }];
        let lines = match &self.fit {
            Some(fit) => md::wrap_fit(&seg, fit, fit.px(cols)),
            None => md::wrap_segs(&seg, cols),
        };
        for (segs, cont) in lines {
            self.out.rows.push(Row::Md {
                segs,
                tone: Tone::User,
                code: false,
                cont: cont.then_some(0),
            });
        }
    }

    fn list(&mut self, ixs: &[usize], depth: usize) {
        let mut at = 0;
        while at < ixs.len() {
            let n = run_span(self.entries, &ixs[at..]);
            if n == 0 {
                self.entry(ixs[at], depth);
                at += 1;
                continue;
            }
            self.run(&ixs[at..at + n], depth);
            at += n;
        }
    }

    fn run(&mut self, calls: &[usize], depth: usize) {
        if depth == 0 {
            self.sep(false);
        }
        let head = self.out.rows.len();
        let first = calls[0];
        let open = !self.open.shut_runs.contains(&first);
        let entries: Vec<&Entry> = calls.iter().map(|ix| &*self.entries[*ix]).collect();
        let (label, tone) = run_label(&entries);
        self.out.rows.push(Row::Run {
            first,
            label,
            open,
            tone,
        });
        self.out.depth.push(depth);
        for &ix in calls {
            if open {
                self.entry(ix, depth + 1);
            } else {
                self.out.starts[ix] = head;
            }
        }
        self.out.starts[first] = head;
    }

    fn lines(&mut self, text: &str, tone: Tone, indent: bool, cols: usize) {
        for (line, cont) in wrap(text, cols.saturating_sub(if indent { 4 } else { 0 })) {
            self.out.rows.push(Row::Line {
                text: line,
                tone,
                indent,
                cont,
            });
        }
    }

    fn entry(&mut self, ix: usize, depth: usize) {
        let entries = self.entries;
        let e = &entries[ix];
        if depth == 0 && matches!(&**e, Entry::Request(_)) {
            self.asked.push(ix);
            return;
        }
        let cols = self.cols.saturating_sub(depth * NEST_COLS);
        let silent = match &**e {
            Entry::Cost(_) => true,
            Entry::Done { text, .. } => text.trim().is_empty() || said(&entries[..ix], text),
            _ => false,
        };
        let msg = match &**e {
            Entry::User(_) | Entry::Text(_) | Entry::Done { .. } => true,
            Entry::Call { name, .. } => name == compact::NOTE_TOOL,
            _ => false,
        };
        if !silent && depth == 0 {
            self.sep(msg);
        }
        self.out.starts[ix] = self.out.rows.len();
        let thought = matches!(&**e, Entry::Thinking(_)) && !self.open.shut_thoughts.contains(&ix);
        let unfolded = thought || self.open.entries.contains(&ix);
        let room = self.work_cols(cols);
        let rows = &mut self.out.rows;
        match &**e {
            Entry::Text(t) if depth == 0 => {
                let r = self.prose(t, Tone::Plain, 0, bubble_cols(Side::Model, cols));
                self.out.rows.extend(r);
            }
            Entry::Text(t) => {
                let r = self.prose(t, Tone::Plain, 0, cols);
                self.out.rows.extend(r);
            }
            Entry::User(t) => {
                self.said_by_me(t, bubble_cols(Side::Mine, cols));
                if self.open.queued.contains(&ix) {
                    self.out.rows.push(Row::Line {
                        text: QUEUED_LINE.to_owned(),
                        tone: Tone::Muted,
                        indent: false,
                        cont: false,
                    });
                }
            }
            Entry::Thinking(t) if t.trim().is_empty() => rows.push(Row::Line {
                text: HIDDEN_THINKING.to_owned(),
                tone: Tone::Thinking,
                indent: false,
                cont: false,
            }),
            Entry::Thinking(t) => {
                let room = room.saturating_sub(THOUGHT_LEAD);
                let mut lines = if unfolded {
                    wrap(t.trim(), room)
                } else {
                    vec![(cut(&one_line(t), room), false)]
                }
                .into_iter();
                let (first, _) = lines.next().unwrap_or_default();
                rows.push(Row::Fold {
                    entry: ix,
                    label: first,
                    open: unfolded,
                    tone: Tone::Thinking,
                });
                for (text, cont) in lines {
                    rows.push(Row::Line {
                        text,
                        tone: Tone::Thinking,
                        indent: true,
                        cont,
                    });
                }
            }
            Entry::Call {
                name,
                input,
                result,
                ..
            } if depth == 0 && name == compact::NOTE_TOOL => {
                let card = note::card(
                    input,
                    result.as_ref(),
                    bubble_cols(Side::Note(0), cols),
                    self.fit.as_ref(),
                );
                rows.extend(card.rows);
                self.out.depth.resize(self.out.rows.len(), depth);
                self.bubble(self.out.starts[ix], Side::Note(card.tone));
                return;
            }
            Entry::Call {
                name,
                input,
                summary,
                result,
            } => {
                rows.push(Row::Tool {
                    entry: ix,
                    name: name.clone(),
                    summary: call_head(summary, name, room),
                    took: self
                        .open
                        .took
                        .get(&ix)
                        .map_or_else(String::new, |ms| seconds(*ms)),
                    started: result
                        .is_none()
                        .then(|| self.open.started.get(&ix).copied())
                        .flatten(),
                    mark: outcome(result.as_ref()),
                    open: unfolded,
                });
                if unfolded {
                    body(rows, input, Tone::Muted, room);
                    if let Some((content, err)) = result {
                        let tone = if *err { Tone::Error } else { Tone::Plain };
                        body(rows, content, tone, room);
                    }
                }
            }
            Entry::Result { content, is_error } => {
                let tone = if *is_error { Tone::Error } else { Tone::Plain };
                body(rows, content, tone, room);
            }
            Entry::Diff { path, hunks } => diff_rows(&mut self.out, path, hunks),
            Entry::Cost(_) => {}
            Entry::Done { text, .. } => {
                if !silent {
                    let cols = if depth == 0 {
                        bubble_cols(Side::Model, cols)
                    } else {
                        cols
                    };
                    let r = self.prose(text, Tone::Plain, 0, cols);
                    self.out.rows.extend(r);
                }
            }
            Entry::Error(m) => self.lines(m, Tone::Error, false, room),
            Entry::Warning(m) => self.lines(&format!("⚠ {m}"), Tone::Warn, false, room),
            Entry::Note(m) => self.lines(m, Tone::Muted, false, room),
            Entry::Ask {
                answer: Some(said),
                tool,
                summary,
                input,
                ..
            } => {
                rows.push(Row::Fold {
                    entry: ix,
                    label: format!("{ANSWERED}{said}"),
                    open: unfolded,
                    tone: Tone::Answered,
                });
                if unfolded {
                    let head = format!("{tool}: {summary}");
                    body(rows, &head, Tone::Muted, room);
                    body(rows, input, Tone::Muted, room);
                }
            }
            Entry::Ask {
                tool,
                summary,
                input,
                description,
                state,
                ..
            } => {
                let head = format!("{tool} asks for permission: {summary}");
                self.lines(&head, Tone::Ask, false, room);
                let rows = &mut self.out.rows;
                if !description.trim().is_empty() {
                    body(rows, description, Tone::Muted, room);
                }
                body(rows, input, Tone::Muted, room);
                let (line, tone) = state.line();
                self.lines(line, tone, false, room);
            }
            Entry::Request(r) => {
                rows.push(Row::Fold {
                    entry: ix,
                    label: r.label(),
                    open: unfolded,
                    tone: Tone::Muted,
                });
                if unfolded {
                    gate_body(rows, &r.gate, room);
                }
            }
            Entry::Child(c) => return self.card(ix, c, unfolded, depth),
            Entry::Pass { pass, undone } => {
                let summary = crate::views::memory::pass::summary(pass);
                rows.push(Row::Pass {
                    entry: ix,
                    label: if *undone {
                        format!("{summary} · {}", crate::views::memory::pass::UNDONE)
                    } else {
                        summary
                    },
                    open: unfolded,
                    undone: *undone,
                });
                if unfolded {
                    for line in crate::views::memory::pass::lines(pass) {
                        rows.extend(note::pass_line(&line, cols, self.fit.as_ref()));
                    }
                }
            }
        }
        if matches!(&**e, Entry::Text(_) | Entry::Done { .. }) {
            self.blocks_from(self.out.starts[ix]);
        }
        self.out.depth.resize(self.out.rows.len(), depth);
        if depth == 0 && !silent {
            match &**e {
                Entry::User(_) => self.bubble(self.out.starts[ix], Side::Mine),
                Entry::Text(_) | Entry::Done { .. } => {
                    self.bubble(self.out.starts[ix], Side::Model);
                }
                _ => {}
            }
        }
    }

    fn blocks_from(&mut self, from: usize) {
        let mut open: Option<(usize, String)> = None;
        for r in from..self.out.rows.len() {
            let Row::Md {
                segs,
                code: true,
                cont,
                ..
            } = &self.out.rows[r]
            else {
                self.out.blocks.extend(open.take());
                continue;
            };
            let line: String = segs.iter().map(|s| s.text.as_str()).collect();
            match (&mut open, cont) {
                (Some((_, text)), Some(lead)) => text.extend(line.chars().skip(*lead)),
                (Some((_, text)), None) => {
                    text.push('\n');
                    text.push_str(&line);
                }
                (None, _) => open = Some((r, line)),
            }
        }
        self.out.blocks.extend(open);
    }

    fn card(&mut self, ix: usize, c: &Card, open: bool, depth: usize) {
        let cols = self.cols.saturating_sub(depth * NEST_COLS);
        let row = card_row(ix, c, open, cols);
        self.out.rows.push(Row::Card(Box::new(row)));
        self.out.depth.resize(self.out.rows.len(), depth);
        if !open {
            let at = self.out.starts[ix];
            self.hide(c, at);
            return;
        }
        self.list(&c.children, depth + 1);
        if c.state == CardState::Running {
            let step = c
                .last_tool
                .as_ref()
                .map_or_else(|| "Running".to_owned(), |t| format!("Running {t}"));
            let cols = cols.saturating_sub(NEST_COLS);
            self.out.rows.push(Row::Line {
                text: cut(&step, cols.max(1)),
                tone: Tone::Muted,
                indent: false,
                cont: false,
            });
            self.out.depth.resize(self.out.rows.len(), depth + 1);
        }
    }

    fn hide(&mut self, c: &Card, at: usize) {
        for &child in &c.children {
            self.out.starts[child] = at;
            if let Entry::Child(inner) = &*self.entries[child] {
                self.hide(inner, at);
            }
        }
    }
}

fn said(before: &[Arc<Entry>], text: &str) -> bool {
    before
        .iter()
        .rev()
        .take_while(|e| !matches!(***e, Entry::User(_)))
        .any(|e| matches!(&**e, Entry::Text(t) if t == text))
}

fn gate_body(rows: &mut Vec<Row>, g: &Gate, cols: usize) {
    match g {
        Gate::Pending => body(rows, gate::PENDING, Tone::Muted, cols),
        Gate::Missing => body(rows, gate::MISSING, Tone::Muted, cols),
        Gate::Unread(why) => body(rows, &format!("{}: {why}", gate::UNREAD), Tone::Error, cols),
        Gate::Seen { masked, body: sent } => {
            for m in masked {
                body(rows, &format!("masked: {m}"), Tone::Ask, cols);
            }
            body(rows, sent, Tone::Plain, cols);
        }
    }
}

fn body(rows: &mut Vec<Row>, text: &str, tone: Tone, cols: usize) {
    for (line, cont) in capped(wrap(text, cols.saturating_sub(THOUGHT_LEAD))) {
        rows.push(Row::Line {
            text: line,
            tone,
            indent: true,
            cont,
        });
    }
}

fn diff_rows(out: &mut Laid, path: &str, hunks: &[Hunk]) {
    let file = out.diff_paths.len();
    out.diff_paths.push(path.to_owned());
    let (mut added, mut removed) = (0u32, 0u32);
    let header = out.rows.len();
    out.rows.push(Row::Gap);
    for (h, hunk) in hunks.iter().enumerate() {
        if h > 0 {
            out.rows.push(Row::Diff(diff::Row::Rule));
        }
        let (mut old, mut new) = (hunk.old_start, hunk.new_start);
        for raw in &hunk.lines {
            let (kind, text) = match raw.chars().next() {
                Some('+') => (LineKind::Added, &raw[1..]),
                Some('-') => (LineKind::Removed, &raw[1..]),
                Some(' ') => (LineKind::Context, &raw[1..]),
                _ => (LineKind::Context, raw.as_str()),
            };
            let no = |n: u64| u32::try_from(n).ok();
            let (o, n) = match kind {
                LineKind::Added => (None, no(new)),
                LineKind::Removed => (no(old), None),
                LineKind::Context => (no(old), no(new)),
            };
            match kind {
                LineKind::Added => {
                    added += 1;
                    new += 1;
                }
                LineKind::Removed => {
                    removed += 1;
                    old += 1;
                }
                LineKind::Context => {
                    old += 1;
                    new += 1;
                }
            }
            out.rows.push(Row::Diff(diff::Row::Line {
                kind,
                old: o,
                new: n,
                line: out.diff_lines.len(),
            }));
            out.diff_lines.push(diff::display(text));
        }
    }
    out.rows[header] = Row::Diff(diff::Row::FileHeader {
        file,
        added,
        removed,
    });
}

pub(crate) type Caret = (usize, usize);

pub(crate) fn row_text(laid: &Laid, ix: usize) -> String {
    match laid.rows.get(ix) {
        Some(Row::Line { text, .. }) => text.clone(),
        Some(Row::Md { segs, .. }) => segs.iter().map(|s| s.text.as_str()).collect(),
        Some(
            Row::Fold { label, open, .. }
            | Row::Run { label, open, .. }
            | Row::Pass { label, open, .. },
        ) => {
            format!("{} {label}", if *open { "▾" } else { "▸" })
        }
        Some(Row::Diff(diff::Row::FileHeader { file, .. })) => {
            laid.diff_paths.get(*file).cloned().unwrap_or_default()
        }
        Some(Row::Diff(diff::Row::Line { line, .. })) => {
            laid.diff_lines.get(*line).cloned().unwrap_or_default()
        }
        Some(Row::Tool {
            name,
            summary,
            mark,
            open,
            ..
        }) => {
            let fold = if *open { "▾" } else { "▸" };
            if summary.is_empty() {
                format!("{fold} {name}  {mark}")
            } else {
                format!("{fold} {name}  {summary}  {mark}")
            }
        }
        Some(Row::Card(c)) => c.parts().join(" "),
        Some(Row::Diff(_) | Row::Gap) | None => String::new(),
    }
}

fn cont_lead(laid: &Laid, ix: usize) -> Option<usize> {
    match laid.rows.get(ix) {
        Some(Row::Line { cont: true, .. }) => Some(0),
        Some(Row::Md { cont, .. }) => *cont,
        _ => None,
    }
}

pub(crate) fn selected_text(laid: &Laid, a: Caret, b: Caret) -> String {
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    let mut out = String::new();
    for r in start.0..=end.0.min(laid.rows.len().saturating_sub(1)) {
        let chars: Vec<char> = row_text(laid, r).chars().collect();
        let mut from = if r == start.0 { start.1 } else { 0 };
        if r > start.0 {
            if let Some(lead) = cont_lead(laid, r) {
                from = lead;
            } else {
                let kept = out.trim_end_matches(' ').len();
                out.truncate(kept);
                out.push('\n');
            }
        }
        let whole = matches!(laid.rows.get(r), Some(Row::Diff(_)));
        if whole {
            from = 0;
        }
        let to = if r == end.0 && !whole {
            end.1
        } else {
            chars.len()
        };
        let to = to.min(chars.len());
        out.extend(chars.get(from.min(to)..to).unwrap_or_default());
    }
    out
}

pub(crate) fn dollars(usd: f64) -> String {
    format!("${usd:.4}")
}

#[cfg(test)]
mod tests;
