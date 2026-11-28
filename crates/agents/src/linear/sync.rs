use std::collections::{HashMap, HashSet};

use mono_core::domain::{Stage, Task, TaskId, TaskSource};
use mono_core::settings::issue_labels;
use mono_core::store::{Store, tasks};
use serde::Deserialize;
use serde_json::{Value, json};

use super::client::{self, Client};
use super::map::{CANCELED_TAG, Issue, Nodes, StateType, is_review, labels_of, merge, stage_of};

const MAX_PAGES: usize = 50;

const PULL_QUERY: &str = "query($after: String) { viewer { assignedIssues(first: 50, \
after: $after, orderBy: updatedAt, filter: { or: [ { state: { type: { nin: [\"completed\",\"canceled\"] } } }, \
{ completedAt: { gt: \"-P2W\" } }, { canceledAt: { gt: \"-P2W\" } } ] }) { nodes { \
id identifier title description url priority estimate createdAt updatedAt dueDate \
state { id name type } team { id key name } project { id name } parent { id identifier } \
children { nodes { id identifier } } labels { nodes { id name } } } \
pageInfo { hasNextPage endCursor } } } }";

const STATES_QUERY: &str = "query($id: String!) { issue(id: $id) { id identifier \
team { id key states { nodes { id name type position } } } } }";

pub(super) const ISSUE_ID_QUERY: &str = "query($id: String!) { issue(id: $id) { id } }";

const UPDATE_STATE: &str = "mutation($id: String!, $stateId: String!) { \
issueUpdate(id: $id, input: { stateId: $stateId }) { success issue { id identifier updatedAt \
state { id name type } } } }";

