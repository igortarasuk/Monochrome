use super::*;
use crate::domain::{Author, RepoId, TaskId, TaskSource, WorkstreamId};
use time::macros::datetime;

const ALL: [Stage; 6] = [
    Stage::Todo,
    Stage::Doing,
    Stage::Review,
    Stage::Merged,
    Stage::Deployed,
    Stage::Verified,
];

fn task(stage: Stage) -> Task {
    Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Local,
        title: "t".into(),
        purpose: String::new(),
        stage,
        tags: vec![],
        blocked_by: vec![],
    }
}

fn ws(stage: Stage, mr: Option<MergeRequestState>) -> Workstream {
    Workstream {
        id: WorkstreamId::new(),
        task: TaskId::new(),
        repo: RepoId::new(),
        branch: "b".into(),
        merge_request: mr.map(|state| MergeRequest {
            url: "https://example.com/mr/1".into(),
            number: 1,
            state,
        }),
        stage,
    }
}

fn mr(state: MergeRequestState) -> MergeRequest {
    MergeRequest {
        url: "https://example.com/mr/1".into(),
        number: 1,
        state,
    }
}

fn note(text: &str) -> Note {
    Note {
        text: text.into(),
        provenance: Provenance {
            author: Author::Engineer,
            session: None,
            at: datetime!(2026-10-16 12:00 UTC),
        },
    }
}

fn evidence(mr: Option<MergeRequestState>, text: Option<&str>) -> Evidence {
    Evidence {
        merge_request: mr.map(self::mr),
        note: text.map(note),
    }
}

#[test]
fn a_task_with_no_parts_keeps_its_own_stage() {
    for s in ALL {
        assert_eq!(rollup(&task(s), &[], &[]), s);
    }
}

#[test]
fn the_minimum_over_children_and_workstreams_wins() {
    let t = task(Stage::Verified);
    let kids = [task(Stage::Deployed), task(Stage::Review)];
    let wss = [ws(Stage::Merged, None)];
    assert_eq!(rollup(&t, &kids, &wss), Stage::Review);
    assert_eq!(rollup(&t, &kids[..1], &wss), Stage::Merged);
    let low = [ws(Stage::Todo, None)];
    assert_eq!(rollup(&t, &kids, &low), Stage::Todo);
}

#[test]
fn the_tasks_own_stage_is_ignored_when_it_has_parts() {
    let t = task(Stage::Todo);
    assert_eq!(rollup(&t, &[task(Stage::Review)], &[]), Stage::Review);
    assert_eq!(rollup(&t, &[], &[ws(Stage::Merged, None)]), Stage::Merged);
}

#[test]
fn an_abandoned_workstream_does_not_hold_the_task_back() {
    let t = task(Stage::Doing);
    let abandoned = ws(Stage::Doing, Some(MergeRequestState::Closed));
    let done = ws(Stage::Verified, Some(MergeRequestState::Merged));
    assert_eq!(rollup(&t, &[], &[abandoned.clone(), done]), Stage::Verified);
    assert_eq!(rollup(&t, &[], &[abandoned]), Stage::Doing, "none open");
}

#[test]
fn every_single_step_back_is_refused_except_the_two_allowed() {
    let none = Evidence::default();
    for from in ALL {
        for to in ALL.into_iter().filter(|t| *t < from) {
            let allowed = matches!(
                (from, to),
                (Stage::Doing, Stage::Todo) | (Stage::Review, Stage::Doing)
            );
            let got = can_transition(from, to, &none);
            if allowed {
                assert_eq!(got, Ok(()), "{from:?} -> {to:?}");
            } else {
                assert_eq!(got, Err(TransitionError::Backwards { from, to }));
            }
        }
    }
}

#[test]
fn staying_put_is_allowed_even_without_evidence() {
    for s in ALL {
        assert_eq!(can_transition(s, s, &Evidence::default()), Ok(()));
    }
}

#[test]
fn todo_doing_review_need_no_evidence() {
    let none = Evidence::default();
    assert_eq!(can_transition(Stage::Todo, Stage::Doing, &none), Ok(()));
    assert_eq!(can_transition(Stage::Doing, Stage::Review, &none), Ok(()));
    assert_eq!(can_transition(Stage::Todo, Stage::Review, &none), Ok(()));
}

#[test]
fn merged_needs_a_merged_merge_request() {
    use MergeRequestState as M;
    let go = |e| can_transition(Stage::Review, Stage::Merged, &e);
    assert_eq!(go(evidence(Some(M::Merged), None)), Ok(()));
    for state in [M::Open, M::Approved, M::Closed] {
        assert_eq!(
            go(evidence(Some(state), Some("note"))),
            Err(TransitionError::NotMerged)
        );
    }
    assert_eq!(go(Evidence::default()), Err(TransitionError::NotMerged));
}

#[test]
fn deployed_and_verified_need_a_note() {
    let merged = Some(MergeRequestState::Merged);
    for (from, to) in [
        (Stage::Merged, Stage::Deployed),
        (Stage::Deployed, Stage::Verified),
        (Stage::Merged, Stage::Verified),
    ] {
        assert_eq!(
            can_transition(from, to, &evidence(merged, Some("rolled out to acme"))),
            Ok(())
        );
        assert_eq!(
            can_transition(from, to, &evidence(merged, None)),
            Err(TransitionError::NoNote { to })
        );
    }
}

#[test]
fn a_blank_note_is_no_note() {
    assert_eq!(
        can_transition(
            Stage::Merged,
            Stage::Deployed,
            &evidence(None, Some("  \n"))
        ),
        Err(TransitionError::NoNote {
            to: Stage::Deployed
        })
    );
}

#[test]
fn a_forward_skip_past_merged_needs_the_merge_and_the_note() {
    let merged = Some(MergeRequestState::Merged);
    let skip = |from, to, e| can_transition(from, to, &e);
    assert_eq!(
        skip(Stage::Todo, Stage::Verified, evidence(merged, Some("seen"))),
        Ok(())
    );
    assert_eq!(
        skip(Stage::Review, Stage::Deployed, evidence(None, Some("seen"))),
        Err(TransitionError::NotMerged)
    );
    assert_eq!(
        skip(Stage::Review, Stage::Verified, evidence(merged, None)),
        Err(TransitionError::NoNote {
            to: Stage::Verified
        })
    );
    assert_eq!(
        skip(Stage::Merged, Stage::Verified, evidence(None, Some("seen"))),
        Ok(()),
        "already merged: the note is all that is missing"
    );
    assert_eq!(
        can_transition(Stage::Todo, Stage::Merged, &Evidence::default()),
        Err(TransitionError::NotMerged)
    );
}

#[test]
fn errors_say_what_is_missing() {
    assert!(
        TransitionError::NotMerged
            .to_string()
            .contains("merge request")
    );
    assert!(
        TransitionError::NoNote {
            to: Stage::Verified
        }
        .to_string()
        .contains("note")
    );
    assert!(
        TransitionError::Backwards {
            from: Stage::Merged,
            to: Stage::Todo
        }
        .to_string()
        .contains("back")
    );
}
