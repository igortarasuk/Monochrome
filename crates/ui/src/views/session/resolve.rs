use std::fmt::Write as _;

use mono_core::redact::Redacted;
use mono_git::state::{HeadState, Snapshot};

pub(crate) fn branch_of(head: &HeadState) -> Option<String> {
    let name = match head {
        HeadState::OnBranch { name } => name.as_str(),
        HeadState::Rebasing {
            head_name: Some(n), ..
        } => n.as_str(),
        HeadState::Merging { into } => into.as_str(),
        _ => return None,
    };
    let name = name.strip_prefix("refs/heads/").unwrap_or(name);
    (!name.is_empty()).then(|| name.to_owned())
}

fn op_line(head: &HeadState) -> Option<String> {
    Some(match head {
        HeadState::Rebasing {
            onto, step, total, ..
        } => match (step, total) {
            (Some(s), Some(t)) => format!("a rebase onto {onto}, stopped at step {s} of {t}"),
            _ => format!("a rebase onto {onto}"),
        },
        HeadState::Merging { into } => format!("a merge into {into}"),
        HeadState::CherryPicking => "a cherry-pick, stopped on a conflict".to_owned(),
        HeadState::Sequencing {
            kind: mono_git::state::SequenceKind::CherryPick,
            ..
        } => "a cherry-pick sequence, stopped between picks".to_owned(),
        _ => return None,
    })
}

/// Refs, branch names and paths the agent acts on: precise masking, so a hash stays whole.
fn named(text: &str) -> Redacted {
    Redacted::precise(text)
}

pub(super) fn block(s: &Snapshot) -> Option<String> {
    let op = op_line(&s.head)?;
    let mut out = String::from("## Resolve\n");
    let _ = writeln!(out, "- in progress: {}", named(&op));
    let _ = writeln!(out, "- head: {}", named(&head_words(&s.head)));
    out.push_str("- conflicted files:");
    if s.conflicted.is_empty() {
        out.push_str(" none");
    }
    for c in &s.conflicted {
        let _ = write!(out, "\n  - {} ({})", named(&c.path), c.kind.label());
    }
    out.push_str(
        "\n- resolve each file and stage it; continue, skip and abort \
         are the engineer's, from the panel",
    );
    if s.head == HeadState::CherryPicking {
        out.push_str(
            "\n- a stopped pick closes with `git commit --no-edit` once \
             staged; the panel's Continue then picks the rest",
        );
    }
    Some(out)
}

fn head_words(head: &HeadState) -> String {
    match branch_of(head) {
        Some(b) => format!("branch {b}"),
        None => "no branch".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use mono_git::state::{Conflict, ConflictKind};

    use super::*;

    fn snap(head: HeadState, conflicted: Vec<Conflict>) -> Snapshot {
        Snapshot {
            generation: 1,
            head,
            staged: vec![],
            unstaged: vec![],
            untracked: vec![],
            conflicted,
            ahead: 0,
            behind: 0,
            upstream_gone: false,
            upstream: None,
            stamps: std::collections::BTreeMap::default(),
        }
    }

    fn rebasing(step: Option<u32>) -> HeadState {
        HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: Some("refs/heads/feat/x".into()),
            step,
            total: Some(5),
        }
    }

    #[test]
    fn branch_of_reads_each_state() {
        let on = HeadState::OnBranch {
            name: "main".into(),
        };
        assert_eq!(branch_of(&on).as_deref(), Some("main"));
        assert_eq!(branch_of(&rebasing(None)).as_deref(), Some("feat/x"));
        let merging = HeadState::Merging { into: "dev".into() };
        assert_eq!(branch_of(&merging).as_deref(), Some("dev"));
        assert_eq!(branch_of(&HeadState::Bisecting), None);
        let empty = HeadState::OnBranch {
            name: String::new(),
        };
        assert_eq!(branch_of(&empty), None);
    }

    #[test]
    fn op_line_names_rebase_and_merge_only() {
        assert_eq!(
            op_line(&rebasing(Some(2))).as_deref(),
            Some("a rebase onto c0ffee, stopped at step 2 of 5")
        );
        assert_eq!(
            op_line(&rebasing(None)).as_deref(),
            Some("a rebase onto c0ffee")
        );
        let merging = HeadState::Merging { into: "dev".into() };
        assert_eq!(op_line(&merging).as_deref(), Some("a merge into dev"));
        assert_eq!(op_line(&HeadState::Applying), None);
        let pick = op_line(&HeadState::CherryPicking);
        assert_eq!(
            pick.as_deref(),
            Some("a cherry-pick, stopped on a conflict")
        );
        let between = HeadState::Sequencing {
            kind: mono_git::state::SequenceKind::CherryPick,
            resumable: true,
        };
        assert!(op_line(&between).unwrap().contains("between picks"));
        let revert = HeadState::Sequencing {
            kind: mono_git::state::SequenceKind::Revert,
            resumable: true,
        };
        assert_eq!(op_line(&revert), None, "Sync never reverts");
    }

    #[test]
    fn a_stopped_pick_tells_the_agent_how_it_closes() {
        let s = snap(
            HeadState::CherryPicking,
            vec![Conflict {
                path: "a.txt".into(),
                kind: ConflictKind::BothModified,
            }],
        );
        let b = block(&s).unwrap();
        assert!(b.contains("- in progress: a cherry-pick, stopped on a conflict"));
        assert!(b.contains("git commit --no-edit"), "{b}");
        let rebase = block(&snap(rebasing(Some(1)), vec![])).unwrap();
        assert!(!rebase.contains("git commit"), "{rebase}");
    }

    #[test]
    fn block_lists_the_op_head_and_conflicts() {
        let s = snap(
            rebasing(Some(2)),
            vec![Conflict {
                path: "src/a.rs".into(),
                kind: ConflictKind::BothModified,
            }],
        );
        let b = block(&s).unwrap();
        assert!(b.starts_with("## Resolve\n"));
        assert!(b.contains("- in progress: a rebase onto c0ffee, stopped at step 2 of 5"));
        assert!(b.contains("- head: branch feat/x"));
        assert!(b.contains("  - src/a.rs (both modified)"));
        assert!(b.contains("the engineer's, from the panel"));
        let none = snap(HeadState::Merging { into: "dev".into() }, vec![]);
        assert!(block(&none).unwrap().contains("- conflicted files: none"));
        let off = snap(
            HeadState::Detached {
                commit: "ab".into(),
            },
            vec![],
        );
        assert_eq!(block(&off), None);
        assert_eq!(head_words(&HeadState::Bisecting), "no branch");
    }

    #[test]
    fn a_hash_in_the_target_branch_or_path_reaches_the_agent_whole() {
        let onto = "9fceb02d0ae598e95dc970b74767f19372d61af8";
        let branch = "fix/rollout_20241105a_mainnet_validators";
        let path = "deploy/geth-mainnet-7c9d8f6b5-abcde/values.yaml";
        let head = HeadState::Rebasing {
            onto: onto.into(),
            head_name: Some(format!("refs/heads/{branch}")),
            step: None,
            total: None,
        };
        let s = snap(
            head,
            vec![Conflict {
                path: path.into(),
                kind: ConflictKind::BothModified,
            }],
        );
        let b = block(&s).unwrap();
        for whole in [onto, branch, path] {
            assert!(b.contains(whole), "{whole}: {b}");
        }
        let leaked = snap(
            HeadState::Merging {
                into: "TOKEN=abc123fake".into(),
            },
            vec![],
        );
        assert!(!block(&leaked).unwrap().contains("abc123fake"));
    }
}
