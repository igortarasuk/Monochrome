use mono_git::state::{HeadState, SequenceKind, Snapshot};

pub(crate) const NO_REPO: &str = "no git repository";

pub(crate) fn short_id(s: &str) -> String {
    if s.len() >= 12 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        s[..7].to_owned()
    } else {
        s.to_owned()
    }
}

pub(crate) fn head_words(head: &HeadState, name_of: impl Fn(&str) -> Option<String>) -> String {
    match head {
        HeadState::OnBranch { name } => format!("on {name}"),
        HeadState::Detached { commit } => format!("detached at {}", short_id(commit)),
        HeadState::Rebasing {
            onto,
            head_name,
            step,
            total,
        } => {
            let onto = name_of(onto).unwrap_or_else(|| short_id(onto));
            let what = head_name
                .as_ref()
                .map_or_else(|| "rebasing".into(), |h| format!("rebasing {h}"));
            match (step, total) {
                (Some(s), Some(t)) => format!("{what} {s}/{t} onto {onto}"),
                _ => format!("{what} onto {onto}"),
            }
        }
        HeadState::Applying => "applying patches (am)".into(),
        HeadState::Merging { into } => format!("merging into {into}"),
        HeadState::CherryPicking => "cherry-picking".into(),
        HeadState::Reverting => "reverting".into(),
        HeadState::Sequencing { kind, .. } => match kind {
            SequenceKind::CherryPick => "cherry-picking, between picks".into(),
            SequenceKind::Revert => "reverting, between picks".into(),
            SequenceKind::Unknown => "stopped between picks".into(),
        },
        HeadState::Bisecting => "bisecting".into(),
        HeadState::NoRepo => NO_REPO.into(),
    }
}

pub(super) fn sync_words(snapshot: &Snapshot) -> Option<String> {
    if snapshot.upstream_gone {
        Some("upstream gone".into())
    } else if snapshot.ahead > 0 || snapshot.behind > 0 {
        Some(format!("↑{} ↓{}", snapshot.ahead, snapshot.behind))
    } else {
        None
    }
}

pub(super) fn branch_words(head: &HeadState, name_of: impl Fn(&str) -> Option<String>) -> String {
    match head {
        HeadState::OnBranch { name } => name.clone(),
        other => head_words(other, name_of),
    }
}

pub(crate) fn chip_words(head: &HeadState) -> String {
    match head {
        HeadState::OnBranch { name } => name.clone(),
        HeadState::Detached { commit } => format!("detached @{}", short_id(commit)),
        HeadState::Rebasing {
            step: Some(s),
            total: Some(t),
            ..
        } => format!("rebasing {s}/{t}"),
        HeadState::Rebasing { .. } => "rebasing".into(),
        HeadState::Applying => "applying".into(),
        HeadState::Merging { .. } => "merging".into(),
        HeadState::CherryPicking
        | HeadState::Sequencing {
            kind: SequenceKind::CherryPick,
            ..
        } => "cherry-picking".into(),
        HeadState::Reverting
        | HeadState::Sequencing {
            kind: SequenceKind::Revert,
            ..
        } => "reverting".into(),
        HeadState::Sequencing { .. } => "stopped".into(),
        HeadState::Bisecting => "bisecting".into(),
        HeadState::NoRepo => NO_REPO.into(),
    }
}

