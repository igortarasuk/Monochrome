use std::collections::BTreeMap;

use mono_core::rules::linear_flow::{
    self as rules, Closed, Due, HYGIENE_DAYS, HYGIENE_THRESHOLD, MemberScore, audit,
    close_warnings, due_on_create, estimate_choice, keep_plan_marker, parse_due, ticked,
    tightened_due,
};
use mono_core::rules::plan_draft::{Item, check, hours_of, named_parents, parents_of, weekdays_of};
use mono_core::rules::sprint::{format_date, parse_date, week_plan_named};
use mono_core::zone::LocalZone;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use time::Date;

use super::client::{self, Client, valid_id};
use super::sprint::{Label, Sprint, Which, fetch_cycle, fetch_labels, team_labels};

const TEAMS_QUERY: &str = "query { viewer { id teams(first: 50) { nodes { id key name } } } }";

const TEAM_QUERY: &str = "query($id: String!) { team(id: $id) { id key name \
states { nodes { id name type position } } \
projects(first: 100) { nodes { id name } } \
mine: projects(first: 100, filter: { members: { isMe: { eq: true } } }) { nodes { id name } } \
members(first: 100) { nodes { id name displayName email } } \
activeCycle { id number } } }";

const CYCLE_QUERY: &str = "query($team: String!, $filter: CycleFilter) { team(id: $team) { \
cycles(filter: $filter, first: 1) { nodes { id number startsAt endsAt } } } }";

const ISSUE_QUERY: &str = "query($id: String!) { issue(id: $id) { id identifier title \
description url priority estimate dueDate state { id name type } assignee { name } \
project { name } labels { nodes { id name } } parent { identifier title } cycle { number } \
children { nodes { identifier title state { name } assignee { name } } } \
comments(first: 50) { nodes { body createdAt user { name } } } } }";

const CREATE: &str = "mutation($input: IssueCreateInput!) { issueCreate(input: $input) { \
success issue { id identifier url dueDate } } }";

const UPDATE: &str = "mutation($id: String!, $input: IssueUpdateInput!) { \
issueUpdate(id: $id, input: $input) { success } }";

const COMMENT: &str = "mutation($input: CommentCreateInput!) { \
commentCreate(input: $input) { success } }";

const CYCLE_ISSUES: &str = "query($cycle: ID!) { issues(first: 150, filter: { \
cycle: { id: { eq: $cycle } }, assignee: { isMe: { eq: true } }, \
state: { type: { nin: [\"canceled\", \"duplicate\"] } } }) { nodes { identifier title \
estimate dueDate state { name } parent { identifier } children { nodes { id } } } } }";

