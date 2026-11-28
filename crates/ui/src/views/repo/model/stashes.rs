use std::collections::{HashMap, HashSet};

use mono_git::parse::stash::Stash;
use mono_git::state::{HeadState, Op, Snapshot};

use super::panels::OpEnd;
use super::words::{age, head_words};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StashRow {
    pub index: u32,
    pub oid: String,
    pub message: String,
    pub age: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StashDoc {
    pub rows: Vec<StashRow>,
}

pub(crate) fn stash_row(s: &Stash, now_unix: i64) -> StashRow {
    StashRow {
        index: s.index,
        oid: s.oid.clone(),
        message: s.message.clone(),
        age: age(now_unix, s.time),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stat {
    Loading,
    Ready(String),
    Failed(String),
}

pub(super) const STAT_LINES: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StashLine {
    Row(usize),
    Note { text: String, error: bool },
}

pub(super) fn stash_lines(
    doc: &StashDoc,
    expanded: &HashSet<String>,
    stats: &HashMap<String, Stat>,
) -> Vec<StashLine> {
    let note = |text: String, error| StashLine::Note { text, error };
    let mut out = Vec::new();
    for (ix, row) in doc.rows.iter().enumerate() {
        out.push(StashLine::Row(ix));
        if !expanded.contains(&row.oid) {
            continue;
        }
        match stats.get(&row.oid) {
            None | Some(Stat::Loading) => out.push(note("reading…".into(), false)),
            Some(Stat::Failed(why)) => out.push(note(why.clone(), true)),
            Some(Stat::Ready(text)) => {
                let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                if lines.is_empty() {
                    out.push(note("no changes".into(), false));
                }
                out.extend(
                    lines
                        .iter()
                        .take(STAT_LINES)
                        .map(|l| note((*l).into(), false)),
                );
                if lines.len() > STAT_LINES {
                    let more = format!("… {} more", lines.len() - STAT_LINES);
                    out.push(note(more, false));
                }
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StashVerb {
    Push,
    Apply,
    Pop,
    Drop,
}

impl StashVerb {
    pub(crate) fn word(self) -> &'static str {
        match self {
            StashVerb::Push => "stash",
            StashVerb::Apply => "apply",
            StashVerb::Pop => "pop",
            StashVerb::Drop => "drop",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StashJob {
    Push { message: String, untracked: bool },
    Apply { index: u32, oid: String },
    Pop { index: u32, oid: String },
    Drop { index: u32, oid: String },
}

impl StashJob {
    pub(crate) fn verb(&self) -> StashVerb {
        match self {
            StashJob::Push { .. } => StashVerb::Push,
            StashJob::Apply { .. } => StashVerb::Apply,
            StashJob::Pop { .. } => StashVerb::Pop,
            StashJob::Drop { .. } => StashVerb::Drop,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StashEnd {
    Nothing,
    Ended(OpEnd, Option<u64>),
}

pub(super) fn stash_refusal(snapshot: &Snapshot, allowed: &[Op]) -> Option<String> {
    if !matches!(snapshot.head, HeadState::OnBranch { .. }) {
        let state = head_words(&snapshot.head, |_| None);
        return Some(format!("Stash: not while {state}; get back on a branch"));
    }
    if allowed.contains(&Op::Stage) {
        None
    } else {
        Some("Stash: not allowed in this repository state".into())
    }
}

pub(crate) fn push_refusal(snapshot: &Snapshot, allowed: &[Op], untracked: bool) -> Option<String> {
    if let Some(why) = stash_refusal(snapshot, allowed) {
        return Some(why);
    }
    if !snapshot.conflicted.is_empty() {
        return Some("Stash: resolve the conflicts first".into());
    }
    let tracked = !snapshot.staged.is_empty() || !snapshot.unstaged.is_empty();
    let new_files = !snapshot.untracked.is_empty();
    match (tracked, new_files, untracked) {
        (true, _, _) | (_, true, true) => None,
        (false, true, false) => Some("Stash: only new files; tick include untracked".into()),
        (false, false, _) => Some("Stash: no changes to stash".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{at, snap};
    use super::*;
    use mono_git::state::{Change, ChangeKind};

    fn on(head: HeadState, unstaged: bool, untracked: bool, conflicted: bool) -> Snapshot {
        let mut s = (*at(1)).clone();
        s.head = head;
        s.staged.clear();
        s.unstaged.clear();
        s.untracked.clear();
        s.conflicted.clear();
        if unstaged {
            s.unstaged.push(Change {
                path: "a".into(),
                kind: ChangeKind::Modified,
                from: None,
            });
        }
        if untracked {
            s.untracked.push("n.txt".into());
        }
        if conflicted {
            s.conflicted = snap().conflicted;
        }
        s
    }

    fn branch() -> HeadState {
        HeadState::OnBranch {
            name: "feat".into(),
        }
    }

    fn row(i: u32) -> StashRow {
        StashRow {
            index: i,
            oid: format!("{i:0>40}"),
            message: format!("On main: s{i}"),
            age: "1 h ago".into(),
        }
    }

    fn note(text: &str, error: bool) -> StashLine {
        StashLine::Note {
            text: text.into(),
            error,
        }
    }

    #[test]
    fn a_row_carries_index_oid_message_and_age() {
        let s = Stash {
            index: 1,
            oid: "e3c7".into(),
            time: 1_000,
            message: "On main: wip".into(),
        };
        let r = stash_row(&s, 1_000 + 7_200);
        assert_eq!((r.index, r.oid.as_str()), (1, "e3c7"));
        assert_eq!(
            (r.message.as_str(), r.age.as_str()),
            ("On main: wip", "2 h ago")
        );
    }

    #[test]
    fn verbs_and_jobs_name_their_action() {
        let all = [
            StashVerb::Push,
            StashVerb::Apply,
            StashVerb::Pop,
            StashVerb::Drop,
        ];
        let words: Vec<&str> = all.iter().map(|v| v.word()).collect();
        assert_eq!(words, ["stash", "apply", "pop", "drop"]);
        let (index, oid) = (0, String::new());
        let jobs = [
            StashJob::Push {
                message: String::new(),
                untracked: false,
            },
            StashJob::Apply {
                index,
                oid: oid.clone(),
            },
            StashJob::Pop {
                index,
                oid: oid.clone(),
            },
            StashJob::Drop { index, oid },
        ];
        let verbs: Vec<StashVerb> = jobs.iter().map(StashJob::verb).collect();
        assert_eq!(verbs, all);
    }

    #[test]
    fn a_collapsed_stash_is_one_line_and_an_expanded_one_adds_its_stat() {
        let doc = StashDoc {
            rows: vec![row(0), row(1)],
        };
        let lines = stash_lines(&doc, &HashSet::new(), &HashMap::new());
        assert_eq!(lines, [StashLine::Row(0), StashLine::Row(1)]);
        let open: HashSet<String> = [doc.rows[0].oid.clone()].into();
        let mut stats = HashMap::new();
        let lines = stash_lines(&doc, &open, &stats);
        let reading = note("reading…", false);
        assert_eq!(
            lines,
            [StashLine::Row(0), reading.clone(), StashLine::Row(1)]
        );
        stats.insert(doc.rows[0].oid.clone(), Stat::Loading);
        assert_eq!(stash_lines(&doc, &open, &stats)[1], reading);
        let text = " a.txt | 2 +-\n\n 1 file changed\n";
        stats.insert(doc.rows[0].oid.clone(), Stat::Ready(text.into()));
        let lines = stash_lines(&doc, &open, &stats);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[2], note(" 1 file changed", false));
    }

    #[test]
    fn stat_lines_are_cut_failed_and_empty_ones_say_so() {
        let doc = StashDoc { rows: vec![row(0)] };
        let open: HashSet<String> = [doc.rows[0].oid.clone()].into();
        let oid = doc.rows[0].oid.clone();
        let many = "f\n".repeat(STAT_LINES + 3);
        let stats = HashMap::from([(oid.clone(), Stat::Ready(many))]);
        let lines = stash_lines(&doc, &open, &stats);
        assert_eq!(lines.len(), 1 + STAT_LINES + 1);
        assert_eq!(lines.last(), Some(&note("… 3 more", false)));
        let stats = HashMap::from([(oid.clone(), Stat::Failed("gone".into()))]);
        assert_eq!(stash_lines(&doc, &open, &stats)[1], note("gone", true));
        let stats = HashMap::from([(oid, Stat::Ready("\n".into()))]);
        assert_eq!(
            stash_lines(&doc, &open, &stats)[1],
            note("no changes", false)
        );
    }

    #[test]
    fn stash_is_off_outside_a_branch_and_when_stage_is_not_allowed() {
        let all = [Op::Stage];
        assert_eq!(stash_refusal(&on(branch(), true, false, false), &all), None);
        let merging = HeadState::Merging {
            into: "main".into(),
        };
        let why = stash_refusal(&on(merging, true, false, false), &all).unwrap();
        assert_eq!(
            why,
            "Stash: not while merging into main; get back on a branch"
        );
        let why = stash_refusal(&on(branch(), true, false, false), &[Op::Fetch]).unwrap();
        assert!(why.contains("not allowed"), "{why}");
    }

    #[test]
    fn the_stash_header_is_on_only_with_changes() {
        let all = [Op::Stage];
        let new_only = "Stash: only new files; tick include untracked";
        let none = "Stash: no changes to stash";
        let conflict = "Stash: resolve the conflicts first";
        let table = [
            (true, false, false, false, None),
            (false, true, false, true, None),
            (true, true, false, true, None),
            (true, true, false, false, None),
            (false, true, false, false, Some(new_only)),
            (false, false, false, false, Some(none)),
            (false, false, false, true, Some(none)),
            (true, false, true, false, Some(conflict)),
        ];
        for (unstaged, untracked, conflicted, toggle, want) in table {
            let s = on(branch(), unstaged, untracked, conflicted);
            let got = push_refusal(&s, &all, toggle);
            assert_eq!(got.as_deref(), want, "{unstaged} {untracked} {conflicted}");
        }
        let detached = HeadState::Detached {
            commit: "c0ffee1".into(),
        };
        let why = push_refusal(&on(detached, true, false, false), &all, false).unwrap();
        assert!(why.contains("detached"), "{why}");
        let s = on(branch(), true, false, false);
        assert!(
            push_refusal(&s, &[], false)
                .unwrap()
                .contains("not allowed")
        );
    }
}
