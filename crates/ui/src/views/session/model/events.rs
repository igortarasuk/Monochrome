use std::sync::Arc;
use std::time::Instant;

use mono_agents::harness::SessionEvent;

use super::agent_tab::ModeBefore;
use super::approval::decided;
use super::{
    AgentTab, ApprovalCard, Effect, LayoutJob, Learn, Lookup, QuestionAsk, RunState, SessionModel,
    TabId,
};

use crate::views::session::agent::Out;
use crate::views::session::transcript::{Gate, Laid};

impl SessionModel {
    pub(crate) fn agent_out(
        &mut self,
        id: TabId,
        run: u64,
        seq: u64,
        at: Instant,
        out: Out,
    ) -> Vec<Effect> {
        let shown = self.shown(id);
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let live = matches!(a.state, RunState::Running | RunState::Done(_));
        if run != a.wire.run || seq <= a.wire.seq || !live {
            return Vec::new();
        }
        a.wire.seq = seq;
        a.header.last = Some(at);
        match out {
            Out::Event(e) => {
                if let SessionEvent::Done { success, .. } = &e {
                    a.state = RunState::Done(*success);
                    a.unseen = *success && !shown;
                }
                if matches!(e, SessionEvent::Read) && matches!(a.state, RunState::Done(_)) {
                    a.state = RunState::Running;
                }
                if let SessionEvent::PermissionAsked(ask) = &e
                    && a.asks
                        .approval
                        .iter()
                        .all(|c| c.request_id != ask.request_id)
                {
                    let mut card = ApprovalCard::of(run, ask);
                    card.front_since = a.asks.approval.is_empty().then_some(at);
                    if ask.is_question() && !ask.questions().is_empty() {
                        let asked = QuestionAsk {
                            questions: ask.questions(),
                            given: Vec::new(),
                        };
                        a.asks.questions.insert(ask.request_id.clone(), asked);
                    }
                    a.asks.approval.push_back(card);
                }
                let mut fx = Vec::new();
                if let SessionEvent::Error { message } = &e
                    && message == mono_agents::harness::claude::BYPASS_NOT_LAUNCHED
                    && let Some(ModeBefore(before)) = a.knobs.mode_before.take()
                {
                    a.knobs.choice.mode.clone_from(&before);
                    a.knobs.asked.mode = before;
                    fx.extend(a.wire.recorder.as_ref().map(|r| Effect::Record {
                        recorder: r.clone(),
                        picks: a.knobs.asked.picks(),
                    }));
                }
                let ended = matches!(e, SessionEvent::Done { .. });
                let asked = ended || matches!(e, SessionEvent::Usage(_));
                a.absorb(&e);
                a.transcript.push(e);
                if asked {
                    let lookup = if ended { Lookup::TurnEnd } else { Lookup::Next };
                    fx.extend(a.gateway(id, lookup));
                    fx.extend(a.session.map(|s| Effect::Cache {
                        id,
                        session: s.0.to_string(),
                    }));
                }
                fx.extend(self.relayout(id));
                return fx;
            }
            Out::Sent(Ok(())) | Out::Interrupted(Ok(())) => return Vec::new(),
            Out::Answered(r) => {
                let Some((card, allowed)) = a.asks.answering.pop_front() else {
                    return Vec::new();
                };
                let delivered = r.is_ok();
                if let Err(why) = r {
                    a.transcript.push(SessionEvent::Error {
                        message: format!("answer not sent: {why}"),
                    });
                    a.transcript.lose(&card.request_id);
                } else {
                    a.transcript.decide(&card.request_id, allowed);
                }
                let mut fx = vec![decided(id, card, allowed, delivered)];
                fx.extend(self.relayout(id));
                return fx;
            }
            Out::Asked(Ok(())) => {
                return match &a.wire.recorder {
                    Some(r) => vec![Effect::Record {
                        recorder: r.clone(),
                        picks: a.knobs.asked.picks(),
                    }],
                    None => Vec::new(),
                };
            }
            Out::Sent(Err(why)) => a.transcript.push(SessionEvent::Error {
                message: format!("message not sent: {why}"),
            }),
            Out::Asked(Err(why)) => a.transcript.push(SessionEvent::Error {
                message: format!("change not sent: {why}"),
            }),
            Out::Interrupted(Err(why)) => a.transcript.push(SessionEvent::Error {
                message: format!("interrupt not sent: {why}"),
            }),
            Out::Ended => {
                if a.state == RunState::Running {
                    a.state = RunState::Done(false);
                }
                a.wire.link = None;
                a.transcript.unqueue();
                let (had, mut lost) = a.drop_asks(id);
                let mut fx = self.finish(id);
                fx.append(&mut lost);
                if had {
                    fx.extend(self.relayout(id));
                }
                return fx;
            }
        }
        self.relayout(id)
    }