const OPEN_ISSUES: &str = "query { issues(first: 100, filter: { assignee: { isMe: { eq: true } }, \
state: { type: { nin: [\"completed\", \"canceled\", \"duplicate\"] } } }) { nodes { identifier \
title estimate dueDate state { name } parent { identifier } children { nodes { id } } \
cycle { id } } } }";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Client(#[from] client::Error),
    #[error("{0}")]
    Invalid(String),
    #[error("linear refused the change: {0}")]
    Rejected(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;

fn invalid(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

#[derive(Clone, Debug, Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub position: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Named {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    #[serde(default, rename = "displayName")]
    pub display_name: String,
    #[serde(default)]
    pub email: String,
}

#[derive(Clone, Debug, Deserialize)]
struct CycleRef {
    id: String,
    number: f64,
}

#[derive(Clone, Debug, Deserialize)]
struct TeamNode {
    id: String,
    key: String,
    name: String,
    states: Nodes<State>,
    projects: Nodes<Named>,
    mine: Nodes<Named>,
    members: Nodes<Member>,
    #[serde(rename = "activeCycle")]
    active_cycle: Option<CycleRef>,
}

#[derive(Clone, Debug, Deserialize)]
struct TeamRef {
    id: String,
    key: String,
    name: String,
}

#[derive(Deserialize)]
struct Viewer {
    id: String,
    teams: Nodes<TeamRef>,
}

#[derive(Deserialize)]
struct TeamData {
    team: TeamNode,
}

#[derive(Deserialize)]
struct ViewerData {
    viewer: Viewer,
}

#[derive(Clone, Debug)]
pub struct Team {
    pub id: String,
    pub key: String,
    pub name: String,
    pub states: Vec<State>,
    pub projects: Vec<Named>,
    pub mine: Vec<Named>,
    pub pinned: Vec<String>,
    pub members: Vec<Member>,
    pub labels: Vec<Label>,
    pub me: String,
    active_cycle: Option<CycleRef>,
}

pub fn team(client: &Client, key: &str) -> Result<Team> {
    let data: ViewerData = client.query(TEAMS_QUERY, json!({}))?;
    let mut teams = data.viewer.teams.nodes;
    let key = key.trim();
    let node = if key.is_empty() {
        if teams.len() != 1 {
            return Err(invalid(
                "set Settings → Linear → team: you are in more than one team",
            ));
        }
        teams.remove(0).id
    } else {
        let at = teams
            .iter()
            .position(|t| t.key.eq_ignore_ascii_case(key) || t.name.eq_ignore_ascii_case(key))
            .ok_or_else(|| invalid(format!("linear team `{key}` not found")))?;
        teams.swap_remove(at).id
    };
    let node = client
        .query::<TeamData>(TEAM_QUERY, json!({ "id": node }))?
        .team;
    let labels = team_labels(
        &fetch_labels(client).map_err(|e| invalid(e.to_string()))?,
        &node.id,
    );
    let mut states = node.states.nodes;
    states.sort_by(|a, b| a.position.total_cmp(&b.position));
    Ok(Team {
        id: node.id,
        key: node.key,
        name: node.name,
        states,
        projects: node.projects.nodes,
        mine: node.mine.nodes,
        pinned: Vec::new(),
        members: node.members.nodes,
        labels,
        me: data.viewer.id,
        active_cycle: node.active_cycle,
    })
}

impl Team {
    fn state(&self, name: &str) -> Result<&State> {
        let want = name.trim();
        self.states
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(want))
            .ok_or_else(|| {
                let known: Vec<&str> = self.states.iter().map(|s| s.name.as_str()).collect();
                invalid(format!(
                    "state `{want}` not found; known: {}",
                    known.join(", ")
                ))
            })
    }

    fn of_kind(&self, kind: &str) -> Option<&State> {
        let mut found = self.states.iter().filter(|s| s.kind == kind);
        let first = found.next()?;
        Some(
            std::iter::once(first)
                .chain(found)
                .find(|s| s.name.eq_ignore_ascii_case("in progress"))
                .unwrap_or(first),
        )
    }

    fn started(&self) -> Result<&State> {
        self.of_kind("started")
            .ok_or_else(|| invalid("the team has no started state"))
    }

    fn done(&self) -> Result<&State> {
        self.of_kind("completed")
            .ok_or_else(|| invalid("the team has no done state"))
    }

    fn project(&self, name: &str) -> Result<&Named> {
        let want = name.trim();
        self.projects
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(want))
            .ok_or_else(|| {
                let known: Vec<&str> = self.projects.iter().map(|p| p.name.as_str()).collect();
                invalid(format!(
                    "project `{want}` not found; known: {}",
                    known.join(", ")
                ))
            })
    }

    fn label_ids(&self, names: &[String]) -> Result<Vec<String>> {
        names
            .iter()
            .map(|name| {
                self.labels
                    .iter()
                    .find(|l| l.name.eq_ignore_ascii_case(name.trim()))
                    .map(|l| l.id.clone())
                    .ok_or_else(|| invalid(format!("label `{}` not found", name.trim())))
            })
            .collect()
    }

    fn member(&self, who: &str) -> Result<String> {
        let want = who.trim().to_lowercase();
        if want.is_empty() || want == "me" {
            return Ok(self.me.clone());
        }
        let login = want.split('@').next().unwrap_or(&want);
        self.members
            .iter()
            .find(|m| {
                let email = m.email.to_lowercase();
                email == want
                    || email.split('@').next() == Some(login)
                    || m.display_name.to_lowercase() == want
                    || m.name.to_lowercase() == want
            })
            .map(|m| m.id.clone())
            .ok_or_else(|| invalid(format!("member `{who}` not found")))
    }

    pub fn project_names(&self) -> Vec<String> {
        self.projects.iter().map(|p| p.name.clone()).collect()
    }

    pub fn classify_projects(&self) -> Vec<String> {
        let pinned: Vec<String> = self
            .projects
            .iter()
            .filter(|p| self.pinned.iter().any(|n| n.eq_ignore_ascii_case(&p.name)))
            .map(|p| p.name.clone())
            .collect();
        if !pinned.is_empty() {
            return pinned;
        }
        let pool = if self.mine.is_empty() {
            &self.projects
        } else {
            &self.mine
        };
        pool.iter().map(|p| p.name.clone()).collect()
    }

    pub fn label_names(&self) -> Vec<String> {
        self.labels.iter().map(|l| l.name.clone()).collect()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Catalog {
    pub team: String,
    pub key: String,
    pub active_cycle: Option<u32>,
    pub states: Vec<String>,
    pub labels: Vec<String>,
    pub projects: Vec<String>,
    pub filed_under: Vec<String>,
    pub members: Vec<String>,
}

fn whole(n: f64) -> u32 {
    if n.is_finite() && n >= 0.0 && n <= f64::from(u32::MAX) {
        format!("{n:.0}").parse().unwrap_or(0)
    } else {
        0
    }
}

pub fn catalog(team: &Team) -> Catalog {
    Catalog {
        team: team.name.clone(),
        key: team.key.clone(),
        active_cycle: team.active_cycle.as_ref().map(|c| whole(c.number)),
        states: team
            .states
            .iter()
            .map(|s| format!("{} ({})", s.name, s.kind))
            .collect(),
        labels: team.label_names(),
        projects: team.project_names(),
        filed_under: team.classify_projects(),
        members: team
            .members
            .iter()
            .map(|m| {
                let login = m.email.split('@').next().unwrap_or("");
                format!("{} <{login}>", m.name)
            })
            .collect(),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cycle {
    pub id: String,
    #[serde(deserialize_with = "number")]
    pub number: u32,
    #[serde(rename = "startsAt")]
    pub starts_at: String,
    #[serde(rename = "endsAt")]
    pub ends_at: String,
}

fn number<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<u32, D::Error> {
    Ok(whole(f64::deserialize(d)?))
}

#[derive(Deserialize)]
struct CycleTeam {
    cycles: Nodes<Cycle>,
}

#[derive(Deserialize)]
struct CycleData {
    team: CycleTeam,
}

pub fn cycle(client: &Client, team: &Team, spec: &str) -> Result<Cycle> {
    let text = spec.trim().to_lowercase();
    let filter = match text.as_str() {
        "" | "current" | "next" => {
            let active = team
                .active_cycle
                .as_ref()
                .ok_or_else(|| invalid("the team has no active cycle"))?;
            if text == "next" {
                json!({ "number": { "eq": active.number + 1.0 } })
            } else {
                json!({ "id": { "eq": active.id } })
            }
        }
        t if t.bytes().all(|b| b.is_ascii_digit()) => {
            let n: u32 = t.parse().map_err(|_| invalid("cycle number too large"))?;
            json!({ "number": { "eq": n } })
        }
        t => {
            let day = parse_date(t).ok_or_else(|| {
                invalid(format!("cycle `{spec}`: current, next, N or YYYY-MM-DD"))
            })?;
            let d = format_date(day);
            json!({ "startsAt": { "lte": format!("{d}T23:59:59Z") }, "endsAt": { "gte": format!("{d}T00:00:00Z") } })
        }
    };
    let data: CycleData =
        client.query(CYCLE_QUERY, json!({ "team": team.id, "filter": filter }))?;
    data.team
        .cycles
        .nodes
        .into_iter()
        .next()
        .ok_or_else(|| invalid(format!("cycle `{spec}` not found")))
}

fn checked_id(id: &str) -> Result<&str> {
    let id = id.trim();
    if valid_id(id) {
        Ok(id)
    } else {
        Err(invalid(format!("`{id}` is not a linear issue id")))
    }
}

#[derive(Deserialize)]
struct IssueData {
    issue: Value,
}

pub fn issue(client: &Client, id: &str) -> Result<Value> {
    let data: IssueData = client.query(ISSUE_QUERY, json!({ "id": checked_id(id)? }))?;
    Ok(data.issue)
}

#[derive(Clone, Debug, Deserialize)]
struct Current {
    id: String,
    identifier: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "dueDate")]
    due_date: Option<String>,
    #[serde(default)]
    estimate: Option<f64>,
    state: State,
    labels: Nodes<Named>,
}

fn current(client: &Client, id: &str) -> Result<Current> {
    let value = issue(client, id)?;
    serde_json::from_value(value).map_err(|e| invalid(format!("issue `{id}`: {e}")))
}

#[derive(Deserialize)]
struct Success {
    success: bool,
}

#[derive(Deserialize)]
struct UpdateData {
    #[serde(rename = "issueUpdate")]
    update: Success,
}

#[derive(Deserialize)]
struct CommentData {
    #[serde(rename = "commentCreate")]
    create: Success,
}

fn update(client: &Client, uuid: &str, input: &Map<String, Value>) -> Result<()> {
    if input.is_empty() {
        return Ok(());
    }
    let data: UpdateData = client.mutate(UPDATE, json!({ "id": uuid, "input": input }))?;
    if data.update.success {
        Ok(())
    } else {
        Err(Error::Rejected("issueUpdate"))
    }
}

fn post_comment(client: &Client, uuid: &str, body: &str) -> Result<()> {
    let data: CommentData = client.mutate(
        COMMENT,
        json!({ "input": { "issueId": uuid, "body": body } }),
    )?;
    if data.create.success {
        Ok(())
    } else {
        Err(Error::Rejected("commentCreate"))
    }
}

fn due_value(due: Option<Date>) -> Value {
    due.map_or(Value::Null, |d| Value::String(format_date(d)))
}

pub type Classifier<'a> =
    &'a dyn Fn(&str, &str, &[String], &[String]) -> Option<(String, Vec<String>)>;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Fields {
    pub title: Option<String>,
    pub description: Option<String>,
    pub parent: Option<String>,
    pub state: Option<String>,
    pub project: Option<String>,
    pub labels: Option<Vec<String>>,
    pub assignee: Option<String>,
    pub estimate: Option<u32>,
    pub priority: Option<String>,
    pub due: Option<String>,
    pub cycle: Option<String>,
    #[serde(default)]
    pub override_estimate: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub identifier: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub done: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn priority_of(text: &str) -> Result<u8> {
    rules::priority(text).ok_or_else(|| {
        invalid(format!(
            "priority `{text}`: none, urgent, high, medium or low"
        ))
    })
}

fn parent_uuid(client: &Client, parent: &str) -> Result<String> {
    Ok(current(client, parent)?.id)
}

#[derive(Deserialize)]
struct CreatedIssue {
    id: String,
    identifier: String,
    url: String,
    #[serde(default, rename = "dueDate")]
    due_date: Option<String>,
}

#[derive(Deserialize)]
struct CreatePayload {
    success: bool,
    issue: Option<CreatedIssue>,
}

#[derive(Deserialize)]
struct CreateData {
    #[serde(rename = "issueCreate")]
    create: CreatePayload,
}

pub fn create(
    client: &Client,
    team: &Team,
    f: &Fields,
    today: Date,
    classify: Classifier<'_>,
) -> Result<Outcome> {
    let title = f
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| invalid("a title is required"))?;
    let description = f.description.clone().unwrap_or_default();
    let mut warnings = Vec::new();
    if description.trim().is_empty() {
        warnings.push("no description: an empty description degrades the issue".to_owned());
    }
    let state = match f.state.as_deref() {
        Some(name) => team.state(name)?,
        None => team
            .states
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case("todo"))
            .or_else(|| team.of_kind("unstarted"))
            .ok_or_else(|| invalid("the team has no todo state"))?,
    };
    let started = state.kind == "started";
    let due = due_on_create(
        parse_due(f.due.as_deref(), today).map_err(invalid)?,
        started,
        today,
    );
    let mut input = Map::new();
    input.insert("title".into(), title.into());
    input.insert("teamId".into(), team.id.clone().into());
    input.insert("stateId".into(), state.id.clone().into());
    if !description.trim().is_empty() {
        input.insert("description".into(), description.clone().into());
    }
    if let Some(parent) = f.parent.as_deref() {
        input.insert("parentId".into(), parent_uuid(client, parent)?.into());
    }
    if let Some(project) = f.project.as_deref() {
        input.insert("projectId".into(), team.project(project)?.id.clone().into());
    }
    if let Some(labels) = &f.labels {
        input.insert("labelIds".into(), json!(team.label_ids(labels)?));
    }
    input.insert(
        "assigneeId".into(),
        team.member(f.assignee.as_deref().unwrap_or("me"))?.into(),
    );
    if let Some(estimate) = f.estimate {
        input.insert("estimate".into(), estimate.into());
    }
    input.insert(
        "priority".into(),
        priority_of(f.priority.as_deref().unwrap_or("medium"))?.into(),
    );
    input.insert("dueDate".into(), due_value(due));
    if let Some(spec) = f.cycle.as_deref() {
        input.insert("cycleId".into(), cycle(client, team, spec)?.id.into());
    }
    let data: CreateData = client.mutate(CREATE, json!({ "input": input }))?;
    let made = data
        .create
        .issue
        .filter(|_| data.create.success)
        .ok_or(Error::Rejected("issueCreate"))?;
    let mut done = vec![format!(
        "created, due {}",
        made.due_date.as_deref().unwrap_or("—")
    )];
    if f.project.is_none() && f.labels.is_none() {
        let set = classify_into(client, team, &made.id, title, &description, classify);
        match set {
            Ok(true) => done.push("project and labels set".to_owned()),
            Ok(false) => {}
            Err(e) => tracing::warn!(issue = %made.identifier, "classification not written: {e}"),
        }
    }
    Ok(Outcome {
        identifier: made.identifier,
        url: Some(made.url),
        done,
        warnings,
    })
}

