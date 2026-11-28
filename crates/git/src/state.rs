use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadState {
    OnBranch {
        name: String,
    },
    Detached {
        commit: String,
    },
    Rebasing {
        onto: String,
        head_name: Option<String>,
        step: Option<u32>,
        total: Option<u32>,
    },
    Applying,
    Merging {
        into: String,
    },
    CherryPicking,
    Reverting,
    Sequencing {
        kind: SequenceKind,
        #[serde(default)]
        resumable: bool,
    },
    Bisecting,
    NoRepo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SequenceKind {
    CherryPick,
    Revert,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub generation: u64,
    pub head: HeadState,
    pub staged: Vec<Change>,
    pub unstaged: Vec<Change>,
    pub untracked: Vec<String>,
    pub conflicted: Vec<Conflict>,
    pub ahead: u32,
    pub behind: u32,
    pub upstream_gone: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stamps: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    BothModified,
    DeletedByUs,
    DeletedByThem,
    AddedByBoth,
    AddedByUs,
    AddedByThem,
    BothDeleted,
}

impl ConflictKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::BothModified => "both modified",
            Self::DeletedByUs => "deleted by us",
            Self::DeletedByThem => "deleted by them",
            Self::AddedByBoth => "added by both",
            Self::AddedByUs => "added by us",
            Self::AddedByThem => "added by them",
            Self::BothDeleted => "both deleted",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub path: String,
    pub kind: ConflictKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub kind: ChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    TypeChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Commit,
    Stage,
    Unstage,
    Discard,
    Amend,
    Push,
    Pull,
    Fetch,
    CreateMr,
    CreateBranchForTask,
    SwitchBranch,
    RebaseContinue,
    RebaseSkip,
    RebaseAbort,
    MergeContinue,
    MergeAbort,
    AmAbort,
    CherryPickContinue,
    CherryPickAbort,
    RevertContinue,
    RevertAbort,
    BisectReset,
    ResolveConflicts,
    Checkout,
    DeleteBranch,
    Sync,
}

impl Snapshot {
    pub fn no_repo(generation: u64) -> Self {
        Self {
            generation,
            head: HeadState::NoRepo,
            staged: Vec::new(),
            unstaged: Vec::new(),
            untracked: Vec::new(),
            conflicted: Vec::new(),
            ahead: 0,
            behind: 0,
            upstream_gone: false,
            upstream: None,
            stamps: BTreeMap::new(),
        }
    }

    pub fn tracked(&self) -> bool {
        self.head != HeadState::NoRepo
    }

    pub fn head_unpublished(&self) -> bool {
        match &self.upstream {
            None => true,
            Some(_) => !self.upstream_gone && self.ahead > 0,
        }
    }

