use std::collections::HashMap;
use std::hash::BuildHasher;

use mono_git::ops::{self, OpOutcome, OpRequest, Policy};
use mono_git::state::{Change, ChangeKind, HeadState, Op, SequenceKind, Snapshot};

use super::error::ErrorCard;
use super::words::short_id;
use super::{Effect, RepoModel, Trigger};

pub(super) const STALE: &str = "state changed, refreshed";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pending {
    pub(super) op: Op,
    pub(super) sent: Option<String>,
    pub(super) generation: u64,
    pub(super) finished: bool,
}

impl Pending {
    pub(super) fn stash(generation: u64) -> Self {
        Self {
            op: Op::Stage,
            sent: None,
            generation,
            finished: false,
        }
    }
}

pub(super) const BOARD_BRANCH: &str =
    "A branch for a task is made on the Board: New workstream in repo…";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    RepoSetting,
}

impl Link {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Link::RepoSetting => "repo setting",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Explain {
    pub text: String,
    pub link: Option<Link>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelKind {
    Commit,
    Rebase,
    Merge,
    Other,
    Pick,
    Detached,
    NoRepo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PanelButton {
    pub op: Op,
    pub label: String,
    pub blocked: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConflictRow {
    pub path: String,
    pub label: &'static str,
    pub stage: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PanelState {
    pub generation: u64,
    pub kind: PanelKind,
    pub title: String,
    pub detail: Option<String>,
    pub summary: Option<String>,
    pub conflicts: Vec<ConflictRow>,
    pub buttons: Vec<PanelButton>,
    pub explain: Option<Explain>,
    pub editor: bool,
    pub running: bool,
}

impl PanelState {
    pub(crate) fn has_button(&self, op: Op) -> bool {
        self.buttons.iter().any(|b| b.op == op)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PanelAct {
    Op(Op),
    CommitPush,
    CommitPushMr,
    Stage(String),
    Resolve,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpEnd {
    Done,
    Conflicted(usize),
    Skipped(Vec<String>),
    Stale,
    Failed(ErrorCard),
}

fn candidates(head: &HeadState) -> &'static [(Op, &'static str)] {
    match head {
        HeadState::NoRepo => &[],
        HeadState::OnBranch { .. } => &[(Op::Commit, "Commit"), (Op::Amend, "Amend")],
        HeadState::Detached { .. } => &[
            (Op::Checkout, "Checkout"),
            (Op::CreateBranchForTask, "Create branch for task"),
        ],
        HeadState::Rebasing { .. } => &[
            (Op::RebaseContinue, "Continue"),
            (Op::RebaseSkip, "Skip"),
            (Op::RebaseAbort, "Abort rebase"),
        ],
        HeadState::Merging { .. } => &[
            (Op::MergeContinue, "Continue"),
            (Op::MergeAbort, "Abort merge"),
        ],
        HeadState::Applying => &[(Op::AmAbort, "Abort am")],
        HeadState::CherryPicking => &[(Op::CherryPickAbort, "Abort cherry-pick")],
        HeadState::Reverting => &[(Op::RevertAbort, "Abort revert")],
        HeadState::Sequencing { .. } => &[
            (Op::CherryPickContinue, "Continue"),
            (Op::RevertContinue, "Continue"),
            (Op::CherryPickAbort, "Abort cherry-pick"),
            (Op::RevertAbort, "Abort revert"),
        ],
        HeadState::Bisecting => &[(Op::BisectReset, "Reset bisect")],
    }
}

pub(crate) fn staged_summary(staged: &[Change]) -> Option<String> {
    let parts: Vec<String> = [
        (ChangeKind::Added, "added"),
        (ChangeKind::Modified, "modified"),
        (ChangeKind::Deleted, "deleted"),
        (ChangeKind::Renamed, "renamed"),
        (ChangeKind::TypeChanged, "type changed"),
    ]
    .into_iter()
    .filter_map(|(kind, word)| {
        let n = staged.iter().filter(|c| c.kind == kind).count();
        (n > 0).then(|| format!("{n} {word}"))
    })
    .collect();
    (!parts.is_empty()).then(|| format!("{} staged: {}", staged.len(), parts.join(", ")))
}

pub(crate) fn panel_state<S: BuildHasher>(
    snapshot: &Snapshot,
    policy: &Policy,
    names: &HashMap<String, String, S>,
) -> PanelState {
    let on_default =
        matches!(&snapshot.head, HeadState::OnBranch { name } if *name == policy.default_branch);
    let allowed = policy.allowed(snapshot);
    let buttons: Vec<PanelButton> = candidates(&snapshot.head)
        .iter()
        .filter(|(op, _)| allowed.contains(op))
        .map(|(op, label)| PanelButton {
            op: *op,
            label: if *op == Op::Checkout {
                format!("{label} {}", policy.default_branch)
            } else {
                (*label).to_owned()
            },
            blocked: None,
        })
        .collect();
    let conflicts: Vec<ConflictRow> = snapshot
        .conflicted
        .iter()
        .map(|c| ConflictRow {
            path: c.path.clone(),
            label: c.kind.label(),
            stage: allowed.contains(&Op::Stage),
        })
        .collect();
    let mut p = PanelState {
        generation: snapshot.generation,
        kind: PanelKind::Other,
        title: String::new(),
        detail: None,
        summary: None,
        conflicts,
        buttons,
        explain: None,
        editor: false,
        running: false,
    };
    let resolve = |n: usize| Explain {
        text: format!("resolve {n} conflicted file(s) and stage them to continue"),
        link: None,
    };
    match &snapshot.head {
        HeadState::NoRepo => {
            p.kind = PanelKind::NoRepo;
            p.title = "No repository".into();
            p.detail = Some("this folder is not a git working tree".into());
        }
        HeadState::OnBranch { name } => {
            p.kind = PanelKind::Commit;
            p.title = "New commit".into();
            p.detail = Some(format!("on {name}"));
            p.summary = staged_summary(&snapshot.staged);
            let denied = on_default && !policy.direct_commits_allowed;
            p.editor = !denied;
            if !p.has_button(Op::Commit) {
                p.explain = Some(if denied {
                    Explain {
                        text: "default branch is read-only here".into(),
                        link: Some(Link::RepoSetting),
                    }
                } else {
                    Explain {
                        text: "nothing staged".into(),
                        link: None,
                    }
                });
            }
        }
        HeadState::Detached { commit } => {
            p.kind = PanelKind::Detached;
            p.title = "Detached HEAD".into();
            p.detail = Some(format!("at {}", short_id(commit)));
            p.explain = Some(Explain {
                text: "commits made here belong to no branch".into(),
                link: None,
            });
        }
        HeadState::Rebasing {
            onto,
            head_name,
            step,
            total,
        } => {
            p.kind = PanelKind::Rebase;
            p.title = head_name
                .as_ref()
                .map_or_else(|| "Rebasing".into(), |h| format!("Rebasing {h}"));
            let onto = names.get(onto).cloned().unwrap_or_else(|| short_id(onto));
            p.detail = Some(match (step, total) {
                (Some(s), Some(t)) => format!("step {s}/{t} onto {onto}"),
                _ => format!("onto {onto}"),
            });
            if !allowed.contains(&Op::RebaseContinue) && !p.conflicts.is_empty() {
                p.explain = Some(resolve(p.conflicts.len()));
            }
        }
        HeadState::Merging { into } => {
            p.kind = PanelKind::Merge;
            p.title = "Merging".into();
            p.detail = Some(format!("into {into}"));
            if !allowed.contains(&Op::MergeContinue) && !p.conflicts.is_empty() {
                p.explain = Some(resolve(p.conflicts.len()));
            }
        }
        HeadState::Applying => p.title = "Applying patches (am)".into(),
        HeadState::CherryPicking => {
            p.kind = PanelKind::Pick;
            p.title = "Cherry-picking".into();
            p.detail = Some("stopped on a conflict".into());
            if !p.conflicts.is_empty() {
                p.explain = Some(resolve(p.conflicts.len()));
            }
        }
        HeadState::Reverting => p.title = "Reverting".into(),
        HeadState::Sequencing { kind, resumable } => {
            if *kind == SequenceKind::CherryPick {
                p.kind = PanelKind::Pick;
            }
            p.title = match kind {
                SequenceKind::CherryPick => "Cherry-picking".into(),
                SequenceKind::Revert => "Reverting".into(),
                SequenceKind::Unknown => "Stopped between picks".into(),
            };
            p.detail = Some(if *resumable {
                "your commit closed the pick; continue applies the rest".into()
            } else {
                "the next pick did not start".into()
            });
        }
        HeadState::Bisecting => p.title = "Bisecting".into(),
    }
    p
}

pub(crate) fn request_for(op: Op, message: &str, default_branch: &str) -> Option<OpRequest> {
    Some(match op {
        Op::Commit => OpRequest::Commit {
            message: message.to_owned(),
        },
        Op::Amend => OpRequest::Amend {
            message: message.to_owned(),
        },
        Op::Checkout => OpRequest::Checkout {
            target: default_branch.to_owned(),
        },
        Op::RebaseContinue => OpRequest::RebaseContinue,
        Op::RebaseSkip => OpRequest::RebaseSkip,
        Op::RebaseAbort => OpRequest::RebaseAbort,
        Op::MergeContinue => OpRequest::MergeContinue,
        Op::MergeAbort => OpRequest::MergeAbort,
        Op::AmAbort => OpRequest::AmAbort,
        Op::CherryPickContinue => OpRequest::CherryPickContinue,
        Op::CherryPickAbort => OpRequest::CherryPickAbort,
        Op::RevertContinue => OpRequest::RevertContinue,
        Op::RevertAbort => OpRequest::RevertAbort,
        Op::BisectReset => OpRequest::BisectReset,
        _ => return None,
    })
}

pub(crate) fn op_end(title: &str, head: &HeadState, r: Result<OpOutcome, ops::Error>) -> OpEnd {
    match r {
        Ok(OpOutcome::Done) => OpEnd::Done,
        Ok(OpOutcome::Conflicted(c)) => OpEnd::Conflicted(c.len()),
        Ok(OpOutcome::Skipped(paths)) => OpEnd::Skipped(paths),
        Err(ops::Error::NotAllowed { head: live, .. }) if live != *head => OpEnd::Stale,
        Err(e) => OpEnd::Failed(ErrorCard::op(title, &e)),
    }
}

impl RepoModel {
    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn message_epoch(&self) -> u32 {
        self.message_epoch
    }

    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice.as_ref().map(|(_, text)| text.as_str())
    }

    pub(super) fn set_notice(&mut self, text: impl Into<String>) {
        self.notice = Some((self.latest(), text.into()));
    }

    fn block_reason(&self, op: Op) -> Option<&'static str> {
        if self.pending.is_some() {
            Some("running…")
        } else if matches!(op, Op::Commit | Op::Amend) && self.message.trim().is_empty() {
            Some("message is empty")
        } else {
            None
        }
    }

    pub(crate) fn panel(&self) -> Option<PanelState> {
        let snap = self.snapshot.as_ref()?;
        let empty = HashMap::new();
        let names = self
            .branch_state
            .branches
            .get()
            .map_or(&empty, |b| &b.names);
        let mut p = panel_state(snap, &self.policy(), names);
        for b in &mut p.buttons {
            b.blocked = self.block_reason(b.op);
        }
        p.running = self.pending.is_some();
        Some(p)
    }

    pub(super) fn panel_act(&mut self, generation: u64, act: PanelAct) -> Vec<Effect> {
        self.panel_act_as(generation, act, false)
    }

    pub(super) fn panel_act_as(
        &mut self,
        generation: u64,
        mut act: PanelAct,
        confirmed: bool,
    ) -> Vec<Effect> {
        if self.pending.is_some() {
            return Vec::new();
        }
        if generation != self.latest() {
            self.set_notice(STALE);
            return Vec::new();
        }
        let (Some(panel), Some(snap)) = (self.panel(), self.snapshot.clone()) else {
            return Vec::new();
        };
        let chain = matches!(act, PanelAct::CommitPush | PanelAct::CommitPushMr)
            .then(|| std::mem::replace(&mut act, PanelAct::Op(Op::Commit)));
        let req = match act {
            PanelAct::CommitPush | PanelAct::CommitPushMr => None,
            PanelAct::Resolve => {
                let resolvable = matches!(
                    panel.kind,
                    PanelKind::Rebase | PanelKind::Merge | PanelKind::Pick
                );
                return if resolvable {
                    vec![Effect::Resolve(snap)]
                } else {
                    Vec::new()
                };
            }
            PanelAct::Op(Op::CreateBranchForTask) => {
                if panel.has_button(Op::CreateBranchForTask) {
                    self.set_notice(BOARD_BRANCH);
                }
                return Vec::new();
            }
            PanelAct::Op(op) => {
                if !panel
                    .buttons
                    .iter()
                    .any(|b| b.op == op && b.blocked.is_none())
                {
                    return Vec::new();
                }
                request_for(op, &self.message, &self.policy().default_branch)
            }
            PanelAct::Stage(path) => panel
                .conflicts
                .iter()
                .any(|c| c.path == path && c.stage)
                .then(|| OpRequest::Stage { paths: vec![path] }),
        };
        let Some(req) = req else {
            return Vec::new();
        };
        let after = match chain {
            Some(chain) => match self.chain_start(generation, &chain, &snap, confirmed) {
                Some(after) => Some(after),
                None => return Vec::new(),
            },
            None => None,
        };
        self.notice = None;
        let sent = match &req {
            OpRequest::Commit { message } | OpRequest::Amend { message } => Some(message.clone()),
            _ => None,
        };
        self.commit.push_after = after;
        self.pending = Some(Pending {
            op: req.op(),
            sent,
            generation,
            finished: false,
        });
        vec![Effect::PanelOp(snap, self.policy(), req)]
    }

    pub(super) fn panel_end(&mut self, end: OpEnd) -> Vec<Effect> {
        let Some(p) = self.pending.take() else {
            return Vec::new();
        };
        let mut fx = self.branch_end(&p, &end);
        match end {
            OpEnd::Failed(card) => {
                self.commit.push_after = None;
                self.error(card);
                return fx;
            }
            OpEnd::Stale => {
                self.commit.push_after = None;
                self.set_notice(STALE);
            }
            OpEnd::Conflicted(n) => {
                self.set_notice(format!("stopped on a conflict: {n} file(s)"));
            }
            OpEnd::Skipped(paths) => {
                self.set_notice(super::changes_acts::skipped_text(&paths));
            }
            OpEnd::Done => {
                self.notice = None;
                if p.sent.as_deref() == Some(self.message.as_str()) {
                    self.message.clear();
                    self.message_epoch = self.message_epoch.wrapping_add(1);
                }
                if matches!(p.op, Op::Commit | Op::Amend) {
                    fx.extend(self.lint.lint_trigger(Trigger::Commit));
                }
            }
        }
        if self.latest() <= p.generation {
            self.pending = Some(Pending {
                finished: true,
                ..p
            });
        }
        fx
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{at, loaded};
    use super::super::{Msg, PopMsg, RepoAction, RowAct};
    use super::*;
    use mono_git::state::{Conflict, ConflictKind};
    use std::sync::Arc;

    fn head_snap(head: HeadState, conflicted: bool, staged: bool) -> Snapshot {
        let mut s = (*at(7)).clone();
        s.head = head;
        if conflicted {
            s.conflicted = vec![
                Conflict {
                    path: "c.txt".into(),
                    kind: ConflictKind::BothModified,
                },
                Conflict {
                    path: "d.txt".into(),
                    kind: ConflictKind::DeletedByThem,
                },
            ];
        }
        if !staged {
            s.staged.clear();
        }
        s
    }

    fn heads() -> Vec<HeadState> {
        vec![
            HeadState::OnBranch {
                name: "main".into(),
            },
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            HeadState::Detached {
                commit: "c0ffee1234567".into(),
            },
            HeadState::Rebasing {
                onto: "c0ffee".into(),
                head_name: Some("feat/x".into()),
                step: Some(2),
                total: Some(5),
            },
            HeadState::Rebasing {
                onto: "c0ffee".into(),
                head_name: None,
                step: None,
                total: None,
            },
            HeadState::Applying,
            HeadState::Merging {
                into: "main".into(),
            },
            HeadState::CherryPicking,
            HeadState::Reverting,
            HeadState::Sequencing {
                kind: SequenceKind::CherryPick,
                resumable: false,
            },
            HeadState::Sequencing {
                kind: SequenceKind::Revert,
                resumable: false,
            },
            HeadState::Sequencing {
                kind: SequenceKind::Unknown,
                resumable: false,
            },
            HeadState::Sequencing {
                kind: SequenceKind::CherryPick,
                resumable: true,
            },
            HeadState::Bisecting,
        ]
    }

    fn pol(direct: bool) -> Policy {
        Policy {
            default_branch: "main".into(),
            direct_commits_allowed: direct,
            ..Policy::default()
        }
    }

    fn names() -> HashMap<String, String> {
        [("c0ffee".to_string(), "main".to_string())].into()
    }

    #[test]
    fn a_project_without_a_repository_offers_no_button_and_no_message_box() {
        let p = panel_state(&Snapshot::no_repo(3), &pol(true), &names());
        assert_eq!(p.kind, PanelKind::NoRepo);
        assert_eq!(p.title, "No repository");
        assert_eq!(
            p.detail.as_deref(),
            Some("this folder is not a git working tree")
        );
        assert!(p.buttons.is_empty() && p.conflicts.is_empty());
        assert!(!p.editor, "nothing to commit to");
        assert!(p.summary.is_none() && p.explain.is_none());
        assert!(candidates(&HeadState::NoRepo).is_empty());
    }

    #[test]
    fn no_button_exists_for_an_op_allowed_does_not_offer() {
        let mut heads = heads();
        heads.push(HeadState::OnBranch {
            name: "trunk".into(),
        });
        let mut cases = 0;
        for head in &heads {
            for bits in 0..16_u8 {
                let (conflicted, staged, unstaged, direct) =
                    (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
                let mut snap = head_snap(head.clone(), conflicted, staged);
                if !unstaged {
                    snap.unstaged.clear();
                    snap.untracked.clear();
                }
                let policy = Policy {
                    default_branch: "trunk".into(),
                    direct_commits_allowed: direct,
                    ..Policy::default()
                };
                let allowed = policy.allowed(&snap);
                let ctx = format!(
                    "{head:?} conflicted={conflicted} staged={staged} unstaged={unstaged} direct={direct}"
                );
                let p = panel_state(&snap, &policy, &names());
                let mut m = RepoModel::default();
                m.update(Msg::Opened {
                    snapshot: Arc::new(snap.clone()),
                    policy: Some(policy),
                    watch_error: None,
                });
                assert_eq!(m.allowed(), allowed, "{ctx}");
                let mp = m.panel().unwrap();
                for panel in [&p, &mp] {
                    for b in &panel.buttons {
                        assert!(allowed.contains(&b.op), "{ctx}: {:?} not allowed", b.op);
                        assert!(
                            b.blocked.is_none()
                                || (matches!(b.op, Op::Commit | Op::Amend)
                                    && b.blocked == Some("message is empty")),
                            "{ctx}"
                        );
                    }
                    assert_eq!(
                        panel.has_button(Op::Commit),
                        allowed.contains(&Op::Commit),
                        "{ctx}"
                    );
                    for op in &allowed {
                        let panel_op = !matches!(
                            op,
                            Op::Stage
                                | Op::Unstage
                                | Op::Discard
                                | Op::ResolveConflicts
                                | Op::Push
                                | Op::Pull
                                | Op::Fetch
                                | Op::CreateMr
                                | Op::SwitchBranch
                                | Op::DeleteBranch
                                | Op::Sync
                        );
                        let detached = matches!(head, HeadState::Detached { .. });
                        if panel_op && (detached || *op != Op::CreateBranchForTask) {
                            assert!(panel.has_button(*op), "{ctx}: no button for {op:?}");
                        }
                    }
                    assert_eq!(panel.generation, 7);
                    assert_eq!(panel.conflicts.len(), snap.conflicted.len(), "{ctx}");
                    assert!(
                        panel
                            .conflicts
                            .iter()
                            .all(|c| c.stage == allowed.contains(&Op::Stage)),
                        "{ctx}"
                    );
                    for b in &panel.buttons {
                        match request_for(b.op, "m", "trunk") {
                            Some(r) => assert_eq!(r.op(), b.op, "{ctx}"),
                            None => assert_eq!(b.op, Op::CreateBranchForTask, "{ctx}"),
                        }
                    }
                }
                let ops = |p: &PanelState| p.buttons.iter().map(|b| b.op).collect::<Vec<_>>();
                assert_eq!(ops(&p), ops(&mp), "{ctx}");
                cases += 1;
            }
        }
        assert_eq!(cases, 15 * 16);
    }

    #[test]
    fn checkout_of_the_default_branch_is_the_way_out_of_a_detached_head() {
        let head = HeadState::Detached {
            commit: "c0ffee1234567".into(),
        };
        let p = panel_state(&head_snap(head, false, true), &pol(false), &names());
        let labels: Vec<_> = p.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Checkout main", "Create branch for task"]);
        assert_eq!(
            request_for(Op::Checkout, "", "main"),
            Some(OpRequest::Checkout {
                target: "main".into()
            })
        );
        let mut m = RepoModel::default();
        m.update(Msg::Opened {
            snapshot: Arc::new(head_snap(
                HeadState::Detached {
                    commit: "c0ffee".into(),
                },
                false,
                true,
            )),
            policy: Some(Policy {
                default_branch: "trunk".into(),
                direct_commits_allowed: false,
                ..Policy::default()
            }),
            watch_error: None,
        });
        let fx = press(&mut m, 7, PanelAct::Op(Op::Checkout));
        assert!(
            matches!(
                fx.as_slice(),
                [Effect::PanelOp(_, _, OpRequest::Checkout { target })] if target == "trunk"
            ),
            "{fx:?}"
        );
    }

    #[test]
    fn commit_panel_offers_commit_or_says_why_not() {
        let on = |name: &str, staged, direct| {
            panel_state(
                &head_snap(HeadState::OnBranch { name: name.into() }, false, staged),
                &pol(direct),
                &names(),
            )
        };
        let p = on("feat/x", true, false);
        assert_eq!(p.kind, PanelKind::Commit);
        assert_eq!(p.detail.as_deref(), Some("on feat/x"));
        assert_eq!(
            p.summary.as_deref(),
            Some("2 staged: 1 modified, 1 renamed")
        );
        assert!(p.editor && p.explain.is_none() && p.has_button(Op::Commit));

        let p = on("main", true, false);
        assert!(!p.has_button(Op::Commit) && !p.editor);
        let e = p.explain.unwrap();
        assert_eq!(e.text, "default branch is read-only here");
        assert_eq!(e.link, Some(Link::RepoSetting));
        assert_eq!(Link::RepoSetting.label(), "repo setting");

        let p = on("main", true, true);
        assert!(p.has_button(Op::Commit) && p.explain.is_none());

        let p = on("feat/x", false, false);
        assert!(p.editor && !p.has_button(Op::Commit) && p.summary.is_none());
        let e = p.explain.unwrap();
        assert_eq!((e.text.as_str(), e.link), ("nothing staged", None));

        let p = on("main", false, false);
        assert_eq!(p.explain.unwrap().text, "default branch is read-only here");
    }

    #[test]
    fn staged_summary_counts_each_kind() {
        let ch = |kind| Change {
            path: "p".into(),
            kind,
            from: None,
        };
        assert_eq!(staged_summary(&[]), None);
        let all = [
            ChangeKind::TypeChanged,
            ChangeKind::Deleted,
            ChangeKind::Added,
            ChangeKind::Added,
            ChangeKind::Modified,
            ChangeKind::Renamed,
        ]
        .map(ch);
        assert_eq!(
            staged_summary(&all).as_deref(),
            Some("6 staged: 2 added, 1 modified, 1 deleted, 1 renamed, 1 type changed")
        );
    }

    #[test]
    fn rebase_panel_counts_steps_names_the_target_and_lists_conflicts() {
        let rebasing = |step, total| HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: Some("feat/x".into()),
            step,
            total,
        };
        let clean = panel_state(
            &head_snap(rebasing(Some(2), Some(5)), false, true),
            &pol(false),
            &names(),
        );
        assert_eq!(clean.kind, PanelKind::Rebase);
        assert_eq!(clean.title, "Rebasing feat/x");
        assert_eq!(clean.detail.as_deref(), Some("step 2/5 onto main"));
        let labels: Vec<_> = clean.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Continue", "Skip", "Abort rebase"]);
        assert!(clean.explain.is_none());

        let conflicted = panel_state(
            &head_snap(rebasing(Some(2), Some(5)), true, true),
            &pol(false),
            &names(),
        );
        let labels: Vec<_> = conflicted
            .buttons
            .iter()
            .map(|b| b.label.as_str())
            .collect();
        assert_eq!(labels, ["Skip", "Abort rebase"]);
        assert_eq!(
            conflicted.explain.unwrap().text,
            "resolve 2 conflicted file(s) and stage them to continue"
        );
        let rows: Vec<_> = conflicted
            .conflicts
            .iter()
            .map(|c| (c.path.as_str(), c.label))
            .collect();
        assert_eq!(
            rows,
            [("c.txt", "both modified"), ("d.txt", "deleted by them")]
        );

        let early = panel_state(
            &head_snap(rebasing(None, None), false, true),
            &pol(false),
            &HashMap::new(),
        );
        assert_eq!(early.detail.as_deref(), Some("onto c0ffee"));
        let anon = HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: None,
            step: None,
            total: None,
        };
        assert_eq!(
            panel_state(&head_snap(anon, false, true), &pol(false), &names()).title,
            "Rebasing"
        );
    }

    #[test]
    fn merge_and_other_stuck_panels_offer_only_their_way_out() {
        let merging = HeadState::Merging {
            into: "main".into(),
        };
        let p = panel_state(
            &head_snap(merging.clone(), false, true),
            &pol(false),
            &names(),
        );
        assert_eq!(
            (p.kind, p.title.as_str(), p.detail.as_deref()),
            (PanelKind::Merge, "Merging", Some("into main"))
        );
        let labels: Vec<_> = p.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Continue", "Abort merge"]);
        let p = panel_state(&head_snap(merging, true, true), &pol(false), &names());
        let labels: Vec<_> = p.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Abort merge"]);
        assert!(p.explain.is_some());

        for (head, title, abort, kind) in [
            (
                HeadState::Applying,
                "Applying patches (am)",
                Op::AmAbort,
                PanelKind::Other,
            ),
            (
                HeadState::CherryPicking,
                "Cherry-picking",
                Op::CherryPickAbort,
                PanelKind::Pick,
            ),
            (
                HeadState::Reverting,
                "Reverting",
                Op::RevertAbort,
                PanelKind::Other,
            ),
            (
                HeadState::Bisecting,
                "Bisecting",
                Op::BisectReset,
                PanelKind::Other,
            ),
        ] {
            let p = panel_state(&head_snap(head, true, true), &pol(false), &names());
            assert_eq!((p.kind, p.title.as_str()), (kind, title));
            let ops: Vec<_> = p.buttons.iter().map(|b| b.op).collect();
            assert_eq!(ops, [abort], "{title}");
            assert_eq!(p.conflicts.len(), 2);
            assert_eq!(p.explain.is_some(), kind == PanelKind::Pick, "{title}");
        }
    }

    #[test]
    fn a_stopped_sequence_panel_offers_its_own_abort_and_continue_once_resumable() {
        for (kind, title, go, abort) in [
            (
                SequenceKind::CherryPick,
                "Cherry-picking",
                Op::CherryPickContinue,
                Op::CherryPickAbort,
            ),
            (
                SequenceKind::Revert,
                "Reverting",
                Op::RevertContinue,
                Op::RevertAbort,
            ),
        ] {
            for resumable in [false, true] {
                let head = HeadState::Sequencing { kind, resumable };
                let p = panel_state(&head_snap(head, false, true), &pol(false), &names());
                let kind_of = if kind == SequenceKind::CherryPick {
                    PanelKind::Pick
                } else {
                    PanelKind::Other
                };
                assert_eq!((p.kind, p.title.as_str()), (kind_of, title));
                let got: Vec<_> = p.buttons.iter().map(|b| (b.op, b.label.as_str())).collect();
                let want = if resumable {
                    vec![
                        (go, "Continue"),
                        (
                            abort,
                            if abort == Op::RevertAbort {
                                "Abort revert"
                            } else {
                                "Abort cherry-pick"
                            },
                        ),
                    ]
                } else {
                    vec![(
                        abort,
                        if abort == Op::RevertAbort {
                            "Abort revert"
                        } else {
                            "Abort cherry-pick"
                        },
                    )]
                };
                assert_eq!(got, want, "{kind:?} {resumable}");
                assert!(p.detail.is_some());
            }
        }
        let head = HeadState::Sequencing {
            kind: SequenceKind::Unknown,
            resumable: true,
        };
        let p = panel_state(&head_snap(head, false, true), &pol(false), &names());
        assert_eq!(p.title, "Stopped between picks");
        let ops: Vec<_> = p.buttons.iter().map(|b| b.op).collect();
        assert_eq!(ops, [Op::CherryPickAbort]);
    }

    #[test]
    fn detached_panel_explains_and_offers_a_new_branch() {
        let head = HeadState::Detached {
            commit: "c0ffee1234567".into(),
        };
        let p = panel_state(&head_snap(head, false, true), &pol(false), &names());
        assert_eq!(
            (p.kind, p.title.as_str(), p.detail.as_deref()),
            (PanelKind::Detached, "Detached HEAD", Some("at c0ffee1"))
        );
        assert_eq!(p.buttons.len(), 2);
        assert_eq!(p.buttons[1].op, Op::CreateBranchForTask);
        assert_eq!(
            p.explain.unwrap().text,
            "commits made here belong to no branch"
        );
    }

    #[test]
    fn op_end_tells_a_stale_snapshot_from_a_failure() {
        let head = HeadState::OnBranch { name: "x".into() };
        assert_eq!(op_end("t", &head, Ok(OpOutcome::Done)), OpEnd::Done);
        let left = vec!["nested/".to_owned()];
        assert_eq!(
            op_end("t", &head, Ok(OpOutcome::Skipped(left.clone()))),
            OpEnd::Skipped(left)
        );
        assert_eq!(
            op_end(
                "t",
                &head,
                Ok(OpOutcome::Conflicted(vec![Conflict {
                    path: "a".into(),
                    kind: ConflictKind::BothModified
                }]))
            ),
            OpEnd::Conflicted(1)
        );
        let moved = ops::Error::NotAllowed {
            op: Op::Commit,
            head: HeadState::Merging { into: "x".into() },
        };
        assert_eq!(op_end("t", &head, Err(moved)), OpEnd::Stale);
        let refused = ops::Error::NotAllowed {
            op: Op::Commit,
            head: head.clone(),
        };
        let OpEnd::Failed(card) = op_end("Commit failed", &head, Err(refused)) else {
            panic!("a refusal for the same HEAD is a card");
        };
        assert_eq!(card.title, "Commit failed");
        let invalid = ops::Error::Invalid {
            what: "commit message",
            reason: "empty".into(),
        };
        assert!(matches!(op_end("t", &head, Err(invalid)), OpEnd::Failed(_)));
    }

    fn panel_model(head: HeadState, conflicted: bool) -> RepoModel {
        let mut m = RepoModel::default();
        m.update(Msg::Opened {
            snapshot: Arc::new(head_snap(head, conflicted, true)),
            policy: None,
            watch_error: None,
        });
        m
    }

    fn press(m: &mut RepoModel, generation: u64, act: PanelAct) -> Vec<Effect> {
        m.update(Msg::Panel { generation, act })
    }

    fn rebasing() -> HeadState {
        HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: None,
            step: Some(1),
            total: Some(2),
        }
    }

    #[test]
    fn msg_message_edited_keeps_the_draft_and_gates_commit() {
        let mut m = panel_model(
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            false,
        );
        assert_eq!(m.message(), "");
        let p = m.panel().unwrap();
        assert_eq!(p.buttons[0].blocked, Some("message is empty"));
        assert!(
            press(&mut m, 7, PanelAct::Op(Op::Commit)).is_empty(),
            "an empty message is not committed"
        );
        m.update(Msg::MessageEdited("  \n".into()));
        assert_eq!(
            m.panel().unwrap().buttons[0].blocked,
            Some("message is empty")
        );
        m.update(Msg::MessageEdited("Fix it".into()));
        assert_eq!(m.message(), "Fix it");
        assert_eq!(m.panel().unwrap().buttons[0].blocked, None);
    }

    #[test]
    fn msg_panel_commit_runs_against_the_latest_snapshot() {
        let mut m = panel_model(
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            false,
        );
        m.update(Msg::MessageEdited("Fix it".into()));
        let fx = press(&mut m, 7, PanelAct::Op(Op::Commit));
        let [Effect::PanelOp(snap, policy, OpRequest::Commit { message })] = fx.as_slice() else {
            panic!("{fx:?}");
        };
        assert_eq!((snap.generation, message.as_str()), (7, "Fix it"));
        assert_eq!(policy.default_branch, "main");
        assert!(m.panel().unwrap().running);
        assert_eq!(m.panel().unwrap().buttons[0].blocked, Some("running…"));
    }

    #[test]
    fn a_panel_press_from_an_older_snapshot_is_refused() {
        let mut m = panel_model(
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            false,
        );
        m.update(Msg::MessageEdited("Fix it".into()));
        let mut newer = head_snap(
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            false,
            true,
        );
        newer.generation = 8;
        m.update(Msg::Changed(Arc::new(newer)));
        let fx = press(&mut m, 7, PanelAct::Op(Op::Commit));
        assert!(fx.is_empty());
        assert_eq!(m.notice(), Some("state changed, refreshed"));
        assert!(m.panel().is_some_and(|p| !p.running));
        assert!(
            press(&mut m, 9, PanelAct::Op(Op::Commit)).is_empty(),
            "a future generation is no better"
        );
        assert_eq!(press(&mut m, 8, PanelAct::Op(Op::Commit)).len(), 1);
        assert_eq!(m.notice(), None);
    }

    #[test]
    fn a_stale_press_cannot_become_an_op_the_new_state_forbids() {
        let mut m = panel_model(rebasing(), false);
        m.update(Msg::Changed(Arc::new({
            let mut s = head_snap(rebasing(), true, true);
            s.generation = 8;
            s
        })));
        assert!(press(&mut m, 7, PanelAct::Op(Op::RebaseContinue)).is_empty());
        assert!(press(&mut m, 8, PanelAct::Op(Op::RebaseContinue)).is_empty());
        assert!(press(&mut m, 8, PanelAct::Op(Op::Commit)).is_empty());
        assert!(press(&mut m, 8, PanelAct::Op(Op::Stage)).is_empty());
        assert_eq!(press(&mut m, 8, PanelAct::Op(Op::RebaseAbort)).len(), 1);
    }

    #[test]
    fn only_one_panel_op_runs_at_a_time() {
        let mut m = panel_model(rebasing(), false);
        assert_eq!(press(&mut m, 7, PanelAct::Op(Op::RebaseSkip)).len(), 1);
        assert!(press(&mut m, 7, PanelAct::Op(Op::RebaseAbort)).is_empty());
        assert!(press(&mut m, 7, PanelAct::Stage("c.txt".into())).is_empty());
        assert_eq!(m.notice(), None);
    }

    #[test]
    fn msg_panel_stage_marks_a_listed_conflict_resolved() {
        let mut m = panel_model(rebasing(), true);
        let fx = press(&mut m, 7, PanelAct::Stage("c.txt".into()));
        assert!(matches!(
            fx.as_slice(),
            [Effect::PanelOp(_, _, OpRequest::Stage { paths })] if paths == &["c.txt".to_string()]
        ));
        let mut m = panel_model(rebasing(), true);
        assert!(press(&mut m, 7, PanelAct::Stage("not-listed.txt".into())).is_empty());
    }

    #[test]
    fn msg_panel_new_branch_points_to_the_board_without_running_an_op() {
        let mut m = panel_model(
            HeadState::Detached {
                commit: "c0ffee".into(),
            },
            false,
        );
        assert!(press(&mut m, 7, PanelAct::Op(Op::CreateBranchForTask)).is_empty());
        assert_eq!(m.notice(), Some(BOARD_BRANCH));
        assert!(m.panel().is_some_and(|p| !p.running));
        let mut on_branch = panel_model(
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            false,
        );
        assert!(press(&mut on_branch, 7, PanelAct::Op(Op::CreateBranchForTask)).is_empty());
        assert_eq!(on_branch.notice(), None, "not offered here");
    }

    #[test]
    fn msg_panel_end_failure_is_a_card_and_unlocks() {
        let mut m = panel_model(rebasing(), false);
        press(&mut m, 7, PanelAct::Op(Op::RebaseSkip));
        let card = ErrorCard::plain("RebaseSkip failed", "boom");
        m.update(Msg::PanelEnd(OpEnd::Failed(card.clone())));
        assert_eq!(m.errors, [card]);
        assert!(m.panel().is_some_and(|p| !p.running));
        m.update(Msg::PanelEnd(OpEnd::Done));
        assert!(m.notice().is_none() && m.errors.len() == 1);
    }

    #[test]
    fn msg_panel_end_done_waits_for_a_newer_snapshot() {
        let mut m = panel_model(rebasing(), false);
        press(&mut m, 7, PanelAct::Op(Op::RebaseSkip));
        m.update(Msg::PanelEnd(OpEnd::Done));
        assert!(
            m.panel().unwrap().running,
            "locked until the snapshot shows the result"
        );
        assert!(press(&mut m, 7, PanelAct::Op(Op::RebaseAbort)).is_empty());
        let mut next = head_snap(
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            false,
            true,
        );
        next.generation = 8;
        m.update(Msg::Changed(Arc::new(next)));
        assert!(!m.panel().unwrap().running);
    }

    #[test]
    fn msg_panel_end_after_the_snapshot_already_arrived_unlocks_at_once() {
        let mut m = panel_model(rebasing(), false);
        press(&mut m, 7, PanelAct::Op(Op::RebaseSkip));
        let mut next = head_snap(rebasing(), false, true);
        next.generation = 8;
        m.update(Msg::Changed(Arc::new(next)));
        assert!(m.panel().unwrap().running, "the op itself has not ended");
        m.update(Msg::PanelEnd(OpEnd::Done));
        assert!(!m.panel().unwrap().running);
    }

    #[test]
    fn msg_panel_end_commit_clears_the_draft_only_when_it_succeeds() {
        let mut m = panel_model(
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            false,
        );
        m.update(Msg::MessageEdited("Fix it".into()));
        let epoch = m.message_epoch();
        press(&mut m, 7, PanelAct::Op(Op::Commit));
        m.update(Msg::PanelEnd(OpEnd::Failed(ErrorCard::plain(
            "Commit failed",
            "hook",
        ))));
        assert_eq!((m.message(), m.message_epoch()), ("Fix it", epoch));
        press(&mut m, 7, PanelAct::Op(Op::Commit));
        m.update(Msg::PanelEnd(OpEnd::Done));
        assert_eq!(m.message(), "");
        assert_ne!(m.message_epoch(), epoch);
    }

    #[test]
    fn msg_panel_end_stale_and_conflicted_leave_a_notice() {
        let mut m = panel_model(rebasing(), false);
        press(&mut m, 7, PanelAct::Op(Op::RebaseSkip));
        m.update(Msg::PanelEnd(OpEnd::Stale));
        assert_eq!(m.notice(), Some("state changed, refreshed"));
        assert!(m.errors.is_empty(), "a stale snapshot is not an error card");
        assert!(m.panel().unwrap().running, "waits for the next snapshot");
        let mut m = panel_model(rebasing(), false);
        press(&mut m, 7, PanelAct::Op(Op::RebaseSkip));
        m.update(Msg::PanelEnd(OpEnd::Conflicted(3)));
        assert_eq!(m.notice(), Some("stopped on a conflict: 3 file(s)"));
    }

    #[test]
    fn the_status_items_name_the_branch_and_the_sync_without_the_generation() {
        let m = RepoModel::default();
        assert_eq!(m.head_text(), None);
        assert_eq!(m.status_branch(), "opening…");
        assert_eq!(m.status_sync(), None);
        let m = loaded();
        assert_eq!(m.head_text().as_deref(), Some("on feat/x"));
        assert_eq!(m.status_branch(), "feat/x");
        assert_eq!(m.status_sync().as_deref(), Some("↑2 ↓1"));
    }

    #[test]
    fn no_panel_before_the_first_snapshot() {
        assert!(RepoModel::default().panel().is_none());
        let mut m = RepoModel::default();
        assert!(press(&mut m, 0, PanelAct::Op(Op::Commit)).is_empty());
    }

    #[test]
    fn plain_ops_and_hunks_wait_while_a_panel_op_runs() {
        let mut m = loaded();
        m.update(Msg::MessageEdited("Fix it".into()));
        assert_eq!(press(&mut m, 1, PanelAct::Op(Op::Commit)).len(), 1);
        assert!(m.hunk_label().is_none(), "no hunk button while locked");
        assert!(!m.available(RepoAction::StageHunk, 0));
        assert!(m.update(Msg::Hunk(0, 0, 0)).is_empty());
        m.update(Msg::Pop(PopMsg::Toggle));
        let ask = PopMsg::RowMenu {
            generation: 1,
            name: "old".into(),
            remote: false,
            at: (0.0, 0.0),
        };
        m.update(Msg::Pop(ask));
        assert!(
            m.update(Msg::Pop(PopMsg::RowAct(RowAct::Delete)))
                .is_empty()
        );
        assert!(!m.available(RepoAction::Stage, 0));
        assert!(
            m.update(Msg::Action {
                action: RepoAction::Stage,
                top: 0
            })
            .is_empty()
        );
        m.update(Msg::PanelEnd(OpEnd::Failed(ErrorCard::plain(
            "Commit failed",
            "x",
        ))));
        assert_eq!(m.update(Msg::Hunk(0, 0, 0)).len(), 1, "unlocked again");
    }

    #[test]
    fn a_notice_does_not_outlive_its_snapshot() {
        let mut m = panel_model(rebasing(), false);
        press(&mut m, 3, PanelAct::Op(Op::RebaseSkip));
        assert_eq!(m.notice(), Some("state changed, refreshed"));
        let mut next = head_snap(rebasing(), false, true);
        next.generation = 8;
        m.update(Msg::Changed(Arc::new(next)));
        assert_eq!(m.notice(), None);
        press(&mut m, 3, PanelAct::Op(Op::RebaseSkip));
        assert!(m.notice().is_some());
        let mut older = head_snap(rebasing(), false, true);
        older.generation = 8;
        m.update(Msg::Changed(Arc::new(older)));
        assert!(
            m.notice().is_some(),
            "a snapshot that is not newer changes nothing"
        );
    }

    #[test]
    fn text_typed_after_the_press_survives_the_commit() {
        let mut m = panel_model(
            HeadState::OnBranch {
                name: "feat/x".into(),
            },
            false,
        );
        m.update(Msg::MessageEdited("Fix it".into()));
        let epoch = m.message_epoch();
        press(&mut m, 7, PanelAct::Op(Op::Commit));
        m.update(Msg::MessageEdited("Fix it\nand the next thing".into()));
        m.update(Msg::PanelEnd(OpEnd::Done));
        assert_eq!(m.message(), "Fix it\nand the next thing");
        assert_eq!(m.message_epoch(), epoch);
    }

    #[test]
    fn a_stopped_pick_is_a_pick_panel_that_resolves_with_an_agent() {
        let mut m = panel_model(HeadState::CherryPicking, true);
        let p = m.panel().unwrap();
        assert_eq!(p.kind, PanelKind::Pick);
        assert_eq!(p.detail.as_deref(), Some("stopped on a conflict"));
        assert!(p.explain.is_some(), "what to resolve");
        let ops: Vec<_> = p.buttons.iter().map(|b| b.op).collect();
        assert_eq!(ops, [Op::CherryPickAbort]);
        let g = m.latest();
        let fx = press(&mut m, g, PanelAct::Resolve);
        assert!(matches!(&fx[..], [Effect::Resolve(s)] if s.generation == g));
        let mut reverting = panel_model(HeadState::Reverting, true);
        let g = reverting.latest();
        assert!(press(&mut reverting, g, PanelAct::Resolve).is_empty());
    }

    #[test]
    fn resolve_with_agent_needs_the_latest_rebase_or_merge() {
        let mut m = panel_model(rebasing(), true);
        let g = m.latest();
        let fx = press(&mut m, g, PanelAct::Resolve);
        assert!(matches!(&fx[..], [Effect::Resolve(s)] if s.generation == g));
        assert!(press(&mut m, g + 1, PanelAct::Resolve).is_empty());
        assert_eq!(m.notice(), Some(STALE));
        let mut m = panel_model(HeadState::Merging { into: "dev".into() }, true);
        let g = m.latest();
        assert_eq!(press(&mut m, g, PanelAct::Resolve).len(), 1);
        let mut m = panel_model(HeadState::Bisecting, false);
        let g = m.latest();
        assert!(press(&mut m, g, PanelAct::Resolve).is_empty());
    }
}