    pub(super) fn finish(&mut self, id: TabId) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let outcome = match a.state {
            RunState::Done(true) => "done",
            RunState::Stopped => "stopped",
            _ => "ended",
        };
        let Some(recorder) = a.wire.recorder.take() else {
            return Vec::new();
        };
        let due = std::mem::take(&mut a.learn_due);
        let learn = a
            .origin
            .resume_id
            .clone()
            .filter(|_| due)
            .map(|conversation| {
                Effect::Learn(Learn {
                    tab: id,
                    session: recorder.id(),
                    conversation,
                    cwd: a.origin.cwd.clone(),
                    model: a
                        .origin
                        .spawn_model
                        .clone()
                        .or_else(|| a.header.model.clone()),
                    profile: a.origin.launch_profile.clone(),
                    then_retire: None,
                })
            });
        let finish = Effect::Finish {
            recorder,
            choice: a.knobs.choice.clone(),
            model: a.header.model.clone(),
            outcome,
        };
        std::iter::once(finish).chain(learn).collect()
    }

    pub(super) fn relayout(&mut self, id: TabId) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        a.page.rev += 1;
        if a.page.laying.is_some() {
            return Vec::new();
        }
        vec![Self::job(id, a)]
    }

    pub(super) fn job(id: TabId, a: &mut AgentTab) -> Effect {
        a.page.laying = Some(a.page.rev);
        let (entries, open) = a.transcript.input();
        Effect::Layout(LayoutJob {
            id,
            rev: a.page.rev,
            entries,
            open,
            cols: a.page.cols,
        })
    }

    pub(crate) fn laid(&mut self, id: TabId, rev: u64, laid: Arc<Laid>) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        if a.page.laying == Some(rev) {
            a.page.laying = None;
        }
        if rev > a.page.laid_rev {
            a.page.laid_rev = rev;
            a.page.laid = laid;
        }
        if a.page.laying.is_none() && a.page.rev > a.page.laid_rev {
            vec![Self::job(id, a)]
        } else {
            Vec::new()
        }
    }

    pub(crate) fn toggle(&mut self, id: TabId, entry: usize) -> Vec<Effect> {
        let folded = self
            .agent_mut(id)
            .is_some_and(|a| a.transcript.toggle(entry));
        if folded {
            self.relayout(id)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn gated(
        &mut self,
        id: TabId,
        ids: &[String],
        found: Result<Vec<(String, Option<Gate>)>, String>,
        lookup: Lookup,
    ) -> Vec<Effect> {
        let Some(a) = self.agent_mut(id) else {
            return Vec::new();
        };
        let found = match found {
            Ok(found) => found,
            Err(why) => ids
                .iter()
                .map(|r| (r.clone(), Some(Gate::Unread(why.clone()))))
                .collect(),
        };
        let mut changed = false;
        for (request_id, gate) in found {
            let gate = match gate {
                Some(g) => g,
                None if lookup == Lookup::Archive => Gate::Missing,
                None => continue,
            };
            changed |= a.transcript.set_gate(&request_id, gate);
        }
        if changed {
            self.relayout(id)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn toggle_run(&mut self, id: TabId, first: usize) -> Vec<Effect> {
        let folded = self
            .agent_mut(id)
            .is_some_and(|a| a.transcript.toggle_run(first));
        if folded {
            self.relayout(id)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn cols(&mut self, id: TabId, cols: usize) -> Vec<Effect> {
        match self.agent_mut(id) {
            Some(a) if a.page.cols != cols && cols > 0 => {
                a.page.cols = cols;
                self.relayout(id)
            }
            _ => Vec::new(),
        }
    }
}
