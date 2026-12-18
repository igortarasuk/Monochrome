use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use iced::futures::{Stream, stream};
use mono_agents::approver::{Inbox, Note};
use mono_agents::audit::AuditStore;
use mono_agents::harness::models::ModelChoices;
use mono_agents::policy::Gatekeeper;
use mono_core::domain::SessionId;
use mono_core::events::{Bus, Event};

use crate::pool::Pool;
use crate::views::session::Shared;

pub(crate) type ModelCache = Arc<Mutex<Option<Result<ModelChoices, String>>>>;

pub(crate) type Reported = Arc<Mutex<Vec<String>>>;

pub(crate) type Approvals = Arc<Mutex<Option<Inbox>>>;

pub(crate) type Speech = Arc<Mutex<Option<String>>>;

#[derive(Clone, Debug, Default)]
pub struct AgentWiring {
    pub gate: Option<Arc<Gatekeeper>>,
    pub audit: Option<Arc<AuditStore>>,
    pub socket: Option<PathBuf>,
    pub home: mono_agents::harness::profiles::Home,
    pub(crate) models: ModelCache,
    pub(crate) approvals: Approvals,
    pub(crate) reported: Reported,
    pub(crate) vectors: Option<mono_agents::embed::index::IndexHandle>,
    pub(crate) db: Option<PathBuf>,
    pub(crate) diagnostics: Option<Arc<mono_core::diagnostics::DiagnosticsCache>>,
    pub(crate) launch: mono_core::environment::Launch,
    pub(crate) speech: Speech,
}

