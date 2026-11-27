use super::markdown::{Piece, pieces};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Reasoning,
    Tool,
    Approval,
    System,
    Tasks,
    Plan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Error,
    Interrupt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Shell,
    Read,
    Edit,
    Agent,
    Tasks,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub kind: ToolKind,
    pub title: String,
    pub status: ToolStatus,
    pub has_preview: bool,
    pub background: bool,
}

impl Tool {
    pub fn new(kind: ToolKind, title: impl Into<String>, status: ToolStatus) -> Self {
        Self {
            kind,
            title: title.into(),
            status,
            has_preview: false,
            background: false,
        }
    }

    fn incomplete(&self) -> bool {
        matches!(self.status, ToolStatus::Pending | ToolStatus::InProgress)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub role: Role,
    pub text: String,
    pub streaming: bool,
    pub tool: Option<Tool>,
    pub awaiting_approval: bool,
    pub notice: Option<Notice>,
    pub interjection: bool,
    pub remote_control: bool,
}

impl Item {
    pub fn new(id: impl Into<String>, role: Role, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role,
            text: text.into(),
            streaming: false,
            tool: None,
            awaiting_approval: false,
            notice: None,
            interjection: false,
            remote_control: false,
        }
    }

    fn kind(&self) -> Option<ToolKind> {
        self.tool.as_ref().map(|t| t.kind)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Single(usize),
    Activity(Vec<usize>),
    Subagents(Vec<usize>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub settled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    pub start: usize,
    pub end: usize,
}

const INTERRUPT_TEXT: &str = "Turn interrupted when Monochrome quit.";
const TASK_NOTIFICATION: &str = "<task-notification";
const WEAK_TITLES: [&str; 5] = ["", "tool", "tool call", "call", "unknown"];

enum Class {
    Standalone,
    Work,
    Subagent,
}

fn hidden_tool(item: &Item) -> bool {
    let Some(tool) = &item.tool else {
        return false;
    };
    if tool.kind == ToolKind::Tasks {
        return true;
    }
    let weak = WEAK_TITLES.contains(&tool.title.trim().to_lowercase().as_str());
    tool.incomplete() && weak && !tool.has_preview
}

fn dropped(item: &Item) -> bool {
    let blank = item.text.trim().is_empty();
    let empty_prose = matches!(item.role, Role::Reasoning | Role::Assistant) && blank;
    let task_note = item.interjection && item.text.trim_start().starts_with(TASK_NOTIFICATION);
    empty_prose || task_note || hidden_tool(item)
}

fn is_notice(item: &Item) -> bool {
    item.notice.is_some() || item.text == INTERRUPT_TEXT
}

fn classify(item: &Item, settled: bool) -> Class {
    match item.role {
        Role::Reasoning => Class::Work,
        Role::Tool => match item.kind() {
            Some(ToolKind::Agent) if !item.awaiting_approval => {
                let failed = item
                    .tool
                    .as_ref()
                    .is_some_and(|t| t.status == ToolStatus::Failed);
                if settled && !failed {
                    Class::Work
                } else {
                    Class::Subagent
                }
            }
            Some(ToolKind::Edit) if item.awaiting_approval => Class::Standalone,
            _ => Class::Work,
        },
        Role::System => {
            let apart = is_notice(item) || item.remote_control;
            if apart || (item.interjection && !settled) {
                Class::Standalone
            } else {
                Class::Work
            }
        }
        Role::User | Role::Assistant | Role::Approval | Role::Tasks | Role::Plan => {
            Class::Standalone
        }
    }
}

pub fn group(items: &[Item], opts: Options) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if dropped(item) {
            continue;
        }
        match classify(item, opts.settled) {
            Class::Standalone => out.push(Block::Single(i)),
            Class::Work => match out.last_mut() {
                Some(Block::Activity(v)) => v.push(i),
                _ => out.push(Block::Activity(vec![i])),
            },
            Class::Subagent => match out.last_mut() {
                Some(Block::Subagents(v)) => v.push(i),
                _ => out.push(Block::Subagents(vec![i])),
            },
        }
    }
    out
}

fn is_prose(block: &Block, items: &[Item]) -> bool {
    matches!(block, Block::Single(i) if items[*i].role == Role::Assistant)
}

fn has_pending_approval(idx: &[usize], items: &[Item]) -> bool {
    idx.iter().any(|&i| items[i].awaiting_approval)
}

fn is_foldable(block: &Block, items: &[Item]) -> bool {
    match block {
        Block::Activity(v) => !has_pending_approval(v, items),
        Block::Subagents(_) => true,
        Block::Single(_) => is_prose(block, items),
    }
}

fn has_background_tool(idx: &[usize], items: &[Item]) -> bool {
    idx.iter()
        .any(|&i| items[i].tool.as_ref().is_some_and(|t| t.background))
}

pub fn foldable_work(items: &[Item], blocks: &[Block]) -> Option<Fold> {
    let mut seen_prose = false;
    let mut limit = blocks.len();
    for (i, b) in blocks.iter().enumerate() {
        if is_prose(b, items) {
            seen_prose = true;
        } else if let Block::Activity(v) = b
            && seen_prose
            && has_background_tool(v, items)
        {
            limit = i;
            break;
        }
    }
    let mut answered = false;
    let mut end = None;
    for i in (0..limit).rev() {
        let b = &blocks[i];
        if is_prose(b, items) {
            answered = true;
        } else if answered && matches!(b, Block::Activity(v) if !has_pending_approval(v, items)) {
            end = Some(i);
            break;
        }
    }
    let end = end?;
    let mut start = end;
    while start > 0 && is_foldable(&blocks[start - 1], items) {
        start -= 1;
    }
    Some(Fold { start, end })
}

