use std::collections::HashMap;

use mono_core::rules::plan_draft::{Item, Parent, duplicates};
use mono_core::rules::sprint::{
    Cycle, SprintIssue, StateKind, WorkflowState, done_state, format_date, is_open, parse_date,
    parse_instant, started_state,
};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};
use time::OffsetDateTime;

use super::client::{self, Client};
use super::map::{Nodes, ParentRef, State, StateType};
use super::sync::{
    CommentData, ISSUE_ID_QUERY, IdData, UpdateData, comment_request, update_state_request,
};

const TEAM_FIELDS: &str = "nodes { id key name states { nodes { id name type position } } }";

const CYCLE_FIELDS: &str = "id number name startsAt endsAt team { id key } \
issues(first: 150, filter: { assignee: { isMe: { eq: true } }, \
state: { type: { nin: [\"canceled\", \"duplicate\"] } } }) { nodes { id identifier \
title url estimate dueDate completedAt canceledAt createdAt updatedAt priority description \
state { id name type } project { id name } labels { nodes { id name } } parent { identifier } \
children { nodes { id } } comments(first: 1, orderBy: createdAt) { nodes { createdAt } } } \
pageInfo { hasNextPage } }";

const VIEWER_TEAMS_QUERY: &str = "query { viewer { teams(first: 50) { nodes { id key name } } } }";

const LABELS_QUERY: &str = "query { issueLabels(first: 250) { nodes { id name color \
isGroup team { id } } pageInfo { hasNextPage } } }";

const DETAIL_QUERY: &str = "query($id: String!) { issue(id: $id) { id description \
creator { name displayName } comments(first: 50) { pageInfo { hasNextPage } \
nodes { id body createdAt url user { name displayName } parent { id } } } } }";

const CREATE_ISSUE: &str = "mutation($input: IssueCreateInput!) { \
issueCreate(input: $input) { success issue { id identifier url } } }";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Client(#[from] client::Error),
    #[error("linear team not found")]
    NoTeam,
    #[error("more than one page of linear results")]
    TooManyPages,
    #[error("linear refused the change")]
    Rejected,
    #[error("the issue is not open")]
    NotOpen,
    #[error("a closing comment is required")]
    EmptyComment,
    #[error("the team has no done state")]
    NoDoneState,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq)]
pub struct Sprint {
    pub cycle: Option<Cycle>,
    pub issues: Vec<SprintIssue>,
    pub team_id: String,
    pub team_name: String,
    pub states: Vec<WorkflowState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Active,
    Number(u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Team {
    pub key: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Label {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default, rename = "isGroup")]
    pub is_group: bool,
    #[serde(default, deserialize_with = "team_of")]
    pub team: Option<String>,
}

#[derive(Deserialize)]
struct IdOnly {
    id: String,
}

fn team_of<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(Option::<IdOnly>::deserialize(d)?.map(|t| t.id))
}