fn classify_into(
    client: &Client,
    team: &Team,
    uuid: &str,
    title: &str,
    description: &str,
    classify: Classifier<'_>,
) -> Result<bool> {
    let projects = team.classify_projects();
    let labels = team.label_names();
    let Some((project, tags)) = classify(title, description, &projects, &labels) else {
        return Ok(false);
    };
    let tags = rules::kept_tags(tags, &labels);
    let mut input = Map::new();
    if let Ok(p) = team.project(&project) {
        input.insert("projectId".into(), p.id.clone().into());
    }
    if !tags.is_empty() {
        input.insert("labelIds".into(), json!(team.label_ids(&tags)?));
    }
    tracing::info!(project = %project, tags = %tags.join(","), "linear classification");
    let any = !input.is_empty();
    update(client, uuid, &input)?;
    Ok(any)
}

pub fn retag(client: &Client, team: &Team, id: &str, classify: Classifier<'_>) -> Result<Outcome> {
    let value = issue(client, id)?;
    let uuid = value["id"].as_str().unwrap_or_default().to_owned();
    let title = value["title"].as_str().unwrap_or_default();
    let description = value["description"].as_str().unwrap_or_default();
    let set = classify_into(client, team, &uuid, title, description, classify)?;
    Ok(Outcome {
        identifier: value["identifier"].as_str().unwrap_or(id).to_owned(),
        url: None,
        done: vec![if set {
            "project and labels set".to_owned()
        } else {
            "classification found nothing to set".to_owned()
        }],
        warnings: Vec::new(),
    })
}