pub fn folded_items(items: &[Item], blocks: &[Block], fold: Fold) -> Vec<usize> {
    let mut out = Vec::new();
    for b in &blocks[fold.start..=fold.end] {
        match b {
            Block::Activity(v) => out.extend(v),
            Block::Single(i) if is_prose(b, items) => out.push(*i),
            Block::Single(_) | Block::Subagents(_) => {}
        }
    }
    out
}

pub fn first_foldable_index(items: &[Item], blocks: &[Block]) -> Option<usize> {
    blocks.iter().position(|b| match b {
        Block::Activity(v) => !has_pending_approval(v, items),
        Block::Subagents(_) => true,
        Block::Single(_) => false,
    })
}

fn is_running(item: &Item) -> bool {
    match &item.tool {
        Some(t) => t.incomplete(),
        None => item.role == Role::Reasoning && item.streaming,
    }
}

pub fn activity_still_running<'a>(run: impl IntoIterator<Item = &'a Item>) -> bool {
    run.into_iter().any(|i| !dropped(i) && is_running(i))
}

fn phrase(n: usize, verb: &str, one: &str, many: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("{verb} a {one}")),
        _ => Some(format!("{verb} {n} {many}")),
    }
}

pub fn work_summary<'a>(run: impl IntoIterator<Item = &'a Item>) -> String {
    let (mut thought, mut statuses, mut notes) = (false, 0, 0);
    let (mut reads, mut edits, mut commands, mut agents, mut others) = (0, 0, 0, 0, 0);
    for item in run {
        match (item.kind(), item.role) {
            (Some(ToolKind::Read), _) => reads += 1,
            (Some(ToolKind::Edit), _) => edits += 1,
            (Some(ToolKind::Shell), _) => commands += 1,
            (Some(ToolKind::Agent), _) => agents += 1,
            (Some(ToolKind::Other), _) => others += 1,
            (None, Role::Reasoning) => thought = true,
            (None, Role::System) if item.interjection => notes += 1,
            (None, Role::System) => statuses += 1,
            (Some(ToolKind::Tasks) | None, _) => {}
        }
    }
    let mut parts: Vec<String> = Vec::new();
    if thought {
        parts.push("Thought".into());
    }
    parts.extend(phrase(reads, "Read", "file", "files"));
    parts.extend(phrase(edits, "Edited", "file", "files"));
    parts.extend(phrase(commands, "Ran", "command", "commands"));
    parts.extend(phrase(agents, "Ran", "subagent", "subagents"));
    parts.extend(phrase(others, "Used", "tool", "tools"));
    match notes {
        0 => {}
        1 => parts.push("1 note".into()),
        n => parts.push(format!("{n} notes")),
    }
    if !parts.is_empty() {
        parts.join(" · ")
    } else if statuses > 0 {
        "Status update".into()
    } else {
        "Activity".into()
    }
}

pub fn prose_summary(text: &str) -> String {
    let mut plain = String::new();
    for piece in pieces(text) {
        match piece {
            Piece::Prose(t) | Piece::Inline { text: t, .. } => plain.push_str(t),
            Piece::Fence { .. } => plain.push_str("\n\n"),
        }
    }
    let mut lines: Vec<&str> = Vec::new();
    for line in plain.lines() {
        if line.trim().is_empty() {
            if lines.is_empty() {
                continue;
            }
            break;
        }
        lines.push(strip_list_mark(line));
    }
    let joined = lines.join(" ");
    strip_emphasis(&strip_links(&joined)).trim().to_string()
}

fn strip_list_mark(line: &str) -> &str {
    let t = line.trim();
    for mark in ["- ", "* ", "+ ", "> "] {
        if let Some(rest) = t.strip_prefix(mark) {
            return rest.trim_start();
        }
    }
    let hashes = t.chars().take_while(|&c| c == '#').count();
    if hashes > 0
        && let Some(rest) = t[hashes..].strip_prefix(' ')
    {
        return rest.trim_start();
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let after = &t[digits..];
        if let Some(rest) = after
            .strip_prefix(". ")
            .or_else(|| after.strip_prefix(") "))
        {
            return rest.trim_start();
        }
    }
    t
}

fn strip_links(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|mid| {
            let url = &after[mid + 2..];
            url.find(')').map(|end| (&after[..mid], mid + 2 + end + 1))
        });
        match link {
            Some((label, used)) if !label.contains('[') => {
                out.push_str(&rest[..open]);
                out.push_str(label);
                rest = &after[used..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn strip_emphasis(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if !matches!(c, '*' | '_' | '~') {
            out.push(c);
            i += 1;
            continue;
        }
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        let before = i.checked_sub(1).map(|p| chars[p]);
        let after = chars.get(i + run).copied();
        let word = |x: Option<char>| x.is_some_and(char::is_alphanumeric);
        let edge = (!word(before) && word(after)) || (word(before) && !word(after));
        let marker = if c == '~' { run > 1 } else { run > 1 || edge };
        if !marker {
            out.extend(std::iter::repeat_n(c, run));
        }
        i += run;
    }
    out
}

#[cfg(test)]
mod tests;
