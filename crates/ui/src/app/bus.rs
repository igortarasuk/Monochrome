use std::hash::{Hash, Hasher};
use std::time::Instant;

use iced::Task;
use iced::futures::{Stream, stream};
use mono_core::events::{Bus, Event};
use tokio::sync::broadcast::error::RecvError;

use super::{App, Message, keyed};
use crate::views::repo::RepoView;
use crate::views::session::Shared;
use crate::wiring::AgentWiring;
use mono_agents::approver::Note;

#[derive(Clone)]
pub(super) struct BusHandle(pub(super) Bus);

impl Hash for BusHandle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "mono-core-bus".hash(state);
    }
}

/// The inbox of approval notes, taken once by the subscription that starts first.
#[derive(Clone)]
pub(super) struct ApprovalFeed(pub(super) AgentWiring);

impl Hash for ApprovalFeed {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "agent-approvals".hash(state);
    }
}

pub(super) fn approval_notes(feed: &ApprovalFeed) -> impl Stream<Item = Shared<Note>> + use<> {
    crate::wiring::approval_notes(&feed.0)
}

pub(super) fn bus_events(handle: &BusHandle) -> impl Stream<Item = Message> + use<> {
    stream::unfold(handle.0.subscribe(), |mut rx| async move {
        match rx.recv().await {
            Ok(event) => Some((Message::Bus(event), rx)),
            Err(RecvError::Lagged(n)) => Some((Message::BusLagged(n), rx)),
            Err(RecvError::Closed) => None,
        }
    })
}

impl App {
    pub(super) fn bus_msg(&mut self, event: &Event) -> Task<Message> {
        let step = self.pages.bus(event);
        let pages = self.run_step(step);
        let quick = match event {
            Event::Quick(text) => self.raise_quick(text.clone()),
            Event::Show => self.show_main(),
            _ => Task::none(),
        };
        let projects = Task::batch(self.projects.iter_mut().map(|(id, v)| {
            let id = *id;
            v.on_bus(event).map(move |m| Message::Project(id, m))
        }));
        Task::batch([pages, quick, projects])
    }

    pub(super) fn bus_lagged(&mut self, missed: u64) -> Task<Message> {
        tracing::warn!(missed, "UI fell behind the event bus");
        Task::batch(
            self.projects
                .iter_mut()
                .map(|(id, v)| keyed(*id, v.on_lag())),
        )
    }

    pub(super) fn approval(
        &mut self,
        note: &crate::views::session::Shared<mono_agents::approver::Note>,
    ) {
        let selected = self.rail.model.selected();
        if let Some(note) = note.take() {
            let pages = self.projects.iter_mut();
            let mut pages: Vec<_> = pages
                .map(|(id, v): (_, &mut RepoView)| {
                    (Some(*id) == selected, &mut v.session_page.model)
                })
                .collect();
            crate::views::session::gate::deliver(note, &mut pages, Instant::now());
        }
    }

    pub(super) fn frame(&mut self, at: Instant) {
        if self.hud.visible() {
            self.hud.frame(at);
        }
    }
}