const CREATE_COMMENT: &str = "mutation($issueId: String!, $body: String!) { \
commentCreate(input: { issueId: $issueId, body: $body }) { success } }";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Client(#[from] client::Error),
    #[error(transparent)]
    Store(#[from] mono_core::store::Error),
    #[error("task is not a linear issue")]
    NotLinear,
    #[error("no linear workflow state for stage {0:?}")]
    NoState(Stage),
    #[error("more than {MAX_PAGES} pages of linear issues")]
    TooManyPages,
    #[error("linear reported another page without a cursor")]
    BadCursor,
    #[error("linear refused the change")]
    Rejected,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PullReport {
    pub inserted: usize,
    pub updated: usize,
    pub canceled: usize,
    pub unchanged: usize,
}

#[derive(Deserialize)]
struct PullData {
    viewer: Viewer,
}

#[derive(Deserialize)]
struct Viewer {
    #[serde(rename = "assignedIssues")]
    assigned: Page,
}

#[derive(Deserialize)]
struct Page {
    nodes: Vec<Issue>,
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
}

#[derive(Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    has_next_page: bool,
    #[serde(rename = "endCursor")]
    end_cursor: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct WorkflowState {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: StateType,
    position: f64,
}

#[derive(Deserialize)]
struct StatesData {
    issue: IssueStates,
}

#[derive(Deserialize)]
struct IssueStates {
    id: String,
    team: TeamStates,
}

#[derive(Deserialize)]
struct TeamStates {
    states: Nodes<WorkflowState>,
}

#[derive(Deserialize)]
pub(super) struct IdData {
    pub(super) issue: IssueId,
}

#[derive(Deserialize)]
pub(super) struct IssueId {
    pub(super) id: String,
}

#[derive(Deserialize)]
pub(super) struct Success {
    pub(super) success: bool,
}

#[derive(Deserialize)]
pub(super) struct UpdateData {
    #[serde(rename = "issueUpdate")]
    pub(super) update: Success,
}

#[derive(Deserialize)]
pub(super) struct CommentData {
    #[serde(rename = "commentCreate")]
    pub(super) create: Success,
}

fn fetch_issues(client: &Client, max_pages: usize) -> Result<Vec<Issue>> {
    let mut issues: Vec<Issue> = Vec::new();
    let mut after = Value::Null;
    for _ in 0..max_pages {
        let data: PullData = client.query(PULL_QUERY, json!({ "after": after }))?;
        let page = data.viewer.assigned;
        for issue in page.nodes {
            match issues.iter().position(|i| i.identifier == issue.identifier) {
                Some(at) => issues[at] = issue,
                None => issues.push(issue),
            }
        }
        if !page.page_info.has_next_page {
            return Ok(issues);
        }
        after = Value::String(page.page_info.end_cursor.ok_or(Error::BadCursor)?);
    }
    Err(Error::TooManyPages)
}

fn identifier_of(task: &Task) -> Option<&str> {
    match &task.source {
        TaskSource::Linear { identifier, .. } => Some(identifier),
        TaskSource::Local => None,
    }
}

fn is_canceled(task: &Task) -> bool {
    identifier_of(task).is_some() && task.tags.iter().any(|t| t == CANCELED_TAG)
}

fn previous_labels(store: &Store, identifier: &str) -> Result<Vec<String>> {
    let text = issue_labels::read(store.conn(), identifier)?;
    Ok(text
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default())
}

pub fn pull(store: &Store, client: &Client) -> Result<PullReport> {
    let issues = fetch_issues(client, MAX_PAGES)?;
    let conn = store.conn();
    let stored = tasks::list(conn)?;
    let by_identifier: HashMap<&str, &Task> = stored
        .iter()
        .filter_map(|t| identifier_of(t).map(|i| (i, t)))
        .collect();
    let local_ids: HashSet<TaskId> = stored
        .iter()
        .filter(|t| t.source == TaskSource::Local)
        .map(|t| t.id)
        .collect();
    let ids: HashMap<&str, TaskId> = issues
        .iter()
        .map(|i| {
            let id = by_identifier
                .get(i.identifier.as_str())
                .map_or_else(TaskId::new, |t| t.id);
            (i.identifier.as_str(), id)
        })
        .collect();
    let mut canceled: HashSet<TaskId> = stored
        .iter()
        .filter(|t| is_canceled(t))
        .map(|t| t.id)
        .collect();
    for issue in &issues {
        let id = ids[issue.identifier.as_str()];
        if stage_of(issue.state.kind, &issue.state.name).is_some() {
            canceled.remove(&id);
        } else {
            canceled.insert(id);
        }
    }

    let mut finals: Vec<(Task, Option<&Task>)> = Vec::new();
    let mut label_rows: Vec<(&str, Vec<String>, Vec<String>)> = Vec::new();
    for issue in &issues {
        let id = ids[issue.identifier.as_str()];
        let existing = by_identifier.get(issue.identifier.as_str()).copied();
        let linked = issue.parent.as_ref().and_then(|p| {
            ids.get(p.identifier.as_str())
                .copied()
                .or_else(|| by_identifier.get(p.identifier.as_str()).map(|t| t.id))
        });
        let kept = existing
            .and_then(|t| t.parent)
            .filter(|p| local_ids.contains(p));
        let parent = linked.or(kept).filter(|p| !canceled.contains(p));
        let previous = previous_labels(store, &issue.identifier)?;
        let mut task = tasks::as_stored(&merge(existing, issue, id, parent, &previous));
        if let Some(old) = existing {
            keep_masked(&mut task.title, &old.title);
            keep_masked(&mut task.purpose, &old.purpose);
        }
        finals.push((task, existing));
        label_rows.push((&issue.identifier, previous, labels_of(issue)));
    }

    let mut report = PullReport::default();
    let tx = conn
        .unchecked_transaction()
        .map_err(mono_core::store::Error::from)?;
    for (task, existing) in &finals {
        if existing.is_none() {
            tasks::insert(
                &tx,
                &Task {
                    parent: None,
                    ..task.clone()
                },
            )?;
        }
    }
    for (task, existing) in &finals {
        if let Some(old) = existing.filter(|old| old.parent != task.parent) {
            tasks::update(
                &tx,
                &Task {
                    parent: None,
                    ..(*old).clone()
                },
            )?;
        }
    }
    for (task, existing) in &finals {
        let was_canceled = existing.is_some_and(is_canceled);
        let now_canceled = task.tags.iter().any(|t| t == CANCELED_TAG);
        match existing {
            Some(old) if *old == task => report.unchanged += 1,
            Some(_) if now_canceled && !was_canceled => report.canceled += 1,
            Some(_) => report.updated += 1,
            None if now_canceled => report.canceled += 1,
            None => report.inserted += 1,
        }
        if existing.is_none_or(|old| old != task) {
            tasks::update(&tx, task)?;
        }
    }
    let pulled: HashSet<TaskId> = ids.values().copied().collect();
    for task in &stored {
        let orphaned = task.parent.is_some_and(|p| canceled.contains(&p));
        if orphaned && !pulled.contains(&task.id) {
            tasks::update(
                &tx,
                &Task {
                    parent: None,
                    ..task.clone()
                },
            )?;
        }
    }
    for (identifier, previous, current) in label_rows {
        if previous != current {
            issue_labels::write(
                &tx,
                identifier,
                &serde_json::to_string(&current).map_err(mono_core::store::Error::from)?,
            )?;
        }
    }
    tx.commit().map_err(mono_core::store::Error::from)?;
    Ok(report)
}

/// A pull masks with the built-in rules only; `remask::all` also masks vault values. A stored text
/// that is the remote one with more of it masked is kept, so a pull does not put a vault value
/// back.
fn keep_masked(remote: &mut String, stored: &str) {
    if *remote != stored && masks_further(stored, remote) {
        stored.clone_into(remote);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Glyph {
    Char(char),
    One,
    Any,
}

/// Whether `stored` is `remote` with spans masked: each run of `*` whose length is a mask class
/// multiple (8) stands for one or more characters.
fn masks_further(stored: &str, remote: &str) -> bool {
    let mut pattern = Vec::new();
    let chars: Vec<char> = stored.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let run = chars[i..].iter().take_while(|c| **c == '*').count();
        if run > 0 && run % 8 == 0 {
            pattern.extend([Glyph::One, Glyph::Any]);
            i += run;
        } else {
            pattern.push(Glyph::Char(chars[i]));
            i += 1;
        }
    }
    pattern.contains(&Glyph::Any) && glob(&pattern, &remote.chars().collect::<Vec<_>>())
}

fn glob(pattern: &[Glyph], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(Glyph::Any) => {
                back = Some((p, t));
                p += 1;
            }
            Some(Glyph::One) => (p, t) = (p + 1, t + 1),
            Some(Glyph::Char(c)) if *c == text[t] => (p, t) = (p + 1, t + 1),
            _ => match back {
                Some((bp, bt)) => {
                    back = Some((bp, bt + 1));
                    (p, t) = (bp + 1, bt + 1);
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|g| *g == Glyph::Any)
}

fn pick_state(states: &[WorkflowState], stage: Stage) -> Option<&WorkflowState> {
    let first = |keep: &dyn Fn(&WorkflowState) -> bool| {
        states
            .iter()
            .filter(|s| keep(s))
            .min_by(|a, b| a.position.total_cmp(&b.position))
    };
    let doing = || first(&|s| s.kind == StateType::Started && !is_review(&s.name));
    match stage {
        Stage::Todo => first(&|s| s.kind == StateType::Unstarted),
        Stage::Doing => doing(),
        Stage::Review => {
            first(&|s| s.kind == StateType::Started && is_review(&s.name)).or_else(doing)
        }
        Stage::Merged | Stage::Deployed | Stage::Verified => {
            first(&|s| s.kind == StateType::Completed)
        }
    }
}

pub(super) fn update_state_request(issue_id: &str, state_id: &str) -> (&'static str, Value) {
    (UPDATE_STATE, json!({ "id": issue_id, "stateId": state_id }))
}

pub(super) fn comment_request(issue_id: &str, body: &str) -> (&'static str, Value) {
    (CREATE_COMMENT, json!({ "issueId": issue_id, "body": body }))
}

pub fn push_stage(client: &Client, task: &Task, stage: Stage) -> Result<()> {
    let identifier = identifier_of(task).ok_or(Error::NotLinear)?;
    let data: StatesData = client.query(STATES_QUERY, json!({ "id": identifier }))?;
    let target = pick_state(&data.issue.team.states.nodes, stage).ok_or(Error::NoState(stage))?;
    let (query, variables) = update_state_request(&data.issue.id, &target.id);
    let reply: UpdateData = client.mutate(query, variables)?;
    if reply.update.success {
        Ok(())
    } else {
        Err(Error::Rejected)
    }
}

pub fn push_comment(client: &Client, task: &Task, body: &str) -> Result<()> {
    let identifier = identifier_of(task).ok_or(Error::NotLinear)?;
    let found: IdData = client.query(ISSUE_ID_QUERY, json!({ "id": identifier }))?;
    let (query, variables) = comment_request(&found.issue.id, body);
    let reply: CommentData = client.mutate(query, variables)?;
    if reply.create.success {
        Ok(())
    } else {
        Err(Error::Rejected)
    }
}

#[cfg(test)]
mod tests;
