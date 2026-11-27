use std::collections::{BTreeMap, BTreeSet};

use mono_core::memory::CoChange;

use crate::harness::SessionEvent;

const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
pub(crate) const TURN_FILES_MAX: usize = 12;

pub fn pairs(root: &str, events: &[SessionEvent]) -> BTreeMap<CoChange, u32> {
    let mut out = BTreeMap::new();
    let mut calls: BTreeMap<String, String> = BTreeMap::new();
    let mut turn: BTreeSet<String> = BTreeSet::new();
    for event in events {
        match event.inner() {
            SessionEvent::ToolCall { id, name, input } if EDIT_TOOLS.contains(&name.as_str()) => {
                let path = input["file_path"]
                    .as_str()
                    .or(input["notebook_path"].as_str());
                if let Some(p) = path.and_then(|p| relative(root, p)) {
                    calls.insert(id.clone(), p);
                }
            }
            SessionEvent::ToolResult { id, is_error, .. } => {
                if let Some(p) = calls.remove(id)
                    && !is_error
                {
                    turn.insert(p);
                }
            }
            SessionEvent::Done { .. } if event.parent().is_none() => {
                count(&mut out, &std::mem::take(&mut turn));
            }
            _ => {}
        }
    }
    count(&mut out, &turn);
    out
}

fn count(out: &mut BTreeMap<CoChange, u32>, files: &BTreeSet<String>) {
    if !(2..=TURN_FILES_MAX).contains(&files.len()) {
        return;
    }
    let list: Vec<&String> = files.iter().collect();
    for (i, a) in list.iter().enumerate() {
        for b in &list[i + 1..] {
            if let Some(p) = CoChange::of(a, b) {
                *out.entry(p).or_insert(0) += 1;
            }
        }
    }
}

pub(crate) fn relative(root: &str, path: &str) -> Option<String> {
    let rest = if path.starts_with('/') {
        path.strip_prefix(root.trim_end_matches('/'))?
            .strip_prefix('/')?
    } else {
        path
    };
    let parts: Vec<&str> = rest
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.is_empty() || parts.contains(&"..") {
        return None;
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests;
