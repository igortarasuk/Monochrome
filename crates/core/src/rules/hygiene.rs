use std::collections::HashMap;

use time::{Date, Duration, OffsetDateTime};

use super::sprint::{SprintIssue, format_date, is_open, is_overdue};

const STALE_DAYS: i64 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    NoDue,
    NoLabels,
    NoEstimate,
    NoDescription,
    Overdue,
    DueToday,
    Stale { days: i64 },
    ParentDue { until: Date },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub code: Code,
    pub label: String,
    pub hint: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Context {
    pub today: Date,
    pub now: OffsetDateTime,
    pub stale_after: Duration,
    pub latest_child_due: Option<Date>,
}

impl Context {
    pub fn new(today: Date, now: OffsetDateTime) -> Self {
        Self {
            today,
            now,
            stale_after: Duration::days(STALE_DAYS),
            latest_child_due: None,
        }
    }
}

fn problem(code: Code, label: impl Into<String>, hint: impl Into<String>) -> Problem {
    Problem {
        code,
        label: label.into(),
        hint: hint.into(),
    }
}

pub fn problems(issue: &SprintIssue, ctx: &Context) -> Vec<Problem> {
    let mut found = Vec::new();
    if issue.due.is_none() {
        found.push(problem(
            Code::NoDue,
            "no due date",
            "Set a due date; open work without one is scored as late.",
        ));
    }
    if issue.label_ids.is_empty() {
        found.push(problem(
            Code::NoLabels,
            "no label",
            "Add at least one label.",
        ));
    }
    if issue.child_count == 0 && issue.estimate.is_none() {
        found.push(problem(
            Code::NoEstimate,
            "no estimate",
            "Set the hours; 1 is the minimum.",
        ));
    }
    if issue.has_description == Some(false) {
        found.push(problem(
            Code::NoDescription,
            "no description",
            "Write what the result is; the report counts an empty description.",
        ));
    }
    if !is_open(issue) {
        return found;
    }
    if is_overdue(issue, ctx.today) {
        found.push(problem(
            Code::Overdue,
            "overdue",
            "Close it or move the due date; every open day counts.",
        ));
    } else if issue.due == Some(ctx.today) {
        found.push(problem(
            Code::DueToday,
            "due today",
            "Close it today or move the due date now; closing tomorrow is scored late.",
        ));
    }
    let newest = issue
        .last_comment_at
        .map_or(issue.updated_at, |c| c.max(issue.updated_at));
    let quiet = ctx.now - newest;
    if quiet > ctx.stale_after {
        let days = quiet.whole_days();
        found.push(problem(
            Code::Stale { days },
            format!("no update {days}d"),
            "No comment or change for a week: post a progress comment below, move it, or close it.",
        ));
    }
    if let (Some(due), Some(until)) = (issue.due, ctx.latest_child_due)
        && due < until
    {
        found.push(problem(
            Code::ParentDue { until },
            "due before subtasks",
            format!(
                "Subtasks run until {}; move the parent's due date there.",
                format_date(until)
            ),
        ));
    }
    found
}

pub fn sprint_hygiene(
    issues: &[SprintIssue],
    today: Date,
    now: OffsetDateTime,
) -> HashMap<String, Vec<Problem>> {
    let mut latest: HashMap<&str, Date> = HashMap::new();
    for child in issues.iter().filter(|i| is_open(i)) {
        if let (Some(parent), Some(due)) = (child.parent_identifier.as_deref(), child.due) {
            let slot = latest.entry(parent).or_insert(due);
            *slot = (*slot).max(due);
        }
    }
    let mut report = HashMap::new();
    for issue in issues {
        let ctx = Context {
            latest_child_due: latest.get(issue.identifier.as_str()).copied(),
            ..Context::new(today, now)
        };
        let found = problems(issue, &ctx);
        if !found.is_empty() {
            report.insert(issue.id.clone(), found);
        }
    }
    report
}

#[cfg(test)]
mod tests;
