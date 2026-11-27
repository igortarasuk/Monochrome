use super::{ParseError, Result};
use crate::state::{HeadState, SequenceKind};
use std::path::Path;

fn read(p: &Path) -> Result<String> {
    std::fs::read_to_string(p)
        .map(|s| s.trim().to_owned())
        .map_err(|source| ParseError::Io {
            path: p.to_owned(),
            source,
        })
}

fn read_opt(p: &Path) -> Result<Option<String>> {
    match p.try_exists() {
        Ok(true) => read(p).map(Some),
        _ => Ok(None),
    }
}

fn num(dir: &Path, name: &'static str) -> Result<Option<u32>> {
    let Some(v) = read_opt(&dir.join(name))? else {
        return Ok(None);
    };
    v.parse().map(Some).map_err(|_| ParseError::Invalid {
        what: name,
        value: v,
    })
}

fn short(r: &str) -> String {
    r.strip_prefix("refs/heads/").unwrap_or(r).to_owned()
}

fn rebasing(dir: &Path, step: &'static str, total: &'static str) -> Result<HeadState> {
    let head_name = read_opt(&dir.join("head-name"))?
        .filter(|n| n != "detached HEAD")
        .map(|n| short(&n));
    Ok(HeadState::Rebasing {
        onto: read_opt(&dir.join("onto"))?.unwrap_or_default(),
        head_name,
        step: num(dir, step)?,
        total: num(dir, total)?,
    })
}

fn sequence_kind(todo: &str) -> SequenceKind {
    let verbs: Vec<&str> = todo
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    let all = |names: &[&str]| !verbs.is_empty() && verbs.iter().all(|v| names.contains(v));
    if all(&["pick", "p"]) {
        SequenceKind::CherryPick
    } else if all(&["revert"]) {
        SequenceKind::Revert
    } else {
        SequenceKind::Unknown
    }
}