pub fn team_labels(labels: &[Label], team_id: &str) -> Vec<Label> {
    let mut out: Vec<Label> = labels
        .iter()
        .filter(|l| !l.is_group)
        .filter(|l| l.team.as_deref().is_none_or(|t| t == team_id))
        .cloned()
        .collect();
    out.sort_by_key(|l| l.name.to_lowercase());
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub body: String,
    pub created_at: OffsetDateTime,
    pub author: String,
    pub parent_id: Option<String>,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueDetail {
    pub description: Option<String>,
    pub creator: Option<String>,
    pub comments: Vec<Comment>,
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Created {
    pub index: usize,
    pub identifier: Option<String>,
    pub url: Option<String>,
    pub skipped: bool,
    pub error: Option<String>,
}

#[derive(Deserialize)]
struct TeamsData {
    teams: Nodes<TeamNode>,
}

#[derive(Deserialize)]
struct ViewerData {
    viewer: ViewerTeams,
}

#[derive(Deserialize)]
struct ViewerTeams {
    teams: Nodes<TeamNode>,
}

#[derive(Deserialize)]
struct TeamNode {
    id: String,
    #[serde(default)]
    name: String,
    states: Nodes<StateNode>,
}

#[derive(Deserialize)]
struct StateNode {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: StateType,
    position: f64,
}

#[derive(Deserialize)]
struct ViewerTeamList {
    viewer: ViewerTeamNodes,
}

#[derive(Deserialize)]
struct ViewerTeamNodes {
    teams: Nodes<Team>,
}

#[derive(Deserialize)]
struct CyclesData {
    cycles: Nodes<CycleNode>,
}

#[derive(Deserialize)]
struct CycleNode {
    id: String,
    number: u32,
    name: String,
    #[serde(rename = "startsAt")]
    starts_at: String,
    #[serde(rename = "endsAt")]
    ends_at: String,
    issues: IssuePage,
}

#[derive(Deserialize)]
struct IssuePage {
    nodes: Vec<IssueNode>,
    #[serde(rename = "pageInfo")]
    page_info: Option<PageInfo>,
}

#[derive(Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    has_next_page: bool,
}

#[derive(Deserialize)]
struct LabelId {
    id: String,
}

#[derive(Deserialize)]
struct CommentNode {
    #[serde(rename = "createdAt")]
    created_at: String,
}

#[derive(Deserialize)]
struct IssueNode {
    id: String,
    identifier: String,
    title: String,
    #[serde(default)]
    url: String,
    estimate: Option<serde_json::Number>,
    #[serde(rename = "dueDate")]
    due: Option<String>,
    #[serde(rename = "completedAt")]
    completed_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    state: State,
    #[serde(default)]
    labels: Nodes<LabelId>,
    parent: Option<ParentRef>,
    #[serde(default)]
    children: Nodes<IgnoredAny>,
    #[serde(default, deserialize_with = "present")]
    description: Fetched,
    project: Option<NamedRef>,
    #[serde(default)]
    comments: Nodes<CommentNode>,
}

#[derive(Deserialize)]
struct NamedRef {
    name: String,
}

#[derive(Default)]
enum Fetched {
    #[default]
    NotAsked,
    Text(Option<String>),
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Fetched, D::Error> {
    Option::<String>::deserialize(d).map(Fetched::Text)
}

#[derive(Deserialize)]
struct DetailData {
    issue: DetailNode,
}

#[derive(Deserialize)]
struct DetailNode {
    description: Option<String>,
    creator: Option<Person>,
    #[serde(default)]
    comments: CommentPage,
}

#[derive(Default, Deserialize)]
struct CommentPage {
    #[serde(default)]
    nodes: Vec<FullComment>,
    #[serde(rename = "pageInfo")]
    page_info: Option<PageInfo>,
}

#[derive(Deserialize)]
struct Person {
    #[serde(default)]
    name: String,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
}

impl Person {
    fn shown(self) -> String {
        self.display_name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(self.name)
    }
}

#[derive(Deserialize)]
struct FullComment {
    id: String,
    #[serde(default)]
    body: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(default)]
    url: String,
    user: Option<Person>,
    parent: Option<IdOnly>,
}

#[derive(Deserialize)]
struct LabelsData {
    #[serde(rename = "issueLabels")]
    labels: LabelPage,
}

#[derive(Deserialize)]
struct LabelPage {
    nodes: Vec<Label>,
    #[serde(rename = "pageInfo")]
    page_info: Option<PageInfo>,
}

#[derive(Deserialize)]
struct IssuePayload {
    success: bool,
    issue: Option<IssueRef>,
}

#[derive(Deserialize)]
struct IssueRef {
    identifier: String,
    #[serde(default)]
    url: String,
}

#[derive(Deserialize)]
struct CreateData {
    #[serde(rename = "issueCreate")]
    create: IssuePayload,
}

fn decode_error(what: &str) -> client::Error {
    client::Error::Decode(format!("bad {what} in the reply"))
}

fn state_kind(kind: StateType) -> StateKind {
    match kind {
        StateType::Triage => StateKind::Triage,
        StateType::Backlog => StateKind::Backlog,
        StateType::Unstarted | StateType::Unknown => StateKind::Unstarted,
        StateType::Started => StateKind::Started,
        StateType::Completed => StateKind::Completed,
        StateType::Canceled | StateType::Duplicate => StateKind::Canceled,
    }
}

fn field<T>(
    text: &str,
    what: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> std::result::Result<T, client::Error> {
    parse(text).ok_or_else(|| decode_error(what))
}

fn issue_of(node: IssueNode) -> std::result::Result<SprintIssue, client::Error> {
    let due = node
        .due
        .as_deref()
        .map(|d| field(d, "dueDate", parse_date))
        .transpose()?;
    let completed_at = node
        .completed_at
        .as_deref()
        .map(|t| field(t, "completedAt", parse_instant))
        .transpose()?;
    let (has_description, description) = match node.description {
        Fetched::NotAsked => (None, None),
        Fetched::Text(t) => {
            let t = t.filter(|d| !d.trim().is_empty());
            (Some(t.is_some()), t)
        }
    };
    let mut last_comment_at = None;
    for comment in &node.comments.nodes {
        let at = field(&comment.created_at, "comment createdAt", parse_instant)?;
        last_comment_at = Some(match last_comment_at {
            Some(old) if old > at => old,
            _ => at,
        });
    }
    Ok(SprintIssue {
        id: node.id,
        identifier: node.identifier,
        title: node.title,
        url: node.url,
        state_name: node.state.name,
        state_type: state_kind(node.state.kind),
        estimate: node
            .estimate
            .and_then(|n| n.as_u64())
            .and_then(|n| u32::try_from(n).ok()),
        due,
        completed_at,
        updated_at: field(&node.updated_at, "updatedAt", parse_instant)?,
        last_comment_at,
        parent_identifier: node.parent.map(|p| p.identifier),
        child_count: u32::try_from(node.children.nodes.len()).unwrap_or(u32::MAX),
        has_description,
        label_ids: node.labels.nodes.into_iter().map(|l| l.id).collect(),
        description,
        project: node.project.map(|p| p.name),
    })
}

fn workflow_states(nodes: Vec<StateNode>) -> Vec<WorkflowState> {
    nodes
        .into_iter()
        .map(|s| WorkflowState {
            id: s.id,
            name: s.name,
            kind: state_kind(s.kind),
            position: s.position,
        })
        .collect()
}

fn fetch_team(client: &Client, key: Option<&str>) -> Result<TeamNode> {
    let nodes = if let Some(key) = key.map(str::trim).filter(|k| !k.is_empty()) {
        let query = format!(
            "query($filter: TeamFilter) {{ teams(first: 1, filter: $filter) {{ {TEAM_FIELDS} }} }}"
        );
        let filter = json!({ "filter": { "key": { "eqIgnoreCase": key } } });
        client.query::<TeamsData>(&query, filter)?.teams.nodes
    } else {
        let query = format!("query {{ viewer {{ teams(first: 1) {{ {TEAM_FIELDS} }} }} }}");
        let data: ViewerData = client.query(&query, json!({}))?;
        data.viewer.teams.nodes
    };
    nodes.into_iter().next().ok_or(Error::NoTeam)
}

fn cycle_request(team_id: &str, which: Which) -> (String, Value) {
    match which {
        Which::Active => (
            format!(
                "query($team: ID!) {{ cycles(first: 2, filter: {{ isActive: {{ eq: true }}, \
team: {{ id: {{ eq: $team }} }} }}) {{ nodes {{ {CYCLE_FIELDS} }} }} }}"
            ),
            json!({ "team": team_id }),
        ),
        Which::Number(n) => (
            format!(
                "query($team: ID!, $number: Float!) {{ cycles(first: 1, filter: {{ \
number: {{ eq: $number }}, team: {{ id: {{ eq: $team }} }} }}) {{ nodes {{ {CYCLE_FIELDS} }} }} }}"
            ),
            json!({ "team": team_id, "number": n }),
        ),
    }
}

pub fn fetch_cycle(client: &Client, team_key: Option<&str>, which: Which) -> Result<Sprint> {
    let team = fetch_team(client, team_key)?;
    let states = workflow_states(team.states.nodes);
    let (query, variables) = cycle_request(&team.id, which);
    let data: CyclesData = client.query(&query, variables)?;
    let Some(node) = data.cycles.nodes.into_iter().next() else {
        return Ok(Sprint {
            cycle: None,
            issues: Vec::new(),
            team_id: team.id,
            team_name: team.name,
            states,
        });
    };
    if node.issues.page_info.is_some_and(|p| p.has_next_page) {
        return Err(Error::TooManyPages);
    }
    let cycle = Cycle {
        id: node.id,
        number: node.number,
        name: node.name,
        starts_at: field(&node.starts_at, "startsAt", parse_instant)?,
        ends_at: field(&node.ends_at, "endsAt", parse_instant)?,
    };
    let issues = node
        .issues
        .nodes
        .into_iter()
        .map(issue_of)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(Sprint {
        cycle: Some(cycle),
        issues,
        team_id: team.id,
        team_name: team.name,
        states,
    })
}

pub fn fetch_sprint(client: &Client, team_key: Option<&str>) -> Result<Sprint> {
    fetch_cycle(client, team_key, Which::Active)
}

pub fn fetch_viewer_teams(client: &Client) -> Result<Vec<Team>> {
    let data: ViewerTeamList = client.query(VIEWER_TEAMS_QUERY, json!({}))?;
    Ok(data.viewer.teams.nodes)
}

pub fn fetch_labels(client: &Client) -> Result<Vec<Label>> {
    let data: LabelsData = client.query(LABELS_QUERY, json!({}))?;
    if data.labels.page_info.is_some_and(|p| p.has_next_page) {
        return Err(Error::TooManyPages);
    }
    Ok(data.labels.nodes)
}

pub fn fetch_detail(client: &Client, id: &str) -> Result<IssueDetail> {
    let data: DetailData = client.query(DETAIL_QUERY, json!({ "id": id }))?;
    let node = data.issue;
    let mut comments = node
        .comments
        .nodes
        .into_iter()
        .map(|c| {
            Ok(Comment {
                created_at: field(&c.created_at, "comment createdAt", parse_instant)?,
                id: c.id,
                body: c.body,
                author: c.user.map(Person::shown).unwrap_or_default(),
                parent_id: c.parent.map(|p| p.id),
                url: c.url,
            })
        })
        .collect::<std::result::Result<Vec<_>, client::Error>>()?;
    comments.sort_by_key(|c| c.created_at);
    Ok(IssueDetail {
        description: node.description.filter(|d| !d.trim().is_empty()),
        creator: node.creator.map(Person::shown),
        comments,
        more: node.comments.page_info.is_some_and(|p| p.has_next_page),
    })
}

fn create_input(ids: [&str; 3], item: &Item, parent_id: Option<&str>, labels: &[String]) -> Value {
    let [team_id, cycle_id, state_id] = ids;
    let mut input = json!({
        "teamId": team_id,
        "cycleId": cycle_id,
        "stateId": state_id,
        "title": item.title.trim(),
        "description": item.description,
        "estimate": item.estimate,
    });
    if let Some(due) = item.due {
        input["dueDate"] = json!(format_date(due));
    }
    if let Some(parent) = parent_id {
        input["parentId"] = json!(parent);
    }
    if !labels.is_empty() {
        input["labelIds"] = json!(labels);
    }
    input
}

fn create_request(input: &Value) -> (&'static str, Value) {
    (CREATE_ISSUE, json!({ "input": input }))
}

fn create_one(
    client: &Client,
    ids: [&str; 3],
    item: &Item,
    parents: &[Parent],
    resolved: &mut HashMap<String, String>,
) -> Result<(String, Option<String>)> {
    let mut labels = item.label_ids.clone();
    let mut parent_id = None;
    if let Some(identifier) = &item.parent_identifier {
        if !resolved.contains_key(identifier) {
            let found: IdData = client.query(ISSUE_ID_QUERY, json!({ "id": identifier }))?;
            resolved.insert(identifier.clone(), found.issue.id);
        }
        parent_id = resolved.get(identifier).map(String::as_str);
        let parent = parents.iter().find(|p| &p.identifier == identifier);
        if let Some(parent) = parent.filter(|_| labels.is_empty()) {
            labels.clone_from(&parent.label_ids);
        }
    }
    let (query, variables) = create_request(&create_input(ids, item, parent_id, &labels));
    let reply: CreateData = client.mutate(query, variables)?;
    match reply.create.issue.filter(|_| reply.create.success) {
        Some(issue) => Ok((issue.identifier, Some(issue.url).filter(|u| !u.is_empty()))),
        None => Err(Error::Rejected),
    }
}

pub fn create_plan(
    client: &Client,
    team_id: &str,
    cycle_id: &str,
    state_id: &str,
    items: &[Item],
    parents: &[Parent],
) -> Vec<Created> {
    let skip = duplicates(items, parents);
    let mut resolved = HashMap::new();
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let mut row = Created {
            index,
            identifier: None,
            url: None,
            skipped: skip.contains(&item.key),
            error: None,
        };
        if !row.skipped {
            let ids = [team_id, cycle_id, state_id];
            match create_one(client, ids, item, parents, &mut resolved) {
                Ok((identifier, url)) => {
                    row.identifier = Some(identifier);
                    row.url = url;
                }
                Err(e) => row.error = Some(e.to_string()),
            }
        }
        out.push(row);
    }
    out
}

fn move_to(client: &Client, issue_id: &str, state_id: &str) -> Result<()> {
    let (query, variables) = update_state_request(issue_id, state_id);
    let reply: UpdateData = client.mutate(query, variables)?;
    if reply.update.success {
        Ok(())
    } else {
        Err(Error::Rejected)
    }
}

pub fn close_issue(
    client: &Client,
    issue: &SprintIssue,
    comment: &str,
    states: &[WorkflowState],
) -> Result<()> {
    if !is_open(issue) {
        return Err(Error::NotOpen);
    }
    if comment.trim().is_empty() {
        return Err(Error::EmptyComment);
    }
    let done = done_state(states).ok_or(Error::NoDoneState)?;
    if issue.state_type != StateKind::Started
        && let Some(started) = started_state(states)
    {
        move_to(client, &issue.id, &started.id)?;
    }
    let (query, variables) = comment_request(&issue.id, comment);
    let reply: CommentData = client.mutate(query, variables)?;
    if !reply.create.success {
        return Err(Error::Rejected);
    }
    move_to(client, &issue.id, &done.id)
}

#[cfg(test)]
mod tests;
