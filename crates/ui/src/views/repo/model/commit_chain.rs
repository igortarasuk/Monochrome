use mono_core::domain::MergeRequestState;
use mono_git::ops::OpRequest;
use mono_git::state::{HeadState, Op, Snapshot};

use super::mr::{MrJob, prefill, summary};
use super::panels::{PanelAct, Pending, STALE};
use super::primary::{BUSY, default_question, push_remote, refusal};
use super::{CommitFlow, Effect, Primary, RepoModel, WorkspaceTab};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MrDraft {
    title: String,
    linear_ids: Vec<String>,
    body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct After {
    pub(super) generation: u64,
    confirmed: bool,
    mr: Option<MrDraft>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CommitAsk {
    pub(super) generation: u64,
    question: String,
    act: PanelAct,
}

fn diverged(snap: &Snapshot) -> Option<String> {
    (snap.ahead > 0 && snap.behind > 0)
        .then(|| "Push: the branch and its upstream have diverged; pull first".to_owned())
}

fn is_open(state: MergeRequestState) -> bool {
    matches!(state, MergeRequestState::Open | MergeRequestState::Approved)
}

impl RepoModel {
    pub(super) fn offers_mr(&self) -> bool {
        let policy = self.policy();
        !policy.direct_commits_allowed
            || self
                .snapshot
                .as_deref()
                .is_some_and(|s| !policy.push_needs_confirm(&s.head))
    }

    pub(super) fn push_refusal(&self, snap: &Snapshot) -> Option<String> {
        refusal(Primary::Push, snap, &self.policy()).or_else(|| diverged(snap))
    }

    pub(super) fn mr_refusal(&self, snap: &Snapshot) -> Option<String> {
        if !self.offers_mr() {
            return Some(format!(
                "Create MR: this project pushes to {} directly",
                self.policy().default_branch
            ));
        }
        self.push_refusal(snap)
            .or_else(|| refusal(Primary::CreateMr, snap, &self.policy()))
            .or_else(|| {
                self.current_mr()
                    .filter(|m| is_open(m.state))
                    .map(|m| format!("Create MR: !{} is already open", m.number))
            })
    }

    fn mr_draft(&self, branch: &str) -> MrDraft {
        let binding = self
            .branch_state
            .branches
            .get()
            .and_then(|b| b.cards.iter().find(|c| c.name == branch))
            .map(|c| &c.binding);
        let (title, linear_ids) = prefill(branch, binding, &self.message);
        MrDraft {
            title: summary(&title, &linear_ids),
            linear_ids,
            body: self.message.trim().to_owned(),
        }
    }

    pub(super) fn chain_start(
        &mut self,
        generation: u64,
        act: &PanelAct,
        snap: &Snapshot,
        confirmed: bool,
    ) -> Option<After> {
        let mr = *act == PanelAct::CommitPushMr;
        let why = if mr {
            self.mr_refusal(snap)
        } else {
            self.push_refusal(snap)
        };
        if let Some(why) = why {
            self.set_notice(why);
            return None;
        }
        let HeadState::OnBranch { name } = &snap.head else {
            return None;
        };
        if !confirmed && self.policy().push_needs_confirm(&snap.head) {
            self.commit.commit_ask = Some(CommitAsk {
                generation,
                question: default_question(name),
                act: act.clone(),
            });
            self.workspace = WorkspaceTab::Changes;
            return None;
        }
        Some(After {
            generation,
            confirmed,
            mr: mr.then(|| self.mr_draft(name)),
        })
    }

    pub(super) fn confirm_commit(&mut self, generation: u64, yes: bool) -> Vec<Effect> {
        let ask = self.commit.commit_ask.take();
        if !yes {
            return Vec::new();
        }
        let Some(ask) = ask else {
            self.set_notice(STALE);
            return Vec::new();
        };
        if self.pending.is_some() {
            self.set_notice(BUSY);
            return Vec::new();
        }
        if generation != self.latest() || ask.generation != generation {
            self.set_notice(STALE);
            return Vec::new();
        }
        self.panel_act_as(generation, ask.act, true)
    }

    pub(super) fn after_commit(&mut self, g: u64) -> Vec<Effect> {
        if !self
            .commit
            .push_after
            .as_ref()
            .is_some_and(|a| g > a.generation && self.pending.is_none())
        {
            return Vec::new();
        }
        let Some(after) = self.commit.push_after.take() else {
            return Vec::new();
        };
        match after.mr {
            Some(draft) => self.open_after_commit(g, draft),
            None if after.confirmed => self.push_confirmed(g),
            None => self.primary(g, Primary::Push),
        }
    }

    fn push_confirmed(&mut self, g: u64) -> Vec<Effect> {
        let Some(snap) = self.snapshot.clone() else {
            return Vec::new();
        };
        let policy = self.policy();
        if let Some(why) = refusal(Primary::Push, &snap, &policy) {
            self.set_notice(why);
            return Vec::new();
        }
        let req = OpRequest::Push {
            remote: push_remote(&snap, &policy),
            confirmed: true,
        };
        self.run_primary(g, req)
    }

    fn open_after_commit(&mut self, g: u64, draft: MrDraft) -> Vec<Effect> {
        let Some(snap) = self.snapshot.clone() else {
            return Vec::new();
        };
        let policy = self.policy();
        if let Some(why) = refusal(Primary::CreateMr, &snap, &policy) {
            self.set_notice(why);
            return Vec::new();
        }
        let HeadState::OnBranch { name } = &snap.head else {
            return Vec::new();
        };
        self.notice = None;
        self.pending = Some(Pending {
            op: Op::CreateMr,
            sent: None,
            generation: g,
            finished: false,
        });
        vec![Effect::PushMr(Box::new(MrJob {
            branch: name.clone(),
            base: policy.default_branch.clone(),
            policy,
            title: draft.title,
            linear_ids: draft.linear_ids,
            body: draft.body,
        }))]
    }
}

impl CommitFlow {
    pub(crate) fn commit_question(&self) -> Option<(u64, String)> {
        self.commit_ask
            .as_ref()
            .map(|a| (a.generation, a.question.clone()))
    }
}

#[cfg(test)]
mod tests;