pub fn edit(client: &Client, team: &Team, id: &str, f: &Fields, today: Date) -> Result<Outcome> {
    let cur = current(client, id)?;
    let mut input = Map::new();
    let mut done = Vec::new();
    let mut warnings = Vec::new();
    if let Some(title) = f.title.as_deref().filter(|t| !t.trim().is_empty()) {
        input.insert("title".into(), title.into());
    }
    if let Some(desc) = f.description.as_deref().filter(|d| !d.trim().is_empty()) {
        input.insert(
            "description".into(),
            keep_plan_marker(cur.description.as_deref(), desc).into(),
        );
    }
    let choice = estimate_choice(f.estimate, cur.description.as_deref(), f.override_estimate);
    warnings.extend(choice.note);
    if let Some(estimate) = choice.write {
        input.insert("estimate".into(), estimate.into());
    }
    let mut started = false;
    if let Some(name) = f.state.as_deref() {
        let state = team.state(name)?;
        started = state.kind == "started";
        input.insert("stateId".into(), state.id.clone().into());
    }
    if let Some(project) = f.project.as_deref() {
        input.insert("projectId".into(), team.project(project)?.id.clone().into());
    }
    if let Some(labels) = &f.labels {
        input.insert("labelIds".into(), json!(team.label_ids(labels)?));
    }
    if let Some(who) = f.assignee.as_deref() {
        input.insert("assigneeId".into(), team.member(who)?.into());
    }
    if let Some(p) = f.priority.as_deref() {
        input.insert("priority".into(), priority_of(p)?.into());
    }
    if let Some(parent) = f.parent.as_deref() {
        input.insert("parentId".into(), parent_uuid(client, parent)?.into());
    }
    match parse_due(f.due.as_deref(), today).map_err(invalid)? {
        Due::Default if started => {
            let due = rules::days_from(today, rules::DUE_STARTED_DAYS);
            input.insert("dueDate".into(), due_value(Some(due)));
            done.push(format!("due → {}", format_date(due)));
        }
        Due::Default => {}
        Due::Clear => {
            input.insert("dueDate".into(), Value::Null);
            done.push("due → —".to_owned());
        }
        Due::On(d) => {
            input.insert("dueDate".into(), due_value(Some(d)));
            done.push(format!("due → {}", format_date(d)));
        }
    }
    if let Some(spec) = f.cycle.as_deref() {
        if spec.trim().eq_ignore_ascii_case("none") {
            input.insert("cycleId".into(), Value::Null);
            done.push("cycle → —".to_owned());
        } else {
            let c = cycle(client, team, spec)?;
            done.push(format!("cycle → #{}", c.number));
            input.insert("cycleId".into(), c.id.into());
        }
    }
    update(client, &cur.id, &input)?;
    done.insert(0, "updated".to_owned());
    Ok(Outcome {
        identifier: cur.identifier,
        url: None,
        done,
        warnings,
    })
}

