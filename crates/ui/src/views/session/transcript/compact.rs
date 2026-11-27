use std::sync::Arc;

use mono_agents::transcript::{
    Block, Item, Notice, Options, Role, Tool, ToolKind, ToolStatus, foldable_work, group,
    work_summary,
};

use super::{AskState, CardState, Entry, said};

pub(crate) use mono_agents::ops::NOTE_WRITE_CALL as NOTE_TOOL;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fold {
    pub(crate) head: usize,
    pub(crate) work: Vec<usize>,
    pub(crate) keep: Vec<usize>,
    pub(crate) summary: String,
}

pub(crate) fn tool_kind(name: &str) -> ToolKind {
    match name {
        "Bash" | "BashOutput" | "KillShell" => ToolKind::Shell,
        "Read" => ToolKind::Read,
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Agent" | "Task" => ToolKind::Agent,
        "TodoWrite" => ToolKind::Tasks,
        _ => ToolKind::Other,
    }
}

fn status(result: Option<&(String, bool)>) -> ToolStatus {
    match result {
        None => ToolStatus::InProgress,
        Some((_, false)) => ToolStatus::Completed,
        Some((_, true)) => ToolStatus::Failed,
    }
}

pub(crate) fn item(entries: &[Arc<Entry>], ix: usize) -> Option<Item> {
    let id = ix.to_string();
    let tool = |kind, title: &str, status| {
        let mut it = Item::new(id.clone(), Role::Tool, "");
        it.tool = Some(Tool::new(kind, title, status));
        it
    };
    let it = match &*entries[ix] {
        Entry::User(t) => Item::new(id, Role::User, t.as_str()),
        Entry::Text(t) => Item::new(id, Role::Assistant, t.as_str()),
        Entry::Thinking(t) => Item::new(id, Role::Reasoning, t.as_str()),
        Entry::Call {
            name,
            summary,
            result,
            ..
        } => tool(
            tool_kind(name),
            &format!("{name} {summary}"),
            status(result.as_ref()),
        ),
        Entry::Result { is_error, .. } => tool(
            ToolKind::Other,
            "result",
            status(Some(&(String::new(), *is_error))),
        ),
        Entry::Diff { path, .. } => tool(ToolKind::Tasks, path, ToolStatus::Completed),
        Entry::Cost(_) | Entry::Request(_) | Entry::Pass { .. } => return None,
        Entry::Done { text, .. } => {
            if text.trim().is_empty() || said(&entries[..ix], text) {
                return None;
            }
            Item::new(id, Role::Assistant, text.as_str())
        }
        Entry::Error(m) => {
            let mut it = Item::new(id, Role::System, m.as_str());
            it.notice = Some(Notice::Error);
            it
        }
        Entry::Note(m) | Entry::Warning(m) => Item::new(id, Role::Approval, m.as_str()),
        Entry::Ask { state, .. } => {
            let mut it = Item::new(id, Role::Approval, "");
            it.awaiting_approval = *state == AskState::Waiting;
            it
        }
        Entry::Child(c) => {
            let s = match c.state {
                CardState::Running => ToolStatus::InProgress,
                CardState::Done => ToolStatus::Completed,
                CardState::Failed => ToolStatus::Failed,
            };
            let mut t = tool(ToolKind::Agent, &c.description, s);
            if let Some(tool) = t.tool.as_mut() {
                tool.background = c.background;
            }
            t
        }
    };
    Some(it)
}

pub(crate) fn plan(entries: &[Arc<Entry>], top: &[usize]) -> Vec<Fold> {
    let mut out = Vec::new();
    let mut start = 0;
    for at in 1..=top.len() {
        let next = top.get(at).map(|ix| &*entries[*ix]);
        let ends = next.is_none_or(|e| matches!(e, Entry::User(_)));
        if !ends {
            continue;
        }
        let list = &top[start..at];
        if matches!(&*entries[list[0]], Entry::User(_)) {
            let closed = next.is_some()
                || list
                    .iter()
                    .any(|ix| matches!(&*entries[*ix], Entry::Done { .. }));
            out.extend(turn(entries, list, closed));
        }
        start = at;
    }
    out
}

fn turn(entries: &[Arc<Entry>], list: &[usize], closed: bool) -> Option<Fold> {
    let mut at: Vec<usize> = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    for &ix in list {
        if let Some(it) = item(entries, ix) {
            at.push(ix);
            items.push(it);
        }
    }
    let blocks = group(&items, Options { settled: false });
    let (work, keep) = if closed {
        (
            answered_work(entries, list, (&at, &items, &blocks))?,
            Vec::new(),
        )
    } else {
        live_work(entries, list, (&at, &blocks))
    };
    let head = *work.first()?;
    if work.iter().all(|ix| keep.contains(ix)) {
        return None;
    }
    let seen: Vec<Item> = work
        .iter()
        .filter(|ix| !matches!(&*entries[**ix], Entry::Result { .. }))
        .filter_map(|ix| item(entries, *ix))
        .collect();
    Some(Fold {
        head,
        summary: work_summary(&seen),
        work,
        keep,
    })
}

fn answered_work(
    entries: &[Arc<Entry>],
    list: &[usize],
    (at, items, blocks): (&[usize], &[Item], &[Block]),
) -> Option<Vec<usize>> {
    let f = foldable_work(items, blocks)?;
    let opens = |b: &Block| match b {
        Block::Single(i) => at[*i],
        Block::Activity(v) | Block::Subagents(v) => at[v[0]],
    };
    let closes = |b: &Block| match b {
        Block::Single(i) => at[*i],
        Block::Activity(v) | Block::Subagents(v) => at[*v.last().unwrap_or(&0)],
    };
    Some(between(
        entries,
        list,
        (opens(&blocks[f.start]), closes(&blocks[f.end])),
    ))
}

fn between(entries: &[Arc<Entry>], list: &[usize], (head, end): (usize, usize)) -> Vec<usize> {
    let stop = list.iter().position(|ix| *ix == end).unwrap_or(0);
    let tail = list[stop + 1..]
        .iter()
        .take_while(|ix| matches!(&*entries[**ix], Entry::Diff { .. }))
        .count();
    list[..=stop + tail]
        .iter()
        .copied()
        .filter(|ix| *ix >= head && work_entry(&entries[*ix]))
        .collect()
}

fn live_work(
    entries: &[Arc<Entry>],
    list: &[usize],
    (at, blocks): (&[usize], &[Block]),
) -> (Vec<usize>, Vec<usize>) {
    let mut members = blocks.iter().flat_map(|b| match b {
        Block::Activity(v) => v.as_slice(),
        _ => &[],
    });
    let Some(first) = members.next().map(|i| at[*i]) else {
        return (Vec::new(), Vec::new());
    };
    let stop = members.next_back().map_or(first, |i| at[*i]);
    let work = between(entries, list, (first, stop));
    let mut keep: Vec<usize> = work
        .iter()
        .copied()
        .filter(|ix| matches!(&*entries[*ix], Entry::Call { result: None, .. }))
        .collect();
    if let Some(Block::Activity(v)) = blocks.last()
        && let Some(ix) = v
            .iter()
            .rev()
            .map(|i| at[*i])
            .find(|ix| matches!(&*entries[*ix], Entry::Thinking(t) if !t.trim().is_empty()))
    {
        keep.push(ix);
    }
    (work, keep)
}

fn work_entry(e: &Entry) -> bool {
    match e {
        Entry::Thinking(_) | Entry::Result { .. } | Entry::Diff { .. } => true,
        Entry::Call { name, .. } => name != NOTE_TOOL,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
