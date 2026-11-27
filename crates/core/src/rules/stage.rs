use crate::domain::{MergeRequest, MergeRequestState, Provenance, Stage, Task, Workstream};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub provenance: Provenance,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Evidence {
    pub merge_request: Option<MergeRequest>,
    pub note: Option<Note>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TransitionError {
    #[error("cannot move back from {from:?} to {to:?}")]
    Backwards { from: Stage, to: Stage },
    #[error("merged needs a merge request in the merged state")]
    NotMerged,
    #[error("{to:?} needs a note saying what was seen")]
    NoNote { to: Stage },
}

pub fn rollup(task: &Task, children: &[Task], workstreams: &[Workstream]) -> Stage {
    let open_ws = workstreams
        .iter()
        .filter(|w| {
            !matches!(
                w.merge_request,
                Some(MergeRequest {
                    state: MergeRequestState::Closed,
                    ..
                })
            )
        })
        .map(|w| w.stage);
    children
        .iter()
        .map(|c| c.stage)
        .chain(open_ws)
        .min()
        .unwrap_or(task.stage)
}

pub fn can_transition(from: Stage, to: Stage, evidence: &Evidence) -> Result<(), TransitionError> {
    if to < from {
        return match (from, to) {
            (Stage::Doing, Stage::Todo) | (Stage::Review, Stage::Doing) => Ok(()),
            _ => Err(TransitionError::Backwards { from, to }),
        };
    }
    if to == from {
        return Ok(());
    }
    let merged = evidence
        .merge_request
        .as_ref()
        .is_some_and(|m| m.state == MergeRequestState::Merged);
    if to >= Stage::Merged && from < Stage::Merged && !merged {
        return Err(TransitionError::NotMerged);
    }
    let noted = evidence
        .note
        .as_ref()
        .is_some_and(|n| !n.text.trim().is_empty());
    if to >= Stage::Deployed && !noted {
        return Err(TransitionError::NoNote { to });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
