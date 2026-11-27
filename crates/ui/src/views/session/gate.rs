use std::fmt::Write as _;
use std::time::{Duration, Instant};

use mono_agents::approver::{Asked, Note, Pending};
use mono_agents::broker::Card;
#[cfg(test)]
use mono_agents::broker::{ApprovalSink, Decision};
use mono_core::domain::SecretAction;

use super::Shared;
use super::model::{ApprovalCard, Detail, SessionModel, Tone, visible};

pub(crate) const UNSHOWN: &str =
    "An approval request was denied: no agent session was open to show it";
pub(crate) const SHELL_DETAIL: &str = "shell in argv: ";
pub(crate) const TOO_LATE: &str =
    "That answer came too late: the request had already been denied for no answer";

#[derive(Clone, Debug)]
pub(crate) struct GateAsk {
    pub(crate) id: u64,
    pub(crate) own: bool,
    pending: Shared<Pending>,
}

impl PartialEq for GateAsk {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for GateAsk {}

impl GateAsk {
    pub(crate) fn answer(&self, allow: bool) -> Option<bool> {
        self.pending.take().map(|p| p.answer(allow))
    }

    pub(crate) fn end_run(&self) {
        if let Some(p) = self.pending.take() {
            p.end_run();
        }
    }
}

pub(crate) fn card(run: u64, pending: Pending, elsewhere: bool) -> ApprovalCard {
    let Asked::Secret(c) = &pending.asked;
    let (mut title, input, note, mut lines) = secret(c);
    if elsewhere {
        let _ = write!(title, ", asked by {}", asker(&pending.asked));
    }
    lines.push(Detail::muted(deadline(pending.timeout)));
    ApprovalCard {
        run,
        request_id: format!("gate-{}", pending.id),
        tool: title.clone(),
        tool_name: String::new(),
        question: false,
        summary: title,
        input,
        cut: false,
        description: note,
        front_since: None,
        details: lines,
        gate: Some(GateAsk {
            id: pending.id,
            own: !elsewhere,
            pending: Shared::new(pending),
        }),
    }
}

fn secret(c: &Card) -> (String, String, String, Vec<Detail>) {
    let name = visible(&c.secret);
    let (title, input) = match c.action {
        SecretAction::Reveal => (
            format!("Reveal secret {name} to the agent"),
            "The value itself goes to the agent".to_owned(),
        ),
        _ => (
            format!("Run a command with secret {name}"),
            c.argv
                .iter()
                .map(|w| shell_word(w))
                .collect::<Vec<_>>()
                .join(" "),
        ),
    };
    let mut details = Vec::new();
    if let Some(var) = c.env_var.as_deref().map(visible) {
        details.push(Detail::muted(if c.as_file {
            format!("{var} gets the path of a private file holding it")
        } else {
            format!("{var} gets the value")
        }));
    }
    if let Some(word) = &c.shell {
        details.push(Detail {
            text: format!("{SHELL_DETAIL}{}", visible(word)),
            tone: Tone::Alert,
        });
    }
    details.push(Detail::muted(scope_of(c)));
    (title, input, c.note.clone(), details)
}

fn scope_of(c: &Card) -> String {
    let n = c.scope.len();
    let here = c.repo.is_some_and(|r| c.scope.contains(&r));
    match (n, here) {
        (0, _) => "Scope: every repository".to_owned(),
        (1, true) => "Scope: this repository".to_owned(),
        (_, true) => format!("Scope: this and {} more repositories", n - 1),
        (1, false) => "Scope: 1 other repository".to_owned(),
        (_, false) => format!("Scope: {n} other repositories"),
    }
}

fn asker(asked: &Asked) -> String {
    match asked.session() {
        Some(s) => {
            let id = s.0.simple().to_string();
            let tail = &id[id.len() - 8..];
            format!("another session …{tail}")
        }
        None => "no session".to_owned(),
    }
}

fn shell_word(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        return word.to_owned();
    }
    format!("'{}'", visible(word).replace('\'', "'\\''"))
}

pub(crate) type Page<'a> = (bool, &'a mut SessionModel);

pub(crate) fn deliver(note: Note, pages: &mut [Page<'_>], now: Instant) {
    let pending = match note {
        Note::Closed(id) => {
            let _ = pages.iter_mut().any(|(_, m)| m.close_gate(id, now));
            return;
        }
        Note::Asked(p) => *p,
    };
    for fallback in [false, true] {
        for (active, m) in pages.iter_mut() {
            if fallback && !*active {
                continue;
            }
            if let Some(target) = m.gate_target(&pending.asked, fallback) {
                m.offer(target, pending, now);
                return;
            }
        }
    }
    tracing::warn!("an approval card found no agent session to show it");
    pending.unshown();
    for (_, m) in pages.iter_mut().filter(|(active, _)| *active) {
        m.gate_notice = Some(UNSHOWN.to_owned());
    }
}

fn deadline(timeout: Duration) -> String {
    format!("Denied after {} s without an answer", timeout.as_secs())
}

#[cfg(test)]
pub(crate) fn asked(asked: Asked) -> (Pending, std::thread::JoinHandle<Decision>) {
    let (approver, mut inbox) = mono_agents::approver::Approver::new();
    let wait = Duration::from_secs(20);
    let Asked::Secret(c) = asked;
    let waiting = std::thread::spawn(move || ApprovalSink::ask(&approver, &c, wait));
    let Some(Note::Asked(p)) = inbox.blocking_recv() else {
        panic!("the approver sends the card first");
    };
    (*p, waiting)
}

#[cfg(test)]
mod tests;