fn resolve_head(git_dir: &Path, head: &str) -> Option<String> {
    let Some(r) = head.strip_prefix("ref: ") else {
        return Some(head.to_owned());
    };
    let mut dirs = vec![git_dir.to_owned()];
    if let Ok(Some(c)) = read_opt(&git_dir.join("commondir")) {
        dirs.push(git_dir.join(c));
    }
    for d in dirs {
        if let Ok(Some(oid)) = read_opt(&d.join(r)) {
            return Some(oid);
        }
        let packed = std::fs::read_to_string(d.join("packed-refs")).unwrap_or_default();
        let hit = packed
            .lines()
            .filter(|l| !l.starts_with(['#', '^']))
            .filter_map(|l| l.split_once(' '))
            .find(|(_, name)| *name == r);
        if let Some((oid, _)) = hit {
            return Some(oid.to_owned());
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumeCandidate {
    pub safety: String,
    pub pick: String,
}

pub fn resume_candidate(git_dir: &Path) -> Result<Option<ResumeCandidate>> {
    let seq = git_dir.join("sequencer");
    let head = read(&git_dir.join("HEAD"))?;
    let todo = read_opt(&seq.join("todo"))?.unwrap_or_default();
    let pick = todo
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .and_then(|l| l.split_whitespace().nth(1))
        .map(str::to_owned);
    let (Some(safety), Some(now), Some(pick)) = (
        read_opt(&seq.join("abort-safety"))?,
        resolve_head(git_dir, &head),
        pick,
    ) else {
        return Ok(None);
    };
    Ok((safety != now).then_some(ResumeCandidate { safety, pick }))
}

pub fn read_head_state(git_dir: &Path) -> Result<HeadState> {
    let head = read(&git_dir.join("HEAD"))?;
    let on = |m: &str| git_dir.join(m).exists();

    let dir = git_dir.join("rebase-merge");
    if dir.is_dir() {
        return rebasing(&dir, "msgnum", "end");
    }
    let dir = git_dir.join("rebase-apply");
    if dir.is_dir() {
        if dir.join("applying").exists() && !dir.join("rebasing").exists() {
            return Ok(HeadState::Applying);
        }
        return rebasing(&dir, "next", "last");
    }
    if on("MERGE_HEAD") {
        let into = head
            .strip_prefix("ref: ")
            .map(short)
            .unwrap_or_else(|| "HEAD".to_owned());
        return Ok(HeadState::Merging { into });
    }
    if on("CHERRY_PICK_HEAD") {
        return Ok(HeadState::CherryPicking);
    }
    if on("REVERT_HEAD") {
        return Ok(HeadState::Reverting);
    }
    let seq = git_dir.join("sequencer");
    if seq.is_dir() {
        let todo = read_opt(&seq.join("todo"))?.unwrap_or_default();
        return Ok(HeadState::Sequencing {
            kind: sequence_kind(&todo),
            resumable: false,
        });
    }
    if on("BISECT_LOG") {
        return Ok(HeadState::Bisecting);
    }
    match head.strip_prefix("ref: ") {
        Some(r) => Ok(HeadState::OnBranch { name: short(r) }),
        None if head.is_empty() => Err(ParseError::Truncated { what: "HEAD" }),
        None => Ok(HeadState::Detached { commit: head }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_damaged_step_counter_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::create_dir(d.path().join("rebase-merge")).unwrap();
        std::fs::write(d.path().join("rebase-merge/msgnum"), "two\n").unwrap();
        assert!(read_head_state(d.path()).is_err());
    }

    #[test]
    #[should_panic(expected = "no-such-fixture")]
    fn a_missing_fixture_names_itself() {
        let _ = crate::parse::fixture("no-such-fixture");
    }

    fn case(n: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/git/heads")
            .join(n)
    }

    fn state(n: &str) -> HeadState {
        read_head_state(&case(n)).unwrap()
    }

    #[test]
    fn symbolic() {
        assert_eq!(
            state("symbolic"),
            HeadState::OnBranch {
                name: "main".into()
            }
        );
    }

    #[test]
    fn detached() {
        assert_eq!(
            state("detached"),
            HeadState::Detached {
                commit: "027cf72f6d221501262c99dd7962b3ed5c3ce055".into()
            }
        );
    }

    #[test]
    fn merging() {
        assert_eq!(
            state("merging"),
            HeadState::Merging {
                into: "main".into()
            }
        );
    }

    #[test]
    fn rebase_merge() {
        assert_eq!(
            state("rebase-merge"),
            HeadState::Rebasing {
                onto: "06d03e1d40f7e5a474bff1bdcc5261aa1cfe3f03".into(),
                head_name: Some("topic2".into()),
                step: Some(1),
                total: Some(3)
            }
        );
    }

    #[test]
    fn rebase_apply() {
        assert_eq!(
            state("rebase-apply"),
            HeadState::Rebasing {
                onto: "06d03e1d40f7e5a474bff1bdcc5261aa1cfe3f03".into(),
                head_name: Some("topic2".into()),
                step: Some(1),
                total: Some(3)
            }
        );
    }

    #[test]
    fn rebase_interactive_before_first_step() {
        assert_eq!(
            state("rebase-interactive-todo"),
            HeadState::Rebasing {
                onto: "06d03e1d40f7e5a474bff1bdcc5261aa1cfe3f03".into(),
                head_name: Some("topic2".into()),
                step: None,
                total: None
            }
        );
    }

    #[test]
    fn plain_am_is_applying() {
        assert_eq!(state("am"), HeadState::Applying);
    }

    #[test]
    fn cherry_pick_revert_bisect() {
        assert_eq!(state("cherry-pick"), HeadState::CherryPicking);
        assert_eq!(state("revert"), HeadState::Reverting);
        assert_eq!(state("bisect"), HeadState::Bisecting);
    }

    #[test]
    fn captured_sequencer_layouts_read_as_sequencing() {
        assert_eq!(
            state("sequencer-cherry-pick"),
            HeadState::Sequencing {
                kind: SequenceKind::CherryPick,
                resumable: false,
            }
        );
        assert_eq!(
            state("sequencer-revert"),
            HeadState::Sequencing {
                kind: SequenceKind::Revert,
                resumable: false,
            }
        );
    }

    #[test]
    fn a_pick_closed_with_a_plain_commit_is_a_resume_candidate() {
        let c = resume_candidate(&case("sequencer-resolved-pick")).unwrap();
        assert_eq!(
            c,
            Some(ResumeCandidate {
                safety: "78e3831f8ed4971f5d19ae53ec04dd48e6d5e49b".into(),
                pick: "b2a33f7".into()
            })
        );
        assert_eq!(
            state("sequencer-resolved-pick"),
            HeadState::Sequencing {
                kind: SequenceKind::CherryPick,
                resumable: false
            }
        );
    }

    fn resume(head: &str, safety: &str, files: &[(&str, &str)]) -> Option<ResumeCandidate> {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sequencer")).unwrap();
        std::fs::write(d.path().join("HEAD"), head).unwrap();
        std::fs::write(
            d.path().join("sequencer/todo"),
            "# c\n\npick abc1 a\npick def2 b\n",
        )
        .unwrap();
        std::fs::write(d.path().join("sequencer/abort-safety"), safety).unwrap();
        for (name, body) in files {
            let f = d.path().join(name);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        }
        resume_candidate(d.path()).unwrap()
    }

    #[test]
    fn the_candidate_compares_head_with_abort_safety_through_every_kind_of_ref() {
        let r = "ref: refs/heads/main\n";
        let is = |c: Option<ResumeCandidate>| c.map(|c| c.pick);
        assert_eq!(
            is(resume(r, "aaa\n", &[("refs/heads/main", "bbb\n")])),
            Some("abc1".into())
        );
        assert_eq!(
            is(resume(r, "aaa\n", &[("refs/heads/main", "aaa\n")])),
            None
        );
        assert!(resume("bbb\n", "aaa\n", &[]).is_some());
        assert!(resume("aaa\n", "aaa\n", &[]).is_none());
        let packed = "# pack-refs\nccc refs/heads/other\nbbb refs/heads/main\n^ddd\n";
        assert!(resume(r, "aaa\n", &[("packed-refs", packed)]).is_some());
        assert!(resume(r, "bbb\n", &[("packed-refs", packed)]).is_none());
        let linked = [
            ("commondir", "common\n"),
            ("common/refs/heads/main", "bbb\n"),
        ];
        assert!(resume(r, "aaa\n", &linked).is_some());
        assert!(resume(r, "aaa\n", &[]).is_none());
        assert!(resume(r, "aaa\n", &[("packed-refs", "ccc refs/heads/x\n")]).is_none());
    }

    #[test]
    fn without_abort_safety_or_a_todo_head_there_is_no_candidate() {
        let (d, _) = built(&[], Some("pick 1 a\n"));
        assert_eq!(resume_candidate(d.path()).unwrap(), None);
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sequencer")).unwrap();
        std::fs::write(d.path().join("HEAD"), "bbb\n").unwrap();
        std::fs::write(d.path().join("sequencer/abort-safety"), "aaa\n").unwrap();
        assert_eq!(resume_candidate(d.path()).unwrap(), None, "no todo");
    }

    #[test]
    fn sequence_kind_follows_the_todo_verbs() {
        let table = [
            ("pick 21c5029 two\n", SequenceKind::CherryPick),
            ("pick 1 a\np 2 b\n", SequenceKind::CherryPick),
            (
                "revert 21c5029 two\nrevert 953f0cf one\n",
                SequenceKind::Revert,
            ),
            ("# comment\n\n  pick 1 a\n", SequenceKind::CherryPick),
            ("pick 1 a\nrevert 2 b\n", SequenceKind::Unknown),
            ("edit 1 a\n", SequenceKind::Unknown),
            ("", SequenceKind::Unknown),
            ("# only a comment\n", SequenceKind::Unknown),
        ];
        for (todo, want) in table {
            assert_eq!(sequence_kind(todo), want, "{todo:?}");
        }
    }

    fn built(markers: &[&str], todo: Option<&str>) -> (tempfile::TempDir, HeadState) {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
        for m in markers {
            match m.strip_suffix('/') {
                Some(dir) => std::fs::create_dir_all(d.path().join(dir)).unwrap(),
                None => std::fs::write(d.path().join(m), "x\n").unwrap(),
            }
        }
        if let Some(t) = todo {
            std::fs::create_dir_all(d.path().join("sequencer")).unwrap();
            std::fs::write(d.path().join("sequencer/todo"), t).unwrap();
        }
        let head = read_head_state(d.path()).unwrap();
        (d, head)
    }

    #[test]
    fn sequencer_alone_is_sequencing_and_an_empty_dir_is_unknown() {
        let (_d, h) = built(&[], Some("pick 1 a\n"));
        assert_eq!(
            h,
            HeadState::Sequencing {
                kind: SequenceKind::CherryPick,
                resumable: false,
            }
        );
        let (_d, h) = built(&["sequencer/"], None);
        assert_eq!(
            h,
            HeadState::Sequencing {
                kind: SequenceKind::Unknown,
                resumable: false,
            }
        );
    }

    #[test]
    fn sequencer_ranks_below_a_stopped_pick_and_the_other_in_progress_states_above_bisect() {
        let todo = Some("pick 1 a\n");
        let on_main = HeadState::OnBranch {
            name: "main".into(),
        };
        let (_d, h) = built(&["CHERRY_PICK_HEAD"], todo);
        assert_eq!(h, HeadState::CherryPicking);
        let (_d, h) = built(&["REVERT_HEAD"], todo);
        assert_eq!(h, HeadState::Reverting);
        let (_d, h) = built(&["MERGE_HEAD"], todo);
        assert!(matches!(h, HeadState::Merging { .. }));
        let (_d, h) = built(&["rebase-merge/"], todo);
        assert!(matches!(h, HeadState::Rebasing { .. }));
        let (_d, h) = built(&["BISECT_LOG"], todo);
        assert!(matches!(h, HeadState::Sequencing { .. }));
        let (_d, h) = built(&["BISECT_LOG"], None);
        assert_eq!(h, HeadState::Bisecting);
        let (_d, h) = built(&[], None);
        assert_eq!(h, on_main);
    }

    #[test]
    fn missing_git_dir_is_io_error() {
        assert!(matches!(
            read_head_state(&case("nope")),
            Err(ParseError::Io { .. })
        ));
    }

    #[test]
    fn empty_head_is_truncated() {
        let d = std::env::temp_dir().join(format!("mono-git-head-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("HEAD"), "").unwrap();
        let r = read_head_state(&d);
        std::fs::remove_dir_all(&d).unwrap();
        assert!(matches!(r, Err(ParseError::Truncated { .. })));
    }
}
