use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use mono_agents::harness::{Hunk, SessionEvent, Task, TaskChange, TaskStatus};

mod compact;
pub(crate) mod draw;
pub(crate) mod gate;
mod layout;
mod md;
pub(crate) mod note;
pub(crate) mod prose;
mod rows;
mod selection;

use self::layout::{command, run_member, run_span, said};
pub(crate) use self::layout::{layout, layout_fit, seconds};
use self::rows::cut;
pub(crate) use self::rows::{
    BODY_EDGE_PX, BODY_PAD_PX, BUBBLE_PAD, Bubble, CardRow, EDGE_PX, Laid, Row, SLOT_COLS, Side,
    THOUGHT_LEAD, Tone, body_edges, extra_at, height_of, is_body, pitch, scale, small,
};
#[cfg(test)]
pub(crate) use self::rows::{BODY_LINE_PX, bubble_cols, card_icon, card_row};
pub(crate) use self::selection::{Caret, row_text, selected_text};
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

fn flip(set: &mut HashSet<usize>, ix: usize) {
    if !set.remove(&ix) {
        set.insert(ix);
    }
}

pub(crate) fn dollars(usd: f64) -> String {
    format!("${usd:.4}")
}

#[cfg(test)]
mod tests;
