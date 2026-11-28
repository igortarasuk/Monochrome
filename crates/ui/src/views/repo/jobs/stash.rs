use mono_git::ops::{self, OpOutcome};

use super::super::model::{ErrorCard, OpEnd, StashDoc, StashEnd, StashJob, StashVerb, stash_row};
use super::{Session, now_unix, refreshed_at};

pub(crate) fn stashes(s: &Session) -> Result<StashDoc, ErrorCard> {
    let list = ops::stash_list(&s.git, &s.root)
        .map_err(|e| ErrorCard::op("Cannot read the stashes", &e))?;
    let now = now_unix();
    Ok(StashDoc {
        rows: list.iter().map(|x| stash_row(x, now)).collect(),
    })
}

pub(crate) fn stat(s: &Session, oid: &str) -> Result<String, ErrorCard> {
    let title = "Cannot read the stash";
    let list = ops::stash_list(&s.git, &s.root).map_err(|e| ErrorCard::op(title, &e))?;
    let Some(found) = list.iter().find(|x| x.oid == oid) else {
        return Err(ErrorCard::plain(title, "the stash is gone"));
    };
    ops::stash_show_stat(&s.git, &s.root, found.index).map_err(|e| ErrorCard::op(title, &e))
}

pub(crate) fn run(s: &Session, job: &StashJob) -> StashEnd {
    let what = match job.verb() {
        StashVerb::Push => "changes",
        other => other.word(),
    };
    let title = format!("Stash {what} failed");
    let error = std::cell::RefCell::new(None);
    let classify = |e: ops::Error| {
        *error.borrow_mut() = Some(e.to_string());
        match e {
            ops::Error::StaleStash { .. } => OpEnd::Stale,
            other => OpEnd::Failed(ErrorCard::op(&title, &other)),
        }
    };
    let stepped = |r: Result<OpOutcome, ops::Error>| match r {
        Ok(OpOutcome::Done | OpOutcome::Skipped(_)) => OpEnd::Done,
        Ok(OpOutcome::Conflicted(c)) => OpEnd::Conflicted(c.len()),
        Err(e) => classify(e),
    };
    let (git, root) = (&s.git, &s.root);
    let end = match job {
        StashJob::Push { message, untracked } => {
            match ops::stash_push(git, root, Some(message), *untracked) {
                Ok(true) => OpEnd::Done,
                Ok(false) => return StashEnd::Nothing,
                Err(e) => classify(e),
            }
        }
        StashJob::Apply { index, oid } => stepped(ops::stash_apply(git, root, *index, oid)),
        StashJob::Pop { index, oid } => stepped(ops::stash_pop(git, root, *index, oid)),
        StashJob::Drop { index, oid } => match ops::stash_drop(git, root, *index, oid) {
            Ok(()) => OpEnd::Done,
            Err(e) => classify(e),
        },
    };
    let message = match job {
        StashJob::Push { message, .. } => Some(message.as_str()),
        _ => None,
    };
    let verb = match job.verb() {
        StashVerb::Push => "push",
        other => other.word(),
    };
    s.archive(mono_agents::audit::sources::engineer_stash(
        Some(&s.handle.id().0.to_string()),
        &s.root,
        verb,
        message,
        error.borrow().as_deref(),
    ));
    let (end, at) = refreshed_at(s, &title, end);
    StashEnd::Ended(end, at)
}

#[cfg(test)]
mod tests {
    use super::super::start;
    use super::*;
    use crate::testing::{isolated_git, put, read, temp_repo};
    use mono_core::events::Bus;
    use std::time::Duration;

    fn session(dir: &tempfile::TempDir) -> std::sync::Arc<Session> {
        let git = isolated_git(&dir.path().join("home"));
        start(&dir.path().join("repo"), Bus::new(), None, None, git, None)
            .unwrap()
            .0
    }

    fn push(message: &str, untracked: bool) -> StashJob {
        StashJob::Push {
            message: message.into(),
            untracked,
        }
    }

    fn done(end: &StashEnd) -> bool {
        matches!(end, StashEnd::Ended(OpEnd::Done, _))
    }

    #[test]
    fn a_stash_action_is_archived_as_an_engineer_row() {
        let dir = temp_repo();
        let s = session(&dir);
        let store = std::sync::Arc::new(
            mono_agents::audit::AuditStore::open(&dir.path().join("audit.db"), None).unwrap(),
        );
        s.attach_audit(store.clone());
        assert!(done(&run(&s, &push("wip", false))));
        let oid = stashes(&s).unwrap().rows[0].oid.clone();
        let job = StashJob::Drop { index: 0, oid };
        assert!(done(&run(&s, &job)));
        store.flush().unwrap();
        let q = mono_agents::audit::Filters {
            actor: Some("engineer".into()),
            ascending: true,
            ..Default::default()
        };
        let subjects: Vec<String> = store
            .search("", &q)
            .unwrap()
            .into_iter()
            .map(|h| h.subject)
            .collect();
        assert_eq!(
            subjects,
            [
                "[\"git\",\"stash\",\"push\",\"wip\"]",
                "[\"git\",\"stash\",\"drop\"]"
            ]
        );
    }

