use std::collections::{HashMap, HashSet};

use mono_agents::forge::{Snapshot as Pipelines, Status};
use mono_core::domain::RepoId;

use crate::kit::avatar::State;
use crate::views::session::model::TabId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Permission {
    #[cfg(target_os = "macos")]
    Prompt,
    Granted,
    Denied,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Session { repo: RepoId, tab: TabId },
    Pipeline { repo: RepoId, number: u64 },
}

const SESSION_TAG: &str = "monochrome-session:";
const PIPELINE_TAG: &str = "monochrome-pipeline:";

impl Target {
    pub(crate) fn repo(self) -> RepoId {
        match self {
            Target::Session { repo, .. } | Target::Pipeline { repo, .. } => repo,
        }
    }

    pub(crate) fn tag(self, sequence: u64) -> String {
        match self {
            Target::Session { repo, tab } => format!("{SESSION_TAG}{}:{tab}:{sequence}", repo.0),
            Target::Pipeline { repo, number } => {
                format!("{PIPELINE_TAG}{}:{number}:{sequence}", repo.0)
            }
        }
    }

    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        let (rest, pipeline) = match tag.strip_prefix(SESSION_TAG) {
            Some(rest) => (rest, false),
            None => (tag.strip_prefix(PIPELINE_TAG)?, true),
        };
        let mut parts = rest.split(':');
        let repo = RepoId::parse(parts.next()?)?;
        let n: u64 = parts.next()?.parse().ok()?;
        parts.next()?.parse::<u64>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(if pipeline {
            Target::Pipeline { repo, number: n }
        } else {
            Target::Session { repo, tab: n }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Finished,
    Input,
    CiFailed,
}

#[derive(Debug, Default)]
pub(crate) struct Seen {
    last: HashMap<RepoId, (String, u64)>,
    live: HashSet<(RepoId, u64)>,
}

pub(crate) fn ci_failures(seen: &mut Seen, now: &Pipelines) -> Vec<Target> {
    let mut out = Vec::new();
    for (repo, (_, p)) in now {
        let key = (*repo, p.number);
        let watched = seen.live.contains(&key);
        let newer = seen
            .last
            .get(repo)
            .is_some_and(|(branch, number)| *branch == p.branch && p.number > *number);
        if p.status.active() {
            seen.live.insert(key);
        } else {
            seen.live.remove(&key);
        }
        if p.status == Status::Failed && (watched || newer) {
            out.push(Target::Pipeline {
                repo: *repo,
                number: p.number,
            });
        }
        seen.last.insert(*repo, (p.branch.clone(), p.number));
    }
    out.sort_by_key(|t| t.repo().0);
    out
}

fn asks(s: State) -> bool {
    matches!(s, State::Waiting | State::Question)
}

fn busy(s: State) -> bool {
    matches!(s, State::Working) || asks(s)
}

fn ended(s: State) -> bool {
    matches!(s, State::Done | State::Idle | State::Ended)
}

pub(crate) fn events(
    before: &HashMap<Target, State>,
    now: &[(Target, State)],
) -> Vec<(Target, Event)> {
    now.iter()
        .filter_map(|(t, s)| {
            let was = *before.get(t)?;
            if asks(*s) && !asks(was) {
                Some((*t, Event::Input))
            } else if ended(*s) && busy(was) {
                Some((*t, Event::Finished))
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn badge(now: &[(Target, State)]) -> usize {
    now.iter().filter(|(_, s)| asks(*s)).count()
}

pub(crate) fn banner(enabled: bool, focused: bool, visible: bool) -> bool {
    enabled && !(focused && visible)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Toast {
    pub(crate) target: Target,
    pub(crate) project: String,
    pub(crate) title: String,
    pub(crate) question: bool,
    pub(crate) label: String,
    pub(crate) run: u64,
    pub(crate) request_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) target: Target,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) at: i64,
    pub(crate) read: bool,
}

pub(crate) const FEED_MAX: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Feed {
    items: std::collections::VecDeque<Item>,
}

impl Feed {
    pub(crate) fn push(&mut self, item: Item) {
        self.items.push_front(item);
        self.items.truncate(FEED_MAX);
    }

    pub(crate) fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter()
    }

    pub(crate) fn unread(&self) -> usize {
        self.items.iter().filter(|i| !i.read).count()
    }

    pub(crate) fn read(&mut self, ix: usize) -> Option<Target> {
        let item = self.items.get_mut(ix)?;
        item.read = true;
        Some(item.target)
    }

    pub(crate) fn read_all(&mut self) {
        for i in &mut self.items {
            i.read = true;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.items.clear();
    }
}

pub(crate) fn ago(secs: i64) -> String {
    match secs.max(0) {
        s if s < 60 => "now".into(),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86_400),
    }
}

const BODY_MAX: usize = 240;

pub(crate) fn clip_body(text: &str) -> String {
    let mut paragraph = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !paragraph.is_empty() {
                break;
            }
        } else {
            paragraph.extend(line.split_whitespace());
        }
    }
    let body = paragraph.join(" ");
    if body.encode_utf16().count() <= BODY_MAX {
        return body;
    }
    let mut used = 0;
    let mut clipped = String::new();
    for c in body.chars() {
        used += c.len_utf16();
        if used >= BODY_MAX {
            break;
        }
        clipped.push(c);
    }
    clipped.push('…');
    clipped
}

#[cfg(test)]
mod tests;
