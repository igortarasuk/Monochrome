use std::time::Instant;

use super::agent::Out;
use super::model::{Effect, TabId};
use super::{Ctx, SessionView};

impl SessionView {
    pub(super) fn agent_out(
        &mut self,
        id: TabId,
        run: u64,
        seq: u64,
        at: Instant,
        out: Out,
    ) -> Vec<Effect> {
        if let Out::Event(e) = &out {
            self.first_values(id, run, e);
        }
        let sent = match &out {
            Out::Sent(Ok(())) => Some(true),
            Out::Sent(Err(_)) => Some(false),
            _ => None,
        };
        let fx = self.model.agent_out(id, run, seq, at, out);
        match sent {
            Some(true) => {
                if let Some(s) = self.states.get_mut(&id) {
                    s.unsent = None;
                }
            }
            Some(false) => self.give_back(id),
            None => {}
        }
        fx
    }

    pub(super) fn escape(&mut self, id: TabId, ctx: &Ctx<'_>) -> Vec<Effect> {
        if self.cancel_dictation(id, ctx) {
            Vec::new()
        } else if self.guards.get(id).is_some() {
            self.guards.cancel(id);
            Vec::new()
        } else {
            self.model.interrupt(id)
        }
    }

    pub(super) fn pass_learned(
        &mut self,
        id: TabId,
        r: Result<Option<crate::views::memory::model::PassRow>, String>,
        ctx: &Ctx<'_>,
    ) -> Vec<Effect> {
        self.ties(ctx).learned();
        match r {
            Ok(pass) => self.model.learned(id, pass),
            Err(e) => {
                tracing::warn!("memory pass failed: {e}");
                Vec::new()
            }
        }
    }
}
