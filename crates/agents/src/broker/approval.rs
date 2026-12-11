use std::sync::mpsc;
use std::time::Duration;

use mono_core::domain::{RepoId, SecretAction, SessionId};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Card {
    pub secret: String,
    pub action: SecretAction,
    pub argv: Vec<String>,
    pub env_var: Option<String>,
    pub as_file: bool,
    pub shell: Option<String>,
    pub note: String,
    pub scope: Vec<RepoId>,
    pub session: Option<SessionId>,
    pub repo: Option<RepoId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approved,
    ApprovedForSession,
    Refused,
    TimedOut,
    Unavailable,
    Unshown,
    Closed,
    RunEnded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PostCard {
    pub service: String,
    pub place: String,
    pub text: String,
    pub session: Option<SessionId>,
}

pub trait ApprovalSink: Send + Sync {
    fn ask(&self, card: &Card, timeout: Duration) -> Decision;

    fn ask_post(&self, _card: &PostCard, _timeout: Duration) -> Decision {
        Decision::Unavailable
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DenySink;

impl ApprovalSink for DenySink {
    fn ask(&self, _card: &Card, _timeout: Duration) -> Decision {
        Decision::Unavailable
    }
}

#[derive(Debug)]
pub struct Ask {
    pub card: Card,
    reply: mpsc::SyncSender<bool>,
}

impl Ask {
    pub fn answer(self, approve: bool) {
        let _ = self.reply.send(approve);
    }
}

#[derive(Debug)]
pub struct ChannelSink {
    tx: mpsc::Sender<Ask>,
}

impl ChannelSink {
    pub fn new() -> (Self, mpsc::Receiver<Ask>) {
        let (tx, rx) = mpsc::channel();
        (Self { tx }, rx)
    }
}

impl ApprovalSink for ChannelSink {
    fn ask(&self, card: &Card, timeout: Duration) -> Decision {
        let (reply, answer) = mpsc::sync_channel(1);
        let ask = Ask {
            card: card.clone(),
            reply,
        };
        if self.tx.send(ask).is_err() {
            return Decision::Unavailable;
        }
        match answer.recv_timeout(timeout) {
            Ok(true) => Decision::Approved,
            Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => Decision::Refused,
            Err(mpsc::RecvTimeoutError::Timeout) => Decision::TimedOut,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(50);

    fn card() -> Card {
        Card {
            secret: "acme-token".into(),
            action: SecretAction::Run,
            argv: vec!["deploy".into()],
            env_var: Some("TOKEN".into()),
            as_file: false,
            shell: None,
            note: String::new(),
            scope: Vec::new(),
            session: None,
            repo: None,
        }
    }

    #[test]
    fn the_stub_sink_is_unavailable() {
        assert_eq!(DenySink.ask(&card(), SHORT), Decision::Unavailable);
    }

    #[test]
    fn a_channel_sink_passes_each_answer_back() {
        let (sink, mut rx) = ChannelSink::new();
        for (approve, want) in [(true, Decision::Approved), (false, Decision::Refused)] {
            let t = std::thread::spawn(move || {
                let ask = rx.recv().unwrap();
                assert_eq!(ask.card, card());
                ask.answer(approve);
                rx
            });
            assert_eq!(sink.ask(&card(), Duration::from_secs(10)), want);
            rx = t.join().unwrap();
        }
    }

    #[test]
    fn silence_times_out_a_dropped_card_refuses_and_no_reader_is_unavailable() {
        let (sink, rx) = ChannelSink::new();
        assert_eq!(sink.ask(&card(), SHORT), Decision::TimedOut);
        let t = std::thread::spawn(move || {
            drop(rx.recv().unwrap());
            drop(rx.recv().unwrap());
            rx
        });
        assert_eq!(
            sink.ask(&card(), Duration::from_secs(10)),
            Decision::Refused
        );
        drop(t.join().unwrap());
        assert_eq!(sink.ask(&card(), SHORT), Decision::Unavailable);
    }
}
