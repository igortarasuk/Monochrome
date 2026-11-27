use std::collections::HashMap;
use std::fmt::Write as _;

use mono_agents::policy::Gatekeeper;
use mono_core::redact::{Ctx, Rules, class};

use super::TabId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Finding {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) rule: String,
}

pub(crate) fn scan(rules: &Rules, text: &str) -> Vec<Finding> {
    rules
        .find(text, &Ctx::archive())
        .spans
        .into_iter()
        .filter(|s| s.class > 0)
        .map(|s| Finding {
            start: s.start,
            end: s.end,
            rule: s.rule,
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scanned {
    pub(crate) sent: String,
    pub(crate) found: Vec<Finding>,
}

pub(crate) fn sent(gate: Option<&Gatekeeper>, session: Option<&str>, text: &str) -> Scanned {
    let sent = gate.map_or_else(
        || text.to_owned(),
        |g| mono_agents::audit::sources::as_sent(g, session, text),
    );
    let found = scan(Rules::builtin(), &sent);
    Scanned { sent, found }
}

pub(crate) fn masked(text: &str, found: &[Finding]) -> String {
    replaced(text, found, |f| "*".repeat(class(f.end - f.start)))
}

pub(crate) const PREVIEW_AROUND: usize = 40;
pub(crate) const PREVIEW_SHOWN: usize = 6;

pub(crate) fn preview(text: &str, found: &[Finding]) -> String {
    let spans: Vec<&Finding> = found
        .iter()
        .filter(|f| f.start < f.end && f.end <= text.len())
        .collect();
    let mut out = String::new();
    let mut at = 0;
    for (n, f) in spans.iter().take(PREVIEW_SHOWN).enumerate() {
        if f.start < at {
            continue;
        }
        let lo = back(text, f.start, PREVIEW_AROUND).max(at);
        let next = spans.get(n + 1).map_or(text.len(), |g| g.start.max(f.end));
        let hi = ahead(text, f.end, PREVIEW_AROUND).min(next);
        if lo > at {
            out.push_str(if out.is_empty() { "… " } else { " … " });
        }
        out.push_str(&one_line(&text[lo..f.start]));
        out.push_str(&"*".repeat(class(f.end - f.start)));
        out.push_str(&one_line(&text[f.end..hi]));
        at = hi;
    }
    if at < text.len() {
        out.push_str(" …");
    }
    let more = spans.len().saturating_sub(PREVIEW_SHOWN);
    if more > 0 {
        let _ = write!(out, " (+{more} more)");
    }
    out
}

fn back(s: &str, from: usize, chars: usize) -> usize {
    s[..from]
        .char_indices()
        .rev()
        .nth(chars.saturating_sub(1))
        .map_or(0, |(i, _)| i)
}

fn ahead(s: &str, from: usize, chars: usize) -> usize {
    s[from..]
        .char_indices()
        .nth(chars)
        .map_or(s.len(), |(i, _)| from + i)
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn referenced(text: &str, found: &[Finding], names: &[String]) -> String {
    let values = distinct(text, found);
    replaced(text, found, |f| {
        let v = &text[f.start..f.end];
        let ix = values.iter().position(|d| *d == v).unwrap_or(0);
        format!("${}", names.get(ix).map_or("SECRET", String::as_str))
    })
}

pub(crate) fn distinct<'a>(text: &'a str, found: &[Finding]) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for f in found {
        let v = &text[f.start..f.end];
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

fn replaced(text: &str, found: &[Finding], with: impl Fn(&Finding) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for f in found {
        if f.start < at || f.end > text.len() {
            continue;
        }
        out.push_str(&text[at..f.start]);
        out.push_str(&with(f));
        at = f.end;
    }
    out.push_str(&text[at..]);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Guard {
    Scanning(String),
    Asking { text: String, found: Vec<Finding> },
    Storing { text: String, found: Vec<Finding> },
}

#[derive(Debug, Default)]
pub(crate) struct Guards {
    open: HashMap<TabId, Guard>,
    failed: HashMap<TabId, String>,
}

impl Guards {
    pub(crate) fn get(&self, id: TabId) -> Option<&Guard> {
        self.open.get(&id)
    }

    pub(crate) fn failure(&self, id: TabId) -> Option<&str> {
        self.failed.get(&id).map(String::as_str)
    }

    pub(crate) fn scan(&mut self, id: TabId, text: &str) -> bool {
        if self.open.contains_key(&id) {
            return false;
        }
        self.failed.remove(&id);
        self.open.insert(id, Guard::Scanning(text.to_owned()));
        true
    }

    pub(crate) fn scanned(&mut self, id: TabId, text: &str, s: Scanned) -> Option<String> {
        match self.open.get(&id) {
            Some(Guard::Scanning(t)) if t == text => {}
            _ => return None,
        }
        if s.found.is_empty() {
            self.open.remove(&id);
            return Some(s.sent);
        }
        self.open.insert(
            id,
            Guard::Asking {
                text: s.sent,
                found: s.found,
            },
        );
        None
    }

    pub(crate) fn send_masked(&mut self, id: TabId) -> Option<String> {
        match self.open.remove(&id) {
            Some(Guard::Asking { text, found }) => Some(masked(&text, &found)),
            Some(other) => {
                self.open.insert(id, other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn store(&mut self, id: TabId) -> Option<Vec<String>> {
        let Some(Guard::Asking { text, found }) = self.open.remove(&id) else {
            return None;
        };
        let values = distinct(&text, &found)
            .into_iter()
            .map(str::to_owned)
            .collect();
        self.open.insert(id, Guard::Storing { text, found });
        Some(values)
    }

    pub(crate) fn stored(
        &mut self,
        id: TabId,
        names: Result<Vec<String>, String>,
    ) -> Option<String> {
        let Some(Guard::Storing { text, found }) = self.open.remove(&id) else {
            return None;
        };
        match names {
            Ok(names) => Some(referenced(&text, &found, &names)),
            Err(e) => {
                self.failed.insert(id, e);
                self.open.insert(id, Guard::Asking { text, found });
                None
            }
        }
    }

    pub(crate) fn cancel(&mut self, id: TabId) {
        self.open.remove(&id);
        self.failed.remove(&id);
    }
}

#[cfg(test)]
mod tests;
