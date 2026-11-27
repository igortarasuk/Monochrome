use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use iced::futures::{Stream, stream};
use mono_agents::approver::{Inbox, Note};
use mono_agents::audit::AuditStore;
use mono_agents::harness::models::ModelChoices;
use mono_agents::policy::Gatekeeper;
use mono_core::events::{Bus, Event};

use crate::views::session::Shared;

pub(crate) type ModelCache = Arc<Mutex<Option<Result<ModelChoices, String>>>>;

pub(crate) type Reported = Arc<Mutex<Vec<String>>>;

pub(crate) type Approvals = Arc<Mutex<Option<Inbox>>>;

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
}

impl AgentWiring {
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

pub(crate) fn approval_notes() -> impl Stream<Item = Shared<Note>> {
    notes(current().take_approvals())
}

fn notes(inbox: Option<Inbox>) -> impl Stream<Item = Shared<Note>> {
    stream::unfold(inbox, |inbox| async move {
        let mut inbox = inbox?;
        let note = inbox.recv().await?;
        Some((Shared::new(note), Some(inbox)))
    })
}

static WIRING: OnceLock<AgentWiring> = OnceLock::new();
static BUS: OnceLock<Bus> = OnceLock::new();

pub(crate) fn install_bus(bus: Bus) {
    if BUS.set(bus).is_err() {
        tracing::warn!("bus installed twice; the first is kept");
    }
}

#[cfg(test)]
pub(crate) fn test_bus() -> Bus {
    BUS.get_or_init(Bus::new).clone()
}

#[cfg(test)]
pub(crate) fn heard(
    rx: &mut tokio::sync::broadcast::Receiver<Event>,
    want: impl Fn(&Event) -> bool,
) -> bool {
    use tokio::sync::broadcast::error::TryRecvError;
    loop {
        match rx.try_recv() {
            Ok(e) if want(&e) => return true,
            Ok(_) | Err(TryRecvError::Lagged(_)) => {}
            Err(_) => return false,
        }
    }
}

pub(crate) fn announce(e: Event) {
    if let Some(b) = BUS.get() {
        b.publish(e);
    }
}

pub(crate) fn install(w: AgentWiring) {
    if WIRING.set(w).is_err() {
        tracing::warn!("agent wiring installed twice; the first is kept");
    }
}

pub(crate) fn index_vectors() {
    if let Some(h) = current().vectors {
        h.wake();
    }
}

pub(crate) fn publish_team() {
    let Some(db) = current().db else {
        return;
    };
    std::thread::spawn(move || match crate::views::share::publish_team(Some(&db)) {
        Ok(0) => {}
        Ok(n) => tracing::info!(n, "published to the team"),
        Err(e) => tracing::debug!("team publish skipped: {e}"),
    });
}

pub(crate) fn current() -> AgentWiring {
    WIRING.get().cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announce_reaches_the_installed_bus_and_needs_none() {
        announce(Event::MonoRun(1));
        let mut rx = test_bus().subscribe();
        install_bus(Bus::new());
        let id = mono_core::domain::SessionId::new();
        announce(Event::SessionEnded(id));
        assert!(heard(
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
        assert!(current().gate.is_none(), "tests run without the app");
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

    #[test]
    fn the_wiring_is_installed_once_and_a_second_install_keeps_the_first() {
        install(AgentWiring::default());
        let second = AgentWiring::new(None, None, Some("/run/acme.sock".into()));
        install(second);
        assert_eq!(current().socket, None, "the first stays");
    }
}