    pub fn allowed(&self, on_default_branch: bool, direct_commits_allowed: bool) -> Vec<Op> {
        use Op::{
            AmAbort, Amend, BisectReset, Checkout, CherryPickAbort, CherryPickContinue, Commit,
            CreateBranchForTask, CreateMr, DeleteBranch, Discard, Fetch, MergeAbort, MergeContinue,
            Pull, Push, RebaseAbort, RebaseContinue, RebaseSkip, ResolveConflicts, RevertAbort,
            RevertContinue, Stage, SwitchBranch, Sync, Unstage,
        };
        match &self.head {
            HeadState::OnBranch { .. } => {
                let mut ops = vec![
                    Stage,
                    Unstage,
                    Discard,
                    Fetch,
                    CreateBranchForTask,
                    SwitchBranch,
                    DeleteBranch,
                ];
                if self.upstream.is_some() && !self.upstream_gone {
                    ops.push(Pull);
                }
                if !on_default_branch || direct_commits_allowed {
                    ops.push(Push);
                    ops.push(CreateMr);
                    ops.push(Sync);
                    if self.head_unpublished() {
                        ops.push(Amend);
                    }
                    if !self.staged.is_empty() {
                        ops.push(Commit);
                    }
                }
                ops
            }
            HeadState::NoRepo => Vec::new(),
            HeadState::Detached { .. } => vec![Checkout, CreateBranchForTask, Fetch],
            HeadState::Rebasing { .. } => {
                let mut ops = vec![Stage, Unstage, Discard, RebaseAbort, RebaseSkip, Fetch];
                if self.conflicted.is_empty() {
                    ops.push(RebaseContinue);
                } else {
                    ops.push(ResolveConflicts);
                }
                ops
            }
            HeadState::Merging { .. } => {
                if self.conflicted.is_empty() {
                    vec![Stage, Unstage, Discard, MergeContinue, MergeAbort, Fetch]
                } else {
                    vec![Stage, Unstage, Discard, ResolveConflicts, MergeAbort, Fetch]
                }
            }
            HeadState::Applying => vec![ResolveConflicts, AmAbort],
            HeadState::CherryPicking => vec![ResolveConflicts, CherryPickAbort],
            HeadState::Reverting => vec![ResolveConflicts, RevertAbort],
            HeadState::Sequencing { kind, resumable } => {
                let (go, abort) = match kind {
                    SequenceKind::CherryPick => (Some(CherryPickContinue), CherryPickAbort),
                    SequenceKind::Revert => (Some(RevertContinue), RevertAbort),
                    SequenceKind::Unknown => (None, CherryPickAbort),
                };
                match go {
                    Some(go) if *resumable => vec![go, abort],
                    _ => vec![abort],
                }
            }
            HeadState::Bisecting => vec![ResolveConflicts, BisectReset],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(head: HeadState) -> Snapshot {
        Snapshot {
            generation: 1,
            head,
            staged: vec![Change {
                path: "a".into(),
                kind: ChangeKind::Modified,
                from: None,
            }],
            unstaged: vec![],
            untracked: vec![],
            conflicted: vec![],
            ahead: 0,
            behind: 0,
            upstream_gone: false,
            upstream: Some("origin/main".into()),
            stamps: BTreeMap::new(),
        }
    }

    #[test]
    fn without_a_repository_nothing_is_changed_and_no_op_is_allowed() {
        let s = Snapshot::no_repo(7);
        assert_eq!(s.generation, 7);
        assert!(!s.tracked());
        assert!(
            snap(HeadState::OnBranch {
                name: "main".into()
            })
            .tracked()
        );
        assert!(s.staged.is_empty() && s.unstaged.is_empty() && s.untracked.is_empty());
        assert!(s.conflicted.is_empty() && s.stamps.is_empty());
        assert_eq!((s.ahead, s.behind, s.upstream.clone()), (0, 0, None));
        assert!(!s.upstream_gone);
        for on_default in [true, false] {
            for direct in [true, false] {
                assert_eq!(s.allowed(on_default, direct), Vec::new());
            }
        }
    }

    #[test]
    fn every_conflict_kind_has_a_distinct_label() {
        use ConflictKind::*;
        let all = [
            (BothModified, "both modified"),
            (DeletedByUs, "deleted by us"),
            (DeletedByThem, "deleted by them"),
            (AddedByBoth, "added by both"),
            (AddedByUs, "added by us"),
            (AddedByThem, "added by them"),
            (BothDeleted, "both deleted"),
        ];
        for (k, l) in all {
            assert_eq!(k.label(), l);
        }
    }

    #[test]
    fn commit_is_not_offered_mid_rebase() {
        let s = snap(HeadState::Rebasing {
            onto: "main".into(),
            head_name: None,
            step: Some(1),
            total: Some(3),
        });
        assert!(!s.allowed(false, false).contains(&Op::Commit));
        assert!(s.allowed(false, false).contains(&Op::RebaseContinue));
    }

    #[test]
    fn commit_on_default_branch_needs_explicit_permission() {
        let s = snap(HeadState::OnBranch {
            name: "main".into(),
        });
        assert!(!s.allowed(true, false).contains(&Op::Commit));
        assert!(s.allowed(true, true).contains(&Op::Commit));
    }

    fn on_main() -> HeadState {
        HeadState::OnBranch {
            name: "main".into(),
        }
    }

    #[test]
    fn commit_needs_staged_changes() {
        let mut s = snap(on_main());
        assert!(s.allowed(false, false).contains(&Op::Commit));
        s.unstaged = std::mem::take(&mut s.staged);
        assert!(!s.allowed(false, false).contains(&Op::Commit));
    }

    #[test]
    fn amend_needs_a_head_commit_not_on_the_upstream() {
        let mut s = snap(on_main());
        let amend = |s: &Snapshot| s.allowed(false, false).contains(&Op::Amend);
        assert!(!amend(&s), "on the upstream: pushed");
        s.ahead = 2;
        assert!(amend(&s), "ahead of the upstream: unpublished");
        s.upstream_gone = true;
        s.ahead = 0;
        assert!(!amend(&s), "upstream gone: was pushed");
        s.upstream_gone = false;
        s.upstream = None;
        assert!(amend(&s), "no upstream: never pushed");
    }

    #[test]
    fn push_follows_the_default_branch_rule() {
        let s = snap(on_main());
        assert!(!s.allowed(true, false).contains(&Op::Push));
        assert!(s.allowed(true, true).contains(&Op::Push));
        assert!(s.allowed(false, false).contains(&Op::Push));
    }

    #[test]
    fn pull_needs_a_live_upstream() {
        let mut s = snap(on_main());
        assert!(s.allowed(false, false).contains(&Op::Pull));
        s.upstream_gone = true;
        assert!(!s.allowed(false, false).contains(&Op::Pull), "gone");
        s.upstream_gone = false;
        s.upstream = None;
        assert!(!s.allowed(false, false).contains(&Op::Pull), "none");
        assert!(s.allowed(true, false).contains(&Op::Fetch));
    }

    #[test]
    fn create_mr_goes_where_push_goes_and_fetch_is_read_only() {
        for (on_default, direct) in [(false, false), (true, false), (true, true)] {
            let ops = snap(on_main()).allowed(on_default, direct);
            assert_eq!(
                ops.contains(&Op::CreateMr),
                ops.contains(&Op::Push),
                "{on_default} {direct}"
            );
        }
        let detached = snap(HeadState::Detached { commit: "c".into() }).allowed(false, false);
        assert!(detached.contains(&Op::Fetch) && !detached.contains(&Op::Pull));
        let rebasing = snap(HeadState::Rebasing {
            onto: "main".into(),
            head_name: None,
            step: None,
            total: None,
        })
        .allowed(false, true);
        assert!(
            rebasing.contains(&Op::Fetch),
            "fetch touches only refs/remotes"
        );
        for op in [Op::Pull, Op::Push, Op::CreateMr] {
            assert!(!rebasing.contains(&op), "{op:?} mid-rebase");
        }
        let merging = snap(HeadState::Merging {
            into: "main".into(),
        })
        .allowed(false, true);
        assert!(merging.contains(&Op::Fetch) && !merging.contains(&Op::Pull));
        assert!(
            !snap(HeadState::Applying)
                .allowed(false, true)
                .contains(&Op::Fetch)
        );
    }

    #[test]
    fn rebase_skip_is_offered_while_conflicted() {
        let mut s = snap(HeadState::Rebasing {
            onto: "main".into(),
            head_name: None,
            step: Some(1),
            total: Some(2),
        });
        s.conflicted = vec![Conflict {
            path: "a".into(),
            kind: ConflictKind::BothModified,
        }];
        let ops = s.allowed(false, false);
        assert!(ops.contains(&Op::RebaseSkip));
        assert!(!ops.contains(&Op::RebaseContinue));
        assert!(ops.contains(&Op::Stage) && ops.contains(&Op::Unstage));
    }

    #[test]
    fn discard_goes_with_stage_and_amend_with_push() {
        use Op::*;
        let detached = snap(HeadState::Detached { commit: "c".into() });
        let ops = detached.allowed(false, false);
        assert!(!ops.contains(&Discard) && !ops.contains(&Amend));
        let mut branch = snap(HeadState::OnBranch {
            name: "feat".into(),
        });
        branch.ahead = 1;
        for (on_default, direct, amend) in [
            (false, false, true),
            (true, false, false),
            (true, true, true),
        ] {
            let ops = branch.allowed(on_default, direct);
            assert!(ops.contains(&Discard) && ops.contains(&Stage));
            assert_eq!(ops.contains(&Amend), amend, "{on_default} {direct}");
            assert_eq!(ops.contains(&Amend), ops.contains(&Push));
        }
        let merging = snap(HeadState::Merging {
            into: "main".into(),
        });
        assert!(merging.allowed(false, false).contains(&Discard));
        assert!(!merging.allowed(false, false).contains(&Amend));
    }

    #[test]
    fn stage_is_offered_mid_merge() {
        let mut s = snap(HeadState::Merging {
            into: "main".into(),
        });
        s.conflicted = vec![Conflict {
            path: "a".into(),
            kind: ConflictKind::BothModified,
        }];
        assert!(s.allowed(false, false).contains(&Op::Stage));
    }

    #[test]
    fn each_stuck_state_offers_only_its_own_abort() {
        use Op::*;
        let aborts = [AmAbort, CherryPickAbort, RevertAbort, BisectReset];
        let cases = [
            (HeadState::Applying, AmAbort),
            (HeadState::CherryPicking, CherryPickAbort),
            (HeadState::Reverting, RevertAbort),
            (HeadState::Bisecting, BisectReset),
        ];
        for (head, abort) in cases {
            let ops = snap(head.clone()).allowed(false, false);
            assert_eq!(ops, vec![ResolveConflicts, abort], "{head:?}");
        }
        for head in [
            on_main(),
            HeadState::Detached { commit: "c".into() },
            HeadState::Merging {
                into: "main".into(),
            },
            HeadState::Rebasing {
                onto: "main".into(),
                head_name: None,
                step: Some(1),
                total: Some(2),
            },
        ] {
            let ops = snap(head).allowed(false, false);
            assert!(aborts.iter().all(|a| !ops.contains(a)));
        }
    }

    #[test]
    fn a_stopped_sequence_offers_its_abort_and_continue_only_once_resumable() {
        use Op::*;
        let table = [
            (
                SequenceKind::CherryPick,
                CherryPickContinue,
                CherryPickAbort,
            ),
            (SequenceKind::Revert, RevertContinue, RevertAbort),
        ];
        for (kind, go, abort) in table {
            let mut s = snap(HeadState::Sequencing {
                kind,
                resumable: false,
            });
            for direct in [false, true] {
                for on_default in [false, true] {
                    assert_eq!(s.allowed(on_default, direct), [abort], "{kind:?}");
                }
            }
            s.conflicted = vec![Conflict {
                path: "a".into(),
                kind: ConflictKind::BothModified,
            }];
            assert_eq!(s.allowed(false, false), [abort], "{kind:?} with conflicts");
            s.head = HeadState::Sequencing {
                kind,
                resumable: true,
            };
            assert_eq!(s.allowed(false, false), [go, abort], "{kind:?} resumable");
        }
        let s = snap(HeadState::Sequencing {
            kind: SequenceKind::Unknown,
            resumable: true,
        });
        assert_eq!(s.allowed(false, false), [CherryPickAbort]);
    }
}
