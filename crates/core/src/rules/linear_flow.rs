use time::{Date, Duration};

use super::planning::marker_hours;
use super::sprint::{format_date, parse_date};

pub const DUE_DEFAULT_DAYS: i64 = 7;
pub const DUE_STARTED_DAYS: i64 = 3;
pub const MAX_TAGS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    Default,
    Clear,
    On(Date),
}

pub fn days_from(today: Date, days: i64) -> Date {
    today.checked_add(Duration::days(days)).unwrap_or(today)
}

pub fn parse_due(spec: Option<&str>, today: Date) -> Result<Due, String> {
    let Some(text) = spec.map(str::trim) else {
        return Ok(Due::Default);
    };
    let lower = text.to_lowercase();
    if lower.is_empty() || lower == "none" || lower == "clear" {
        return Ok(Due::Clear);
    }
    if let Some(date) = parse_date(&lower) {
        return Ok(Due::On(date));
    }
    let digits = lower.strip_suffix('d').unwrap_or(&lower).trim();
    match digits.parse::<i64>() {
        Ok(n) if (0..=366).contains(&n) => Ok(Due::On(days_from(today, n))),
        _ => Err(format!(
            "due `{text}`: expected YYYY-MM-DD, a number of days or none"
        )),
    }
}

pub fn due_on_create(due: Due, started: bool, today: Date) -> Option<Date> {
    match due {
        Due::Default => {
            let days = if started {
                DUE_STARTED_DAYS
            } else {
                DUE_DEFAULT_DAYS
            };
            Some(days_from(today, days))
        }
        Due::Clear => None,
        Due::On(date) => Some(date),
    }
}

pub fn tightened_due(current: Option<Date>, today: Date) -> Option<Date> {
    let target = days_from(today, DUE_STARTED_DAYS);
    match current {
        Some(due) if due <= target => None,
        _ => Some(target),
    }
}

pub fn priority(text: &str) -> Option<u8> {
    match text.trim().to_lowercase().as_str() {
        "none" | "0" => Some(0),
        "urgent" | "1" => Some(1),
        "high" | "2" => Some(2),
        "medium" | "3" => Some(3),
        "low" | "4" => Some(4),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EstimateChoice {
    pub write: Option<u32>,
    pub note: Option<String>,
}

pub fn estimate_choice(
    requested: Option<u32>,
    description: Option<&str>,
    override_planned: bool,
) -> EstimateChoice {
    let planned = description.and_then(marker_hours);
    match (requested, planned) {
        (Some(want), Some(plan)) if want != plan && !override_planned => EstimateChoice {
            write: None,
            note: Some(format!(
                "estimate {want} ignored: planned {plan}h kept (pass override_estimate to replace)"
            )),
        },
        _ => EstimateChoice {
            write: requested,
            note: None,
        },
    }
}

fn marker_line(description: &str) -> Option<&str> {
    description
        .lines()
        .find(|line| marker_hours(line).is_some())
        .map(str::trim)
}

pub fn keep_plan_marker(old: Option<&str>, new: &str) -> String {
    match old.and_then(marker_line) {
        Some(marker) if marker_line(new).is_none() => {
            format!("{}\n\n{marker}", new.trim_end())
        }
        _ => new.to_owned(),
    }
}

pub fn plan_marker(hours: u32, monday: Date) -> String {
    format!("_Planned: {hours}h, week {}_", format_date(monday))
}

pub fn ticked(description: &str) -> (String, usize) {
    let mut count = 0;
    let lines: Vec<String> = description
        .split('\n')
        .map(|line| {
            let rest = line.trim_start();
            let indent = &line[..line.len() - rest.len()];
            let Some(bullet) = rest.chars().next().filter(|c| *c == '-' || *c == '*') else {
                return line.to_owned();
            };
            let after = rest[1..].trim_start();
            let gap = &rest[1..rest.len() - after.len()];
            match after.strip_prefix("[ ]") {
                Some(tail) => {
                    count += 1;
                    format!("{indent}{bullet}{gap}[x]{tail}")
                }
                None => line.to_owned(),
            }
        })
        .collect();
    (lines.join("\n"), count)
}

pub fn close_warnings(estimate: Option<f64>, labels: usize) -> Vec<String> {
    let mut out = Vec::new();
    if estimate.is_none() {
        out.push("closed without an estimate: hygiene counts it as incomplete".to_owned());
    }
    if labels == 0 {
        out.push("closed without labels: hygiene counts it as incomplete".to_owned());
    }
    out
}

pub fn kept_tags(tags: Vec<String>, known: &[String]) -> Vec<String> {
    if tags.len() > MAX_TAGS {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        if known.contains(&tag) && !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

pub const HYGIENE_DAYS: u32 = 30;
pub const HYGIENE_THRESHOLD: u32 = 75;
pub const HYGIENE_LISTED: usize = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closed {
    pub identifier: String,
    pub title: String,
    pub member: String,
    pub estimate: bool,
    pub labels: bool,
    pub comment: bool,
    pub workflow: bool,
}

impl Closed {
    fn missing(&self) -> Vec<&'static str> {
        [
            (self.estimate, "estimate"),
            (self.labels, "labels"),
            (self.comment, "comment"),
            (self.workflow, "workflow"),
        ]
        .into_iter()
        .filter(|(ok, _)| !ok)
        .map(|(_, name)| name)
        .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Failing {
    pub identifier: String,
    pub title: String,
    pub missing: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MemberScore {
    pub member: String,
    pub issues: usize,
    pub fully_ok: usize,
    pub percent: u32,
    pub below: bool,
    pub estimate: usize,
    pub labels: usize,
    pub comment: usize,
    pub workflow: usize,
    pub failing: Vec<Failing>,
    pub more: usize,
}

pub fn audit(closed: &[Closed], threshold: u32) -> Vec<MemberScore> {
    let mut by: std::collections::BTreeMap<&str, Vec<&Closed>> = std::collections::BTreeMap::new();
    for c in closed {
        by.entry(c.member.as_str()).or_default().push(c);
    }
    by.into_iter()
        .map(|(member, list)| {
            let n = list.len();
            let count = |f: fn(&Closed) -> bool| list.iter().filter(|c| f(c)).count();
            let fully_ok = list.iter().filter(|c| c.missing().is_empty()).count();
            let percent = u32::try_from(fully_ok * 100 / n.max(1)).unwrap_or(100);
            let failing: Vec<Failing> = list
                .iter()
                .filter(|c| !c.missing().is_empty())
                .map(|c| Failing {
                    identifier: c.identifier.clone(),
                    title: c.title.clone(),
                    missing: c.missing(),
                })
                .collect();
            let more = failing.len().saturating_sub(HYGIENE_LISTED);
            MemberScore {
                member: member.to_owned(),
                issues: n,
                fully_ok,
                percent,
                below: percent < threshold,
                estimate: count(|c| c.estimate),
                labels: count(|c| c.labels),
                comment: count(|c| c.comment),
                workflow: count(|c| c.workflow),
                failing: failing.into_iter().take(HYGIENE_LISTED).collect(),
                more,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