pub(crate) fn age(now_unix: i64, then_unix: i64) -> String {
    let s = (now_unix - then_unix).max(0);
    match s {
        0..60 => "just now".into(),
        60..3_600 => format!("{} min ago", s / 60),
        3_600..86_400 => format!("{} h ago", s / 3_600),
        86_400..2_592_000 => format!("{} d ago", s / 86_400),
        2_592_000..31_536_000 => format!("{} mo ago", s / 2_592_000),
        _ => format!("{} y ago", s / 31_536_000),
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::snap;
    use super::*;

    #[test]
    fn head_state_in_words() {
        let none = |_: &str| None;
        let main_at = |id: &str| {
            (id == "c0ffee0000000000000000000000000000000000").then(|| "main".to_string())
        };
        assert_eq!(
            head_words(
                &HeadState::OnBranch {
                    name: "feat/x".into()
                },
                none
            ),
            "on feat/x"
        );
        let rebasing = HeadState::Rebasing {
            onto: "c0ffee0000000000000000000000000000000000".into(),
            head_name: None,
            step: Some(2),
            total: Some(5),
        };
        assert_eq!(head_words(&rebasing, main_at), "rebasing 2/5 onto main");
        assert_eq!(head_words(&rebasing, none), "rebasing 2/5 onto c0ffee0");
        let named = HeadState::Rebasing {
            onto: "main".into(),
            head_name: Some("feat/x".into()),
            step: None,
            total: None,
        };
        assert_eq!(head_words(&named, none), "rebasing feat/x onto main");
        assert_eq!(
            head_words(
                &HeadState::Merging {
                    into: "main".into()
                },
                none
            ),
            "merging into main"
        );
        assert_eq!(
            head_words(
                &HeadState::Detached {
                    commit: "abc1234def5678abc1234def5678abc1234def56".into()
                },
                none
            ),
            "detached at abc1234"
        );
        assert_eq!(
            head_words(&HeadState::CherryPicking, none),
            "cherry-picking"
        );
        assert_eq!(head_words(&HeadState::Reverting, none), "reverting");
        for (kind, words) in [
            (SequenceKind::CherryPick, "cherry-picking, between picks"),
            (SequenceKind::Revert, "reverting, between picks"),
            (SequenceKind::Unknown, "stopped between picks"),
        ] {
            assert_eq!(
                head_words(
                    &HeadState::Sequencing {
                        kind,
                        resumable: false
                    },
                    none
                ),
                words
            );
        }
        assert_eq!(head_words(&HeadState::Bisecting, none), "bisecting");
        assert_eq!(
            head_words(&HeadState::Applying, none),
            "applying patches (am)"
        );
    }

    #[test]
    fn the_chip_names_the_branch_or_the_state_in_a_word_or_two() {
        let id = "abc1234def5678900000000000000000000000ff".to_owned();
        let seq = |kind| HeadState::Sequencing {
            kind,
            resumable: false,
        };
        for (head, want) in [
            (
                HeadState::OnBranch {
                    name: "feat/x".into(),
                },
                "feat/x",
            ),
            (
                HeadState::Detached { commit: id.clone() },
                "detached @abc1234",
            ),
            (
                HeadState::Rebasing {
                    onto: id.clone(),
                    head_name: Some("feat/x".into()),
                    step: Some(3),
                    total: Some(7),
                },
                "rebasing 3/7",
            ),
            (
                HeadState::Rebasing {
                    onto: id,
                    head_name: None,
                    step: None,
                    total: Some(7),
                },
                "rebasing",
            ),
            (
                HeadState::Merging {
                    into: "main".into(),
                },
                "merging",
            ),
            (HeadState::Applying, "applying"),
            (HeadState::CherryPicking, "cherry-picking"),
            (seq(SequenceKind::CherryPick), "cherry-picking"),
            (HeadState::Reverting, "reverting"),
            (seq(SequenceKind::Revert), "reverting"),
            (seq(SequenceKind::Unknown), "stopped"),
            (HeadState::Bisecting, "bisecting"),
            (HeadState::NoRepo, NO_REPO),
        ] {
            assert_eq!(chip_words(&head), want, "{head:?}");
        }
    }

    #[test]
    fn a_folder_without_a_repository_says_so_in_both_places() {
        let none = |_: &str| None;
        assert_eq!(head_words(&HeadState::NoRepo, none), NO_REPO);
        assert_eq!(chip_words(&HeadState::NoRepo), NO_REPO);
        assert_eq!(NO_REPO, "no git repository");
    }

    #[test]
    fn sync_words_show_ahead_behind_or_gone() {
        let mut s = snap();
        assert_eq!(sync_words(&s).as_deref(), Some("↑2 ↓1"));
        s.upstream_gone = true;
        s.ahead = 0;
        s.behind = 0;
        assert_eq!(sync_words(&s).as_deref(), Some("upstream gone"));
        s.upstream_gone = false;
        assert_eq!(sync_words(&s), None);
    }

    #[test]
    fn branch_words_name_the_branch_or_the_state() {
        let on = HeadState::OnBranch {
            name: "feat/x".into(),
        };
        assert_eq!(branch_words(&on, |_| None), "feat/x");
        let merging = HeadState::Merging {
            into: "main".into(),
        };
        assert_eq!(branch_words(&merging, |_| None), "merging into main");
        let rebasing = HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: Some("feat/x".into()),
            step: Some(1),
            total: Some(2),
        };
        assert_eq!(
            branch_words(&rebasing, |_| Some("main".into())),
            "rebasing feat/x 1/2 onto main"
        );
    }

    #[test]
    fn ages() {
        assert_eq!(age(100, 90), "just now");
        assert_eq!(age(1000, 100), "15 min ago");
        assert_eq!(age(7_200, 0), "2 h ago");
        assert_eq!(age(3 * 86_400, 0), "3 d ago");
        assert_eq!(age(65 * 86_400, 0), "2 mo ago");
        assert_eq!(age(800 * 86_400, 0), "2 y ago");
        assert_eq!(age(0, 100), "just now");
    }

    #[test]
    fn short_ids() {
        assert_eq!(short_id("0123456789abcdef"), "0123456");
        assert_eq!(short_id("main"), "main");
    }
}
