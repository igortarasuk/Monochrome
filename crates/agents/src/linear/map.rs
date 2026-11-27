use mono_core::domain::{Stage, Task, TaskId, TaskSource};
use serde::Deserialize;

pub(crate) const CANCELED_TAG: &str = "canceled";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StateType {
    Triage,
    Backlog,
    Unstarted,
    Started,
    Completed,
    Canceled,
    Duplicate,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct State {
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) kind: StateType,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Nodes<T> {
    pub(crate) nodes: Vec<T>,
}

impl<T> Default for Nodes<T> {
    fn default() -> Self {
        Self { nodes: Vec::new() }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Label {
    pub(crate) name: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ParentRef {
    pub(crate) identifier: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Issue {
    pub(crate) identifier: String,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) state: State,
    pub(crate) parent: Option<ParentRef>,
    #[serde(default)]
    pub(crate) labels: Nodes<Label>,
}

pub(crate) fn stage_of(kind: StateType, name: &str) -> Option<Stage> {
    match kind {
        StateType::Triage | StateType::Backlog | StateType::Unstarted | StateType::Unknown => {
            Some(Stage::Todo)
        }
        StateType::Started if is_review(name) => Some(Stage::Review),
        StateType::Started => Some(Stage::Doing),
        StateType::Completed => Some(Stage::Merged),
        StateType::Canceled | StateType::Duplicate => None,
    }
}

pub(crate) fn is_review(name: &str) -> bool {
    name.to_lowercase().contains("review")
}

pub(crate) fn merge(
    existing: Option<&Task>,
    issue: &Issue,
    id: TaskId,
    parent: Option<TaskId>,
    previous_labels: &[String],
) -> Task {
    let remote = stage_of(issue.state.kind, &issue.state.name);
    let local = existing.map(|t| t.stage);
    let stage = match (local, remote) {
        (Some(l), Some(r)) => l.max(r),
        (None, Some(r)) => r,
        (Some(l), None) => l,
        (None, None) => Stage::Todo,
    };
    let labels = labels_of(issue);
    let mut tags: Vec<String> = existing
        .map(|t| t.tags.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t != CANCELED_TAG)
        .filter(|t| labels.contains(t) || !previous_labels.contains(t))
        .collect();
    for label in labels {
        if !tags.contains(&label) {
            tags.push(label);
        }
    }
    if remote.is_none() {
        tags.push(CANCELED_TAG.to_owned());
    }
    Task {
        id,
        parent: parent.filter(|_| remote.is_some()),
        source: TaskSource::Linear {
            identifier: issue.identifier.clone(),
            url: issue.url.clone(),
        },
        title: issue.title.clone(),
        purpose: existing.map(|t| t.purpose.clone()).unwrap_or_default(),
        stage,
        tags,
        blocked_by: existing.map(|t| t.blocked_by.clone()).unwrap_or_default(),
    }
}

pub(crate) fn labels_of(issue: &Issue) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for label in &issue.labels.nodes {
        if !names.contains(&label.name) {
            names.push(label.name.clone());
        }
    }
    names
}

#[cfg(test)]
mod tests;
