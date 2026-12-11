use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use mono_core::domain::SessionId;
use tokio::sync::mpsc as queue;

use crate::broker::{ApprovalSink, Card, Decision, PostCard};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Secret(Card),
    Post(PostCard),
}

impl Asked {
    pub fn session(&self) -> Option<SessionId> {
        match self {
            Asked::Secret(c) => c.session,
            Asked::Post(p) => p.session,
        }
    }
}

#[derive(Debug)]
pub struct Pending {
    pub id: u64,
    pub asked: Asked,
    pub timeout: Duration,
    reply: mpsc::SyncSender<Decision>,
}

impl Pending {
    pub fn answer(self, allow: bool) -> bool {
        let decision = if allow {
            Decision::Approved
        } else {
            Decision::Refused
        };
        self.reply.send(decision).is_ok()
    }

    pub fn answer_for_session(self) -> bool {
        self.reply.send(Decision::ApprovedForSession).is_ok()
    }

    pub fn unshown(self) {
        let _ = self.reply.send(Decision::Unshown);
    }

    pub fn end_run(self) {
        let _ = self.reply.send(Decision::RunEnded);
    }
}

#[derive(Debug)]
pub enum Note {
    Asked(Box<Pending>),
    Closed(u64),
}

pub type Inbox = queue::UnboundedReceiver<Note>;

#[derive(Debug)]
pub struct Approver {
    tx: queue::UnboundedSender<Note>,
    next: AtomicU64,
}

impl Approver {
    pub fn new() -> (Self, Inbox) {
        let (tx, rx) = queue::unbounded_channel();
        let next = AtomicU64::new(0);
        (Self { tx, next }, rx)
    }

    fn wait(&self, asked: Asked, timeout: Duration) -> Decision {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (reply, answer) = mpsc::sync_channel(1);
        let pending = Pending {
            id,
            asked,
            timeout,
            reply,
        };
        if self.tx.send(Note::Asked(Box::new(pending))).is_err() {
            return Decision::Unavailable;
        }
        match answer.recv_timeout(timeout) {
            Ok(decision) => decision,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(decision) = answer.try_recv() {
                    return decision;
                }
                drop(answer);
                let _ = self.tx.send(Note::Closed(id));
                Decision::TimedOut
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Decision::Closed,
        }
    }
}

impl ApprovalSink for Approver {
    fn ask(&self, card: &Card, timeout: Duration) -> Decision {
        self.wait(Asked::Secret(card.clone()), timeout)
    }

    fn ask_post(&self, card: &PostCard, timeout: Duration) -> Decision {
        self.wait(Asked::Post(card.clone()), timeout)
    }
}

#[cfg(test)]
mod tests;
