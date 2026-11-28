use mono_git::ops::{OpRequest, Policy};
use mono_git::state::{HeadState, Op, Snapshot};

use super::panels::{Pending, STALE};
use super::words::head_words;
use super::{Effect, RepoModel, WorkspaceTab};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Primary {
    Fetch,
    Pull,
    Push,
    CreateMr,
}

impl Primary {
    pub(crate) const ALL: [Primary; 4] = [
        Primary::Fetch,
        Primary::Pull,
        Primary::Push,
        Primary::CreateMr,
    ];

    pub(crate) fn op(self) -> Op {
        match self {
            Primary::Fetch => Op::Fetch,
            Primary::Pull => Op::Pull,
            Primary::Push => Op::Push,
            Primary::CreateMr => Op::CreateMr,
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Primary::Fetch => "Fetch",
            Primary::Pull => "Pull",
            Primary::Push => "Push",
            Primary::CreateMr => "Create MR",
        }
    }

    #[cfg(test)]
    pub(crate) fn on_bar(self) -> bool {
        self != Primary::Push
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PushAsk {
    pub(super) generation: u64,
    pub(super) question: String,
    pub(super) remote: String,
}

pub(super) fn default_question(branch: &str) -> String {
    format!("Push to default branch \"{branch}\"?")
}

pub(super) const BUSY: &str = "another operation is running";

pub(crate) fn push_remote(snapshot: &Snapshot, policy: &Policy) -> String {
    let own = snapshot
        .upstream
        .as_deref()
        .and_then(|u| u.split_once('/'))
        .map(|(r, _)| r);
    mono_git::base::choose_remote(own, policy.remote.as_deref())
}

pub(crate) fn refusal(act: Primary, snapshot: &Snapshot, policy: &Policy) -> Option<String> {
    if policy.allowed(snapshot).contains(&act.op()) {
        return None;
    }
    let what = act.title();
    Some(match &snapshot.head {
        HeadState::Detached { .. } => {
            format!("{what}: HEAD is detached; check out or create a branch first")
        }
        HeadState::OnBranch { name } => {
            let pushes = matches!(act, Primary::Push | Primary::CreateMr);
            if pushes && *name == policy.default_branch && !policy.direct_commits_allowed {
                format!(
                    "{what}: the default branch {name} is read-only here; work on a branch or \
                     allow direct commits in the repo setting"
                )
            } else if snapshot.upstream_gone {
                format!("{what}: the upstream of {name} is gone (deleted on the remote)")
            } else {
                format!("{what}: {name} has no upstream; push it first so it tracks one")
            }
        }
        other => format!(
            "{what}: not while {}; finish or abort it first",
            head_words(other, |_| None)
        ),
    })
}

impl RepoModel {
    #[cfg(test)]
    pub(crate) fn primary_refusals(&self) -> Option<Vec<(Primary, Option<String>)>> {
        let snap = self.snapshot.as_ref()?;
        Some(
            Primary::ALL
                .iter()
                .filter(|p| p.on_bar())
                .map(|p| (*p, self.act_refusal(*p, snap)))
                .collect(),
        )
    }

    pub(super) fn act_refusal(&self, act: Primary, snap: &Snapshot) -> Option<String> {
        refusal(act, snap, &self.policy()).or_else(|| {
            (act == Primary::CreateMr)
                .then(|| self.nothing_ahead())
                .flatten()
        })
    }

    pub(crate) fn push_question(&self) -> Option<String> {
        self.confirm_push.as_ref().map(|a| a.question.clone())
    }

    pub(crate) fn push_question_generation(&self) -> Option<u64> {
        self.confirm_push.as_ref().map(|a| a.generation)
    }

    pub(crate) fn warning(&self) -> Option<String> {
        let snap = self.snapshot.as_ref()?;
        let policy = self.policy();
        policy.lands_on_default(&snap.head).then(|| {
            format!(
                "{}: continuing lands on the default branch {}",
                head_words(&snap.head, |_| None),
                policy.default_branch
            )
        })
    }

    pub(super) fn run_primary(&mut self, generation: u64, req: OpRequest) -> Vec<Effect> {
        let Some(snap) = self.snapshot.clone() else {
            return Vec::new();
        };
        self.notice = None;
        self.pending = Some(Pending {
            op: req.op(),
            sent: None,
            generation,
            finished: false,
        });
        vec![Effect::PanelOp(snap, self.policy(), req)]
    }

    pub(super) fn primary(&mut self, generation: u64, act: Primary) -> Vec<Effect> {
        if self.pending.is_some() {
            self.set_notice(BUSY);
            return Vec::new();
        }
        let Some(snap) = self.snapshot.clone() else {
            return Vec::new();
        };
        if generation != snap.generation {
            self.set_notice(STALE);
            return Vec::new();
        }
        let policy = self.policy();
        if let Some(why) = self.act_refusal(act, &snap) {
            self.set_notice(why);
            return Vec::new();
        }
        match act {
            Primary::Fetch => self.run_primary(generation, OpRequest::Fetch),
            Primary::Pull => self.run_primary(generation, OpRequest::Pull { remote: None }),
            Primary::Push if policy.push_needs_confirm(&snap.head) => {
                let branch = match &snap.head {
                    HeadState::OnBranch { name } => name.as_str(),
                    _ => "HEAD",
                };
                let remote = push_remote(&snap, &policy);
                self.confirm_push = Some(PushAsk {
                    generation,
                    question: default_question(branch),
                    remote,
                });
                self.workspace = WorkspaceTab::Changes;
                Vec::new()
            }
            Primary::Push => self.run_primary(
                generation,
                OpRequest::Push {
                    remote: push_remote(&snap, &policy),
                    confirmed: false,
                },
            ),
            Primary::CreateMr => self.ask_mr(generation, &snap),
        }
    }

    pub(super) fn confirm(&mut self, generation: u64, yes: bool) -> Vec<Effect> {
        let ask = self.confirm_push.take();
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
        let Some(snap) = self.snapshot.clone() else {
            return Vec::new();
        };
        if generation != snap.generation || ask.generation != snap.generation {
            self.set_notice(STALE);
            return Vec::new();
        }
        if let Some(why) = refusal(Primary::Push, &snap, &self.policy()) {
            self.set_notice(why);
            return Vec::new();
        }
        let req = OpRequest::Push {
            remote: ask.remote,
            confirmed: true,
        };
        self.run_primary(generation, req)
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{at, kinds, loaded};
    use super::super::{Msg, OpEnd};
    use super::*;
    use std::sync::Arc;

    fn policy(direct: bool) -> Policy {
        Policy {
            default_branch: "main".into(),
            direct_commits_allowed: direct,
            remote: None,
        }
    }

    fn on(name: &str) -> HeadState {
        HeadState::OnBranch { name: name.into() }
    }

    fn snap_with(head: HeadState, upstream: Option<&str>, gone: bool) -> Snapshot {
        Snapshot {
            head,
            upstream: upstream.map(Into::into),
            upstream_gone: gone,
            ..(*at(1)).clone()
        }
    }

    #[test]
    fn titles_ops_and_the_bar() {
        let bar: Vec<&str> = Primary::ALL
            .iter()
            .filter(|p| p.on_bar())
            .map(|p| p.title())
            .collect();
        assert_eq!(bar, ["Fetch", "Pull", "Create MR"]);
        let ops: Vec<Op> = Primary::ALL.iter().map(|p| p.op()).collect();
        assert_eq!(ops, [Op::Fetch, Op::Pull, Op::Push, Op::CreateMr]);
    }

    #[test]
    fn the_remote_comes_from_the_upstream_then_the_default_branchs_remote() {
        let p = policy(false);
        let up = snap_with(on("f"), Some("up/f"), false);
        assert_eq!(push_remote(&up, &p), "up");
        let none = snap_with(on("f"), None, false);
        assert_eq!(push_remote(&none, &p), "origin", "nothing known");
        let follows = Policy {
            remote: Some("fork".into()),
            ..p
        };
        assert_eq!(push_remote(&none, &follows), "fork");
        assert_eq!(push_remote(&up, &follows), "up", "the upstream wins");
    }

    type Case = (
        Primary,
        HeadState,
        Option<&'static str>,
        bool,
        bool,
        &'static str,
    );

    #[test]
    fn every_blocked_state_says_why() {
        let rebasing = HeadState::Rebasing {
            onto: "main".into(),
            head_name: Some("feat".into()),
            step: Some(1),
            total: Some(2),
        };
        let detached = HeadState::Detached {
            commit: "c0ffee".into(),
        };
        let table: [Case; 9] = [
            (Primary::Pull, on("feat"), None, false, false, "no upstream"),
            (
                Primary::Pull,
                on("feat"),
                Some("origin/feat"),
                true,
                false,
                "is gone",
            ),
            (
                Primary::Pull,
                rebasing.clone(),
                Some("o/f"),
                false,
                false,
                "not while rebasing feat 1/2",
            ),
            (
                Primary::Fetch,
                HeadState::Applying,
                None,
                false,
                false,
                "finish or abort it first",
            ),
            (
                Primary::Pull,
                detached.clone(),
                None,
                false,
                false,
                "HEAD is detached",
            ),
            (
                Primary::CreateMr,
                on("main"),
                None,
                false,
                false,
                "default branch main is read-only",
            ),
            (Primary::Push, on("main"), None, false, false, "read-only"),
            (Primary::CreateMr, rebasing, None, false, true, "not while"),
            (Primary::Push, detached, None, false, false, "detached"),
        ];
        for (act, head, up, gone, direct, want) in table {
            let s = snap_with(head.clone(), up, gone);
            let why = refusal(act, &s, &policy(direct));
            assert!(
                why.as_deref().is_some_and(|w| w.contains(want)),
                "{act:?} {head:?}: {why:?}"
            );
        }
        let ok = snap_with(on("feat"), Some("origin/feat"), false);
        for act in Primary::ALL {
            assert_eq!(refusal(act, &ok, &policy(false)), None, "{act:?}");
        }
    }

    fn model(head: HeadState, p: Policy) -> RepoModel {
        let mut m = loaded();
        let s = snap_with(head, Some("origin/feat"), false);
        m.store_policy = Some(p);
        m.branches = super::super::Gen::default();
        m.update(Msg::Changed(Arc::new(Snapshot { generation: 2, ..s })));
        m
    }

    #[test]
    fn fetch_and_pull_run_as_one_op_at_a_time() {
        let mut m = model(on("feat"), policy(false));
        let fx = m.update(Msg::Primary {
            generation: 2,
            act: Primary::Fetch,
        });
        assert_eq!(kinds(&fx), ["panel-op"]);
        assert!(matches!(&fx[0], Effect::PanelOp(_, _, OpRequest::Fetch)));
        let fx = m.update(Msg::Primary {
            generation: 2,
            act: Primary::Pull,
        });
        assert!(fx.is_empty());
        assert_eq!(m.notice(), Some(BUSY));
        m.update(Msg::PanelEnd(OpEnd::Done));
        m.update(Msg::Changed(Arc::new(Snapshot {
            generation: 3,
            ..(**m.snapshot.as_ref().unwrap()).clone()
        })));
        let fx = m.update(Msg::Primary {
            generation: 3,
            act: Primary::Pull,
        });
        assert!(matches!(
            &fx[..],
            [Effect::PanelOp(_, _, OpRequest::Pull { remote: None })]
        ));
    }

    #[test]
    fn a_press_from_an_old_frame_or_a_refused_one_only_says_so() {
        let mut m = model(on("feat"), policy(false));
        assert!(
            m.update(Msg::Primary {
                generation: 1,
                act: Primary::Fetch,
            })
            .is_empty()
        );
        assert_eq!(m.notice(), Some(STALE));
        let mut m = model(on("feat"), policy(false));
        assert!(
            m.update(Msg::Primary {
                generation: 2,
                act: Primary::CreateMr,
            })
            .is_empty()
        );
        assert_eq!(m.notice(), None, "the card opens, no refusal");
        assert_eq!(m.mr_ask().map(|a| a.generation), Some(2));
        let mut none = RepoModel::default();
        assert!(
            none.update(Msg::Primary {
                generation: 0,
                act: Primary::Fetch,
            })
            .is_empty()
        );
    }

    #[test]
    fn a_push_from_a_branch_runs_and_from_the_default_branch_asks_first() {
        let mut m = model(on("feat"), policy(false));
        let fx = m.update(Msg::Primary {
            generation: 2,
            act: Primary::Push,
        });
        assert!(matches!(
            &fx[..],
            [Effect::PanelOp(_, _, OpRequest::Push { remote, confirmed: false })] if remote == "origin"
        ));

        let mut m = model(on("main"), policy(true));
        m.workspace = WorkspaceTab::Explorer;
        let fx = m.update(Msg::Primary {
            generation: 2,
            act: Primary::Push,
        });
        assert!(fx.is_empty());
        assert_eq!(m.workspace, WorkspaceTab::Changes);
        assert_eq!(
            m.push_question().as_deref(),
            Some("Push to default branch \"main\"?")
        );
        assert!(
            m.update(Msg::ConfirmPush {
                generation: 2,
                yes: false
            })
            .is_empty()
        );
        assert_eq!(m.push_question(), None);
        assert!(
            m.update(Msg::ConfirmPush {
                generation: 2,
                yes: true
            })
            .is_empty()
        );
        m.update(Msg::Primary {
            generation: 2,
            act: Primary::Push,
        });
        assert!(
            m.update(Msg::ConfirmPush {
                generation: 1,
                yes: true
            })
            .is_empty()
        );
        assert_eq!(m.notice(), Some(STALE));
        m.update(Msg::Primary {
            generation: 2,
            act: Primary::Push,
        });
        let fx = m.update(Msg::ConfirmPush {
            generation: 2,
            yes: true,
        });
        assert!(matches!(
            &fx[..],
            [Effect::PanelOp(
                _,
                _,
                OpRequest::Push {
                    confirmed: true,
                    ..
                }
            )]
        ));
        m.confirm_push = Some(ask(2));
        assert!(
            m.update(Msg::ConfirmPush {
                generation: 2,
                yes: true
            })
            .is_empty()
        );
        assert_eq!(m.notice(), Some(BUSY));
    }

    fn ask(generation: u64) -> PushAsk {
        PushAsk {
            generation,
            question: default_question("feat"),
            remote: "origin".into(),
        }
    }

    #[test]
    fn a_yes_after_a_newer_snapshot_pushes_nothing() {
        let mut m = model(on("main"), policy(true));
        m.update(Msg::Primary {
            generation: 2,
            act: Primary::Push,
        });
        let moved = Snapshot {
            generation: 3,
            ..snap_with(on("other"), Some("origin/other"), false)
        };
        m.update(Msg::Changed(Arc::new(moved)));
        assert_eq!(
            m.push_question(),
            None,
            "the question went with its snapshot"
        );
        let fx = m.update(Msg::ConfirmPush {
            generation: 3,
            yes: true,
        });
        assert!(fx.is_empty(), "{fx:?}");
        assert_eq!(m.notice(), Some(STALE));
    }

    #[test]
    fn a_confirmed_push_is_checked_again() {
        let mut m = model(on("main"), policy(true));
        m.update(Msg::Primary {
            generation: 2,
            act: Primary::Push,
        });
        m.store_policy = Some(policy(false));
        assert!(
            m.update(Msg::ConfirmPush {
                generation: 2,
                yes: true
            })
            .is_empty()
        );
        assert!(m.notice().unwrap().contains("read-only"));
        m.confirm_push = Some(ask(2));
        m.snapshot = None;
        assert!(
            m.update(Msg::ConfirmPush {
                generation: 2,
                yes: true
            })
            .is_empty()
        );
        assert_eq!(m.push_question(), None);
    }

    #[test]
    fn refusals_for_the_bar_and_the_default_branch_warning() {
        assert!(RepoModel::default().primary_refusals().is_none());
        let m = model(on("feat"), policy(false));
        let r = m.primary_refusals().unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!(r[0], (Primary::Fetch, None));
        assert!(r[2].1.is_none(), "create MR is offered on a branch");
        assert_eq!(m.warning(), None);
        let rebasing_main = HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: Some("main".into()),
            step: Some(1),
            total: Some(3),
        };
        let m = model(rebasing_main, policy(false));
        assert_eq!(
            m.warning().as_deref(),
            Some("rebasing main 1/3 onto c0ffee: continuing lands on the default branch main")
        );
        let m = model(
            HeadState::Merging {
                into: "main".into(),
            },
            policy(false),
        );
        assert!(m.warning().unwrap().starts_with("merging into main"));
        assert_eq!(RepoModel::default().warning(), None);
        let d = model(
            HeadState::Detached {
                commit: "c0ffee".into(),
            },
            policy(false),
        );
        assert_eq!(d.push_question(), None);
    }
}
