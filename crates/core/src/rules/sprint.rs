use std::cmp::Ordering;

use time::format_description::FormatItem;
use time::macros::format_description;
use time::{Date, Duration, OffsetDateTime, Weekday};

use crate::zone::LocalZone;

pub const DAY_HOURS: u32 = 8;

const MAX_DAYS: usize = 31;

const DATE_FORMAT: &[FormatItem<'static>] = format_description!("[year]-[month]-[day]");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cycle {
    pub id: String,
    pub number: u32,
    pub name: String,
    pub starts_at: OffsetDateTime,
    pub ends_at: OffsetDateTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateKind {
    Unstarted,
    Started,
    Completed,
    Canceled,
    Backlog,
    Triage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowState {
    pub id: String,
    pub name: String,
    pub kind: StateKind,
    pub position: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SprintIssue {
    pub id: String,
    pub identifier: String,
    pub title: String,
    pub url: String,
    pub state_name: String,
    pub state_type: StateKind,
    pub estimate: Option<u32>,
    pub due: Option<Date>,
    pub completed_at: Option<OffsetDateTime>,
    pub updated_at: OffsetDateTime,
    pub last_comment_at: Option<OffsetDateTime>,
    pub parent_identifier: Option<String>,
    pub child_count: u32,
    pub has_description: Option<bool>,
    pub label_ids: Vec<String>,
    pub description: Option<String>,
    pub project: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    pub date: Date,
    pub issues: Vec<SprintIssue>,
    pub hours: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub days: Vec<Day>,
    pub unscheduled: Vec<SprintIssue>,
    pub parents: Vec<SprintIssue>,
    pub total_hours: u32,
    pub done_hours: u32,
}

pub fn parse_date(text: &str) -> Option<Date> {
    Date::parse(text, DATE_FORMAT).ok()
}

pub fn format_date(date: Date) -> String {
    date.format(DATE_FORMAT).unwrap_or_default()
}

pub fn add_days(date: Date, days: i64) -> Option<Date> {
    date.checked_add(Duration::days(days))
}

pub fn parse_instant(text: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()
}

pub fn weekdays(cycle: &Cycle, zone: &LocalZone) -> Vec<Date> {
    if cycle.ends_at <= cycle.starts_at {
        return Vec::new();
    }
    let last = zone.date_at(cycle.ends_at - Duration::nanoseconds(1));
    let mut days = Vec::new();
    let mut day = Some(zone.date_at(cycle.starts_at));
    while let Some(d) = day.filter(|d| *d <= last && days.len() < MAX_DAYS) {
        if !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
            days.push(d);
        }
        day = d.next_day();
    }
    days
}

pub fn issue_hours(issue: &SprintIssue) -> u32 {
    issue.estimate.unwrap_or(0)
}

pub fn is_done(issue: &SprintIssue) -> bool {
    issue.state_type == StateKind::Completed
}

pub fn is_open(issue: &SprintIssue) -> bool {
    !matches!(issue.state_type, StateKind::Completed | StateKind::Canceled)
}

pub fn is_overdue(issue: &SprintIssue, today: Date) -> bool {
    is_open(issue) && issue.due.is_some_and(|due| due < today)
}

pub fn placement(issue: &SprintIssue, zone: &LocalZone) -> Option<Date> {
    if is_done(issue)
        && let Some(at) = issue.completed_at
    {
        return Some(zone.date_at(at));
    }
    issue.due
}

fn identifier_order(a: &str, b: &str) -> Ordering {
    let split = |s: &'_ str| {
        let (prefix, number) = s.rsplit_once('-').unwrap_or((s, ""));
        (prefix.to_owned(), number.parse::<u64>().ok())
    };
    let (pa, na) = split(a);
    let (pb, nb) = split(b);
    pa.cmp(&pb).then(na.cmp(&nb)).then_with(|| a.cmp(b))
}

pub const WEEK_DAYS: usize = 5;

pub fn week_plan(cycle: Option<&Cycle>, issues: &[SprintIssue], zone: &LocalZone) -> Plan {
    week_plan_named(cycle, issues, zone, &[])
}

pub fn week_plan_named(
    cycle: Option<&Cycle>,
    issues: &[SprintIssue],
    zone: &LocalZone,
    named: &[&str],
) -> Plan {
    let mut plan = build_plan_named(cycle, issues, zone, named);
    for day in plan.days.split_off(plan.days.len().min(WEEK_DAYS)) {
        plan.unscheduled.extend(day.issues);
    }
    plan
}

pub fn build_plan(cycle: Option<&Cycle>, issues: &[SprintIssue], zone: &LocalZone) -> Plan {
    build_plan_named(cycle, issues, zone, &[])
}

fn build_plan_named(
    cycle: Option<&Cycle>,
    issues: &[SprintIssue],
    zone: &LocalZone,
    named: &[&str],
) -> Plan {
    let mut sorted: Vec<&SprintIssue> = issues.iter().collect();
    sorted.sort_by(|a, b| identifier_order(&a.identifier, &b.identifier));
    let mut days: Vec<Day> = cycle
        .map(|c| weekdays(c, zone))
        .unwrap_or_default()
        .into_iter()
        .map(|date| Day {
            date,
            issues: Vec::new(),
            hours: 0,
        })
        .collect();
    let mut plan = Plan {
        days: Vec::new(),
        unscheduled: Vec::new(),
        parents: Vec::new(),
        total_hours: 0,
        done_hours: 0,
    };
    for issue in sorted {
        if issue.child_count > 0 || named.contains(&issue.identifier.as_str()) {
            plan.parents.push(issue.clone());
            continue;
        }
        let hours = if issue.state_type == StateKind::Canceled {
            0
        } else {
            issue_hours(issue)
        };
        plan.total_hours += hours;
        if is_done(issue) {
            plan.done_hours += hours;
        }
        let day = placement(issue, zone).and_then(|d| days.iter_mut().find(|x| x.date == d));
        match day {
            Some(day) => {
                day.hours += hours;
                day.issues.push(issue.clone());
            }
            None => plan.unscheduled.push(issue.clone()),
        }
    }
    plan.days = days;
    plan
}

fn pick_state<'a>(
    states: &'a [WorkflowState],
    kind: StateKind,
    name: &str,
) -> Option<&'a WorkflowState> {
    let of_kind = || states.iter().filter(|s| s.kind == kind);
    let plain = || {
        of_kind()
            .filter(|s| kind != StateKind::Started || !s.name.to_lowercase().contains("review"))
    };
    of_kind()
        .find(|s| s.name.to_lowercase() == name)
        .or_else(|| plain().min_by(|a, b| a.position.total_cmp(&b.position)))
}

pub fn done_state(states: &[WorkflowState]) -> Option<&WorkflowState> {
    pick_state(states, StateKind::Completed, "done")
}

pub fn started_state(states: &[WorkflowState]) -> Option<&WorkflowState> {
    pick_state(states, StateKind::Started, "in progress")
}

#[cfg(test)]
mod tests;