pub fn start(
    client: &Client,
    team: &Team,
    id: &str,
    comment: Option<&str>,
    due: Option<&str>,
    today: Date,
) -> Result<Outcome> {
    let cur = current(client, id)?;
    let mut done = Vec::new();
    if cur.state.kind == "started" {
        done.push(format!("already {}", cur.state.name));
    } else {
        let started = team.started()?;
        update(
            client,
            &cur.id,
            &Map::from_iter([("stateId".into(), started.id.clone().into())]),
        )?;
        done.push(format!("{} → {}", cur.state.name, started.name));
    }
    let new_due = match parse_due(due, today).map_err(invalid)? {
        Due::Default => {
            tightened_due(cur.due_date.as_deref().and_then(parse_date), today).map(Some)
        }
        Due::Clear => Some(None),
        Due::On(d) => Some(Some(d)),
    };
    match new_due {
        Some(d) => {
            update(
                client,
                &cur.id,
                &Map::from_iter([("dueDate".into(), due_value(d))]),
            )?;
            done.push(format!(
                "due {} → {}",
                cur.due_date.as_deref().unwrap_or("—"),
                d.map_or_else(|| "—".to_owned(), format_date)
            ));
        }
        None => done.push(format!(
            "due {} kept",
            cur.due_date.as_deref().unwrap_or("—")
        )),
    }
    if let Some(text) = comment.filter(|c| !c.trim().is_empty()) {
        post_comment(client, &cur.id, text)?;
        done.push("comment posted".to_owned());
    }
    Ok(Outcome {
        identifier: cur.identifier,
        url: None,
        done,
        warnings: Vec::new(),
    })
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Close {
    pub comment: String,
    #[serde(default)]
    pub keep_unchecked: bool,
    pub estimate: Option<u32>,
    #[serde(default)]
    pub override_estimate: bool,
}

const TERMINAL: [&str; 2] = ["completed", "canceled"];

pub fn close(client: &Client, team: &Team, id: &str, c: &Close, today: Date) -> Result<Outcome> {
    if c.comment.trim().is_empty() {
        return Err(invalid("a closing comment is required"));
    }
    let cur = current(client, id)?;
    let mut done = Vec::new();
    let mut warnings = Vec::new();
    let choice = estimate_choice(c.estimate, cur.description.as_deref(), c.override_estimate);
    warnings.extend(choice.note);
    let mut estimate = cur.estimate;
    if let Some(e) = choice.write.filter(|e| Some(f64::from(*e)) != cur.estimate) {
        update(
            client,
            &cur.id,
            &Map::from_iter([("estimate".into(), e.into())]),
        )?;
        done.push(format!("estimate → {e}h"));
        estimate = Some(f64::from(e));
    }
    let tick = |done: &mut Vec<String>| -> Result<()> {
        if c.keep_unchecked {
            return Ok(());
        }
        let (text, n) = ticked(cur.description.as_deref().unwrap_or(""));
        if n > 0 {
            update(
                client,
                &cur.id,
                &Map::from_iter([("description".into(), text.into())]),
            )?;
            done.push(format!("{n} checklist item(s) ticked"));
        }
        Ok(())
    };
    if TERMINAL.contains(&cur.state.kind.as_str()) {
        post_comment(client, &cur.id, &c.comment)?;
        done.push(format!(
            "was already {}: closing comment posted",
            cur.state.name
        ));
        tick(&mut done)?;
        return Ok(Outcome {
            identifier: cur.identifier,
            url: None,
            done,
            warnings,
        });
    }
    if cur.state.kind != "started" {
        let started = team.started()?;
        update(
            client,
            &cur.id,
            &Map::from_iter([("stateId".into(), started.id.clone().into())]),
        )?;
        done.push(format!("{} → {} (workflow)", cur.state.name, started.name));
    }
    post_comment(client, &cur.id, &c.comment)?;
    done.push("closing comment posted".to_owned());
    tick(&mut done)?;
    if let Some(due) = cur
        .due_date
        .as_deref()
        .and_then(parse_date)
        .filter(|d| *d < today)
    {
        warnings.push(format!("closed past its due date {}", format_date(due)));
    }
    let finished = team.done()?;
    update(
        client,
        &cur.id,
        &Map::from_iter([("stateId".into(), finished.id.clone().into())]),
    )?;
    done.push(format!("→ {}", finished.name));
    warnings.extend(close_warnings(estimate, cur.labels.nodes.len()));
    Ok(Outcome {
        identifier: cur.identifier,
        url: None,
        done,
        warnings,
    })
}

pub fn comment(client: &Client, id: &str, body: &str) -> Result<Outcome> {
    if body.trim().is_empty() {
        return Err(invalid("the comment is empty"));
    }
    let cur = current(client, id)?;
    post_comment(client, &cur.id, body)?;
    Ok(Outcome {
        identifier: cur.identifier,
        url: None,
        done: vec!["comment posted".to_owned()],
        warnings: Vec::new(),
    })
}

#[derive(Clone, Debug, Deserialize)]
struct IdNode {
    id: String,
}

#[derive(Clone, Debug, Deserialize)]
struct SprintNode {
    identifier: String,
    title: String,
    #[serde(default)]
    estimate: Option<f64>,
    #[serde(default, rename = "dueDate")]
    due_date: Option<String>,
    state: StateName,
    #[serde(default)]
    parent: Option<ParentId>,
    children: Nodes<IdNode>,
    #[serde(default)]
    cycle: Option<IdNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct StateName {
    name: String,
}

#[derive(Clone, Debug, Deserialize)]
struct ParentId {
    identifier: String,
}

#[derive(Deserialize)]
struct IssuesData {
    issues: Nodes<SprintNode>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub identifier: String,
    pub title: String,
    pub state: String,
    pub hours: Option<f64>,
    pub is_parent: bool,
    pub due: Option<String>,
    pub parent: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SprintView {
    pub cycle: u32,
    pub starts: String,
    pub ends: String,
    pub issues: Vec<Row>,
    pub hours_by_day: BTreeMap<String, f64>,
    pub planned: f64,
    pub target: u32,
    pub gap: f64,
    pub open_outside: Vec<Row>,
}

fn row(n: SprintNode) -> Row {
    let is_parent = !n.children.nodes.is_empty();
    Row {
        identifier: n.identifier,
        title: n.title,
        state: n.state.name,
        hours: n.estimate.filter(|_| !is_parent),
        is_parent,
        due: n.due_date,
        parent: n.parent.map(|p| p.identifier),
    }
}

pub fn sprint(client: &Client, team: &Team, spec: &str, target: u32) -> Result<SprintView> {
    let c = cycle(client, team, spec)?;
    let data: IssuesData = client.query(CYCLE_ISSUES, json!({ "cycle": c.id }))?;
    let mut issues: Vec<Row> = data.issues.nodes.into_iter().map(row).collect();
    issues.sort_by(|a, b| {
        (a.due.as_deref().unwrap_or("9"), &a.identifier)
            .cmp(&(b.due.as_deref().unwrap_or("9"), &b.identifier))
    });
    let mut hours_by_day: BTreeMap<String, f64> = BTreeMap::new();
    let mut planned = 0.0;
    for r in &issues {
        if let Some(h) = r.hours {
            planned += h;
            *hours_by_day
                .entry(r.due.clone().unwrap_or_else(|| "—".to_owned()))
                .or_default() += h;
        }
    }
    let open: IssuesData = client.query(OPEN_ISSUES, json!({}))?;
    let mut open_outside: Vec<Row> = open
        .issues
        .nodes
        .into_iter()
        .filter(|n| n.cycle.as_ref().is_none_or(|x| x.id != c.id))
        .map(row)
        .collect();
    open_outside.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    Ok(SprintView {
        cycle: c.number,
        starts: c.starts_at.chars().take(10).collect(),
        ends: c.ends_at.chars().take(10).collect(),
        issues,
        hours_by_day,
        planned,
        target,
        gap: (f64::from(target) - planned).max(0.0),
        open_outside,
    })
}

#[derive(Clone, Debug, Deserialize)]
pub struct PlanRow {
    #[serde(default)]
    pub parent: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub estimate: u32,
    pub due: String,
    #[serde(default)]
    pub labels: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PlanReady {
    pub cycle: u32,
    #[serde(skip)]
    pub items: Vec<Item>,
    pub rows: usize,
    pub hours: u32,
    pub day_totals: BTreeMap<String, u32>,
    pub skipped: Vec<String>,
}

pub const PLAN_KEY: &str = "agent-";

fn row_number(key: &str) -> usize {
    key.strip_prefix(PLAN_KEY)
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

pub fn plan_rows(
    team: &Team,
    sprint: &Sprint,
    rows: Vec<PlanRow>,
    zone: &LocalZone,
) -> Result<PlanReady> {
    let cycle = sprint
        .cycle
        .as_ref()
        .ok_or_else(|| invalid("the cycle is not found"))?;
    if rows.is_empty() {
        return Err(invalid("the plan has no items"));
    }
    let mut problems: Vec<(usize, String)> = Vec::new();
    let mut items = Vec::new();
    for (ix, row) in rows.into_iter().enumerate() {
        let n = ix + 1;
        let due = parse_date(row.due.trim());
        if due.is_none() {
            problems.push((n, format!("bad due {:?}, want YYYY-MM-DD", row.due)));
        }
        let label_ids = team.label_ids(&row.labels).unwrap_or_else(|e| {
            problems.push((n, e.to_string()));
            Vec::new()
        });
        items.push(Item {
            key: format!("{PLAN_KEY}{n}"),
            parent_identifier: row
                .parent
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty()),
            title: row.title,
            description: row.description,
            estimate: row.estimate,
            due,
            label_ids,
        });
    }
    let week = week_plan_named(Some(cycle), &sprint.issues, zone, &named_parents(&items));
    let verdict = check(
        &items,
        &weekdays_of(&week),
        &parents_of(&week, &sprint.issues),
        &hours_of(&week),
    );
    for (key, found) in &verdict.errors {
        for e in found {
            problems.push((row_number(key), e.clone()));
        }
    }
    if !problems.is_empty() {
        problems.sort();
        problems.dedup();
        let lines: Vec<String> = problems.iter().map(|(n, e)| format!("#{n}: {e}")).collect();
        return Err(invalid(lines.join("\n")));
    }
    if !verdict.valid {
        return Err(invalid("every item exists already"));
    }
    let mut skipped: Vec<(usize, String)> = items
        .iter()
        .filter(|i| verdict.duplicates.contains(&i.key))
        .map(|i| (row_number(&i.key), i.title.clone()))
        .collect();
    skipped.sort();
    let sent: Vec<Item> = items
        .into_iter()
        .filter(|i| !verdict.duplicates.contains(&i.key))
        .collect();
    Ok(PlanReady {
        cycle: cycle.number,
        rows: sent.len(),
        hours: sent.iter().map(|i| i.estimate).sum(),
        items: sent,
        day_totals: verdict
            .hours_by_day
            .iter()
            .map(|(d, h)| (format_date(*d), *h))
            .collect(),
        skipped: skipped
            .into_iter()
            .map(|(n, t)| format!("#{n}: {t} exists already"))
            .collect(),
    })
}

pub fn plan(
    client: &Client,
    team: &Team,
    spec: &str,
    rows: Vec<PlanRow>,
    zone: &LocalZone,
) -> Result<PlanReady> {
    let number = cycle(client, team, spec)?.number;
    let sprint = fetch_cycle(client, Some(&team.key), Which::Number(number))
        .map_err(|e| invalid(e.to_string()))?;
    plan_rows(team, &sprint, rows, zone)
}

const CLOSED_QUERY: &str = "query($filter: IssueFilter) { issues(filter: $filter, first: 200) { \
pageInfo { hasNextPage } nodes { identifier title estimate startedAt completedAt \
assignee { id displayName } labels(first: 1) { nodes { id } } comments(first: 1) { nodes { id } } } } }";

#[derive(Deserialize)]
struct ClosedData {
    issues: ClosedPage,
}

#[derive(Deserialize)]
struct ClosedPage {
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
    nodes: Vec<ClosedNode>,
}

#[derive(Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    has_next_page: bool,
}

#[derive(Deserialize)]
struct Who {
    #[serde(rename = "displayName")]
    display_name: String,
}

#[derive(Deserialize)]
struct ClosedNode {
    identifier: String,
    title: String,
    estimate: Option<f64>,
    #[serde(rename = "startedAt")]
    started_at: Option<String>,
    assignee: Option<Who>,
    labels: Nodes<Value>,
    comments: Nodes<Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct HygieneView {
    pub scope: String,
    pub threshold: u32,
    pub issues: usize,
    pub below: Vec<String>,
    pub members: Vec<MemberScore>,
}

#[derive(Clone, Debug, Default)]
pub struct HygieneAsk {
    pub assignee: Option<String>,
    pub days: Option<u32>,
    pub cycle: Option<String>,
    pub threshold: Option<u32>,
}

pub fn closed_of(data: Value) -> Result<Vec<Closed>> {
    let data: ClosedData =
        serde_json::from_value(data).map_err(|e| invalid(format!("closed issues: {e}")))?;
    if data.issues.page_info.has_next_page {
        return Err(invalid(
            "more than 200 closed issues; narrow the window with days, cycle or assignee",
        ));
    }
    Ok(data
        .issues
        .nodes
        .into_iter()
        .map(|n| Closed {
            identifier: n.identifier,
            title: n.title,
            member: n
                .assignee
                .map_or_else(|| "Unassigned".to_owned(), |a| a.display_name),
            estimate: n.estimate.is_some(),
            labels: !n.labels.nodes.is_empty(),
            comment: !n.comments.nodes.is_empty(),
            workflow: n.started_at.is_some(),
        })
        .collect())
}

pub fn hygiene(
    client: &Client,
    team: &Team,
    ask: &HygieneAsk,
    now: time::OffsetDateTime,
) -> Result<HygieneView> {
    let mut filter = json!({
        "team": { "id": { "eq": team.id } },
        "state": { "type": { "eq": "completed" } },
    });
    let scope = if let Some(spec) = ask.cycle.as_deref() {
        let c = cycle(client, team, spec)?;
        filter["cycle"] = json!({ "id": { "eq": c.id } });
        format!(
            "cycle #{} ({} → {})",
            c.number,
            c.starts_at.get(..10).unwrap_or(&c.starts_at),
            c.ends_at.get(..10).unwrap_or(&c.ends_at)
        )
    } else {
        let days = ask.days.unwrap_or(HYGIENE_DAYS);
        let since = now - time::Duration::days(i64::from(days));
        let stamp = since
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|e| invalid(e.to_string()))?;
        filter["completedAt"] = json!({ "gte": stamp });
        format!("last {days} days")
    };
    if let Some(who) = ask.assignee.as_deref() {
        filter["assignee"] = json!({ "id": { "eq": team.member(who)? } });
    }
    let data: Value = client.query(CLOSED_QUERY, json!({ "filter": filter }))?;
    let closed = closed_of(data)?;
    let threshold = ask.threshold.unwrap_or(HYGIENE_THRESHOLD);
    let members = audit(&closed, threshold);
    Ok(HygieneView {
        scope,
        threshold,
        issues: closed.len(),
        below: members
            .iter()
            .filter(|m| m.below)
            .map(|m| m.member.clone())
            .collect(),
        members,
    })
}

#[cfg(test)]
mod tests;