    #[test]
    fn a_stat_git_cannot_read_is_a_card_not_a_panic() {
        let dir = temp_repo();
        let mut s = session(&dir);
        assert!(done(&run(&s, &push("wip", false))));
        let oid = stashes(&s).unwrap().rows[0].oid.clone();
        let failing = crate::testing::failing_git(&dir.path().join("home"), "show");
        std::sync::Arc::get_mut(&mut s)
            .expect("the one reference")
            .git = failing;
        let card = stat(&s, &oid).unwrap_err();
        assert_eq!(card.title, "Cannot read the stash");
    }

    #[test]
    fn pushing_lists_reads_the_stat_applies_pops_and_drops() {
        let dir = temp_repo();
        let s = session(&dir);
        assert!(stashes(&s).unwrap().rows.is_empty());
        assert!(done(&run(&s, &push("wip: a", false))));
        assert_eq!(run(&s, &push("", false)), StashEnd::Nothing);
        assert!(done(&run(&s, &push("with new", true))));
        let rows = stashes(&s).unwrap().rows;
        assert_eq!(rows.len(), 2);
        assert!(rows[0].message.contains("with new"), "{rows:?}");
        assert!(rows[1].message.contains("wip: a"), "{rows:?}");
        assert_eq!(rows[1].index, 1);
        assert_eq!(rows[0].age, "just now");
        let stat = stat(&s, &rows[1].oid).unwrap();
        assert!(stat.contains("a.txt"), "{stat}");
        let repo = dir.path().join("repo");
        let a = || read(repo.join("a.txt")).unwrap();
        assert_eq!(a(), "one\ntwo\nthree\n");
        assert!(done(&run(
            &s,
            &StashJob::Apply {
                index: 1,
                oid: rows[1].oid.clone()
            }
        )));
        assert_eq!(a(), "one\n2\nthree\nfour\n");
        assert_eq!(stashes(&s).unwrap().rows.len(), 2, "apply keeps it");
        let git = isolated_git(&dir.path().join("home"));
        git.raw(&repo, &["checkout", "--", "a.txt"], Duration::from_secs(10))
            .unwrap();
        assert!(done(&run(
            &s,
            &StashJob::Pop {
                index: 1,
                oid: rows[1].oid.clone()
            }
        )));
        assert_eq!(stashes(&s).unwrap().rows.len(), 1, "pop drops it");
        let last = stashes(&s).unwrap().rows.remove(0);
        let drop = StashJob::Drop {
            index: 0,
            oid: last.oid,
        };
        assert!(done(&run(&s, &drop)));
        assert!(stashes(&s).unwrap().rows.is_empty());
    }

    #[test]
    fn a_job_reports_the_generation_of_the_snapshot_it_made() {
        let dir = temp_repo();
        let s = session(&dir);
        let before = s.handle.latest().generation;
        let StashEnd::Ended(OpEnd::Done, Some(at)) = run(&s, &push("g", false)) else {
            panic!("a push that published");
        };
        assert!(at > before && s.handle.latest().generation >= at);
    }

    #[test]
    fn an_index_that_moved_is_stale_and_a_gone_stash_has_no_stat() {
        let dir = temp_repo();
        let s = session(&dir);
        assert!(done(&run(&s, &push("one", false))));
        let wrong = StashJob::Drop {
            index: 0,
            oid: "f".repeat(40),
        };
        assert!(matches!(run(&s, &wrong), StashEnd::Ended(OpEnd::Stale, _)));
        let apply = StashJob::Apply {
            index: 3,
            oid: "f".repeat(40),
        };
        assert!(matches!(run(&s, &apply), StashEnd::Ended(OpEnd::Stale, _)));
        assert_eq!(stashes(&s).unwrap().rows.len(), 1, "nothing was dropped");
        let card = stat(&s, &"f".repeat(40)).unwrap_err();
        assert_eq!(card.detail, "the stash is gone");
    }

    #[test]
    fn a_pop_that_conflicts_keeps_the_stash_and_counts_the_files() {
        let dir = temp_repo();
        let s = session(&dir);
        assert!(done(&run(&s, &push("mine", false))));
        let repo = dir.path().join("repo");
        put(repo.join("a.txt"), "one\ntheirs\nthree\n");
        let git = isolated_git(&dir.path().join("home"));
        let g = |argv: &[&str]| git.raw(&repo, argv, Duration::from_secs(10)).unwrap();
        g(&["commit", "-q", "-am", "other"]);
        let row = stashes(&s).unwrap().rows.remove(0);
        let pop = StashJob::Pop {
            index: 0,
            oid: row.oid,
        };
        assert!(matches!(
            run(&s, &pop),
            StashEnd::Ended(OpEnd::Conflicted(1), _)
        ));
        assert_eq!(stashes(&s).unwrap().rows.len(), 1, "kept");
    }

    #[test]
    fn a_failure_is_a_card_with_the_git_argv() {
        let dir = temp_repo();
        let s = session(&dir);
        std::fs::remove_dir_all(dir.path().join("repo")).unwrap();
        let StashEnd::Ended(OpEnd::Failed(card), _) = run(&s, &push("x", false)) else {
            panic!("a card");
        };
        assert_eq!(card.title, "Stash changes failed");
        assert!(stashes(&s).is_err());
        assert!(stat(&s, "abc").is_err());
    }
}