impl AgentWiring {
    pub(crate) fn speech(&self) -> Option<String> {
        self.speech
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_speech(&self, address: Option<String>) {
        *self.speech.lock().unwrap_or_else(PoisonError::into_inner) = address;
    }

    pub fn new(
        gate: Option<Arc<Gatekeeper>>,
        audit: Option<Arc<AuditStore>>,
        socket: Option<PathBuf>,
    ) -> Self {
        Self {
            gate,
            audit,
            socket,
            home: mono_agents::harness::profiles::Home::default(),
            models: ModelCache::default(),
            approvals: Approvals::default(),
            reported: Reported::default(),
            vectors: None,
            db: None,
            diagnostics: None,
            launch: mono_core::environment::Launch::default(),
            speech: Speech::default(),
        }
    }

    #[must_use]
    pub fn with_approvals(self, inbox: Inbox) -> Self {
        *self
            .approvals
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(inbox);
        self
    }

    #[must_use]
    pub fn with_db(mut self, db: Option<PathBuf>) -> Self {
        self.db = db;
        self
    }

    #[must_use]
    pub fn with_vectors(mut self, handle: mono_agents::embed::index::IndexHandle) -> Self {
        self.vectors = Some(handle);
        self
    }

    #[must_use]
    pub fn with_diagnostics(
        mut self,
        cache: Arc<mono_core::diagnostics::DiagnosticsCache>,
    ) -> Self {
        self.diagnostics = Some(cache);
        self
    }

    #[must_use]
    pub fn with_launch(mut self, launch: mono_core::environment::Launch) -> Self {
        self.launch = launch;
        self
    }

    #[must_use]
    pub fn with_home(mut self, home: mono_agents::harness::profiles::Home) -> Self {
        self.home = home;
        self
    }

    pub(crate) fn take_approvals(&self) -> Option<Inbox> {
        self.approvals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    pub(crate) fn cached_models(&self) -> Option<Result<ModelChoices, String>> {
        self.models
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn cache_models(&self, choices: Result<ModelChoices, String>) {
        *self.models.lock().unwrap_or_else(PoisonError::into_inner) = Some(choices);
    }
}

impl AgentWiring {
    pub(crate) fn note_model(&self, model: &str) {
        let mut seen = self.reported.lock().unwrap_or_else(PoisonError::into_inner);
        if !model.is_empty() && !seen.iter().any(|m| m == model) {
            seen.push(model.to_owned());
        }
    }

    pub(crate) fn reported_models(&self) -> Vec<String> {
        self.reported
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

pub(crate) fn approval_notes(wiring: &AgentWiring) -> impl Stream<Item = Shared<Note>> + use<> {
    notes(wiring.take_approvals())
}

fn notes(inbox: Option<Inbox>) -> impl Stream<Item = Shared<Note>> {
    stream::unfold(inbox, |inbox| async move {
        let mut inbox = inbox?;
        let note = inbox.recv().await?;
        Some((Shared::new(note), Some(inbox)))
    })
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Trust {
    pub(crate) gate: Option<Arc<Gatekeeper>>,
    pub(crate) audit: Option<Arc<AuditStore>>,
    pub(crate) git_path: OsString,
}

#[cfg(test)]
impl Trust {
    pub(crate) fn audited(audit: Option<Arc<AuditStore>>) -> Self {
        Self {
            audit,
            ..Self::default()
        }
    }
}

impl AgentWiring {
    pub(crate) fn trust(&self) -> Trust {
        Trust {
            gate: self.gate.clone(),
            audit: self.audit.clone(),
            git_path: self.launch.search_path(),
        }
    }

    pub(crate) fn index_vectors(&self) {
        if let Some(h) = &self.vectors {
            h.wake();
        }
    }

    pub(crate) fn publish_team(&self, pool: &Pool) {
        let Some(db) = self.db.clone() else {
            return;
        };
        let trust = self.trust();
        pool.detach(
            move || match crate::views::share::publish_team(Some(&db), &trust) {
                Ok(0) => {}
                Ok(n) => tracing::info!(n, "published to the team"),
                Err(e) => tracing::debug!("team publish skipped: {e}"),
            },
        );
    }
}

#[derive(Clone)]
pub(crate) struct Ties {
    pub(crate) wiring: AgentWiring,
    pub(crate) bus: Bus,
    pub(crate) pool: Pool,
}

impl Ties {
    pub(crate) fn ended(&self, id: SessionId) {
        self.bus.publish(Event::SessionEnded(id));
        self.learned();
    }

    pub(crate) fn learned(&self) {
        self.wiring.index_vectors();
        self.wiring.publish_team(&self.pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ended_session_is_announced_on_the_bus_it_was_given() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let ties = Ties {
            wiring: AgentWiring::default(),
            bus,
            pool: Pool::new(rt.handle().clone()),
        };
        let id = SessionId::new();
        ties.ended(id);
        assert!(crate::testing::heard(
            &mut rx,
            |e| matches!(e, Event::SessionEnded(s) if *s == id)
        ));
    }

    #[test]
    fn the_model_cache_is_shared_by_clones() {
        let w = AgentWiring::new(None, None, Some("/run/acme.sock".into()));
        assert_eq!(w.cached_models(), None);
        let other = w.clone();
        other.cache_models(Err("claude not found on PATH".into()));
        assert_eq!(
            w.cached_models(),
            Some(Err("claude not found on PATH".into()))
        );
    }

    #[test]
    fn reported_models_are_kept_once_each_and_shared_by_clones() {
        let w = AgentWiring::default();
        let other = w.clone();
        for m in [
            "claude-haiku-5-5",
            "",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
        ] {
            other.note_model(m);
        }
        assert_eq!(
            w.reported_models(),
            ["claude-haiku-5-5", "claude-sonnet-5-5"]
        );
    }

    #[test]
    fn the_inbox_is_taken_once_and_its_notes_become_messages() {
        use iced::futures::StreamExt;
        let (approver, inbox) = mono_agents::approver::Approver::new();
        let w = AgentWiring::default().with_approvals(inbox);
        let inbox = w.take_approvals();
        assert!(inbox.is_some() && w.take_approvals().is_none());
        let asker = std::thread::spawn(move || {
            let card = mono_agents::broker::Card {
                secret: "acme-token".into(),
                action: mono_core::domain::SecretAction::Run,
                argv: vec!["deploy".into()],
                env_var: Some("TOKEN".into()),
                as_file: false,
                shell: None,
                note: "acme deploys".into(),
                scope: Vec::new(),
                session: None,
                repo: None,
            };
            let wait = std::time::Duration::from_secs(10);
            mono_agents::broker::ApprovalSink::ask(&approver, &card, wait)
        });
        let mut notes = Box::pin(notes(inbox));
        let first = iced::futures::executor::block_on(notes.next()).unwrap();
        let Some(Note::Asked(p)) = first.take() else {
            panic!("a card first");
        };
        p.answer(true);
        let decided = asker.join().unwrap();
        assert_eq!(decided, mono_agents::broker::Decision::Approved);
        assert!(iced::futures::executor::block_on(notes.next()).is_none());
        let none = iced::futures::executor::block_on(Box::pin(super::notes(None)).next());
        assert!(none.is_none(), "no inbox, no notes");
    }
}
