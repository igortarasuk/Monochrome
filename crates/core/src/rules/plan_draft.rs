use std::collections::{BTreeMap, HashMap, HashSet};

use time::{Date, Duration, Weekday};

use super::sprint::{DAY_HOURS, Plan, SprintIssue, format_date};

pub const MAX_ESTIMATE: u32 = 7;

pub const CONSULTATION_HOURS: u32 = 2;

const SYNC_DESCRIPTION: &str =
    "Weekly team sync: progress, blockers and plans for the coming days.";
const CONSULTATION_DESCRIPTION: &str = "Time kept free for answering the team in chat and calls.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub parent_identifier: Option<String>,
    pub title: String,
    pub description: String,
    pub estimate: u32,
    pub due: Option<Date>,
    pub label_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parent {
    pub identifier: String,
    pub label_ids: Vec<String>,
    pub child_titles: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub errors: HashMap<String, Vec<String>>,
    pub duplicates: HashSet<String>,
    pub hours_by_day: BTreeMap<Date, u32>,
    pub total: u32,
    pub valid: bool,
}

pub fn weekdays_of(plan: &Plan) -> Vec<Date> {
    plan.days.iter().map(|d| d.date).collect()
}

pub fn hours_of(plan: &Plan) -> BTreeMap<Date, u32> {
    plan.days.iter().map(|d| (d.date, d.hours)).collect()
}

pub fn named_parents(items: &[Item]) -> Vec<&str> {
    items
        .iter()
        .filter_map(|i| i.parent_identifier.as_deref())
        .collect()
}

pub fn parents_of(plan: &Plan, issues: &[SprintIssue]) -> Vec<Parent> {
    plan.parents
        .iter()
        .map(|p| Parent {
            identifier: p.identifier.clone(),
            label_ids: p.label_ids.clone(),
            child_titles: issues
                .iter()
                .filter(|i| i.parent_identifier.as_deref() == Some(p.identifier.as_str()))
                .map(|i| i.title.clone())
                .collect(),
        })
        .collect()
}

pub fn duplicates(items: &[Item], parents: &[Parent]) -> HashSet<String> {
    let mut seen: HashSet<(Option<&str>, &str)> = HashSet::new();
    let mut found = HashSet::new();
    for item in items {
        let title = item.title.trim();
        if title.is_empty() {
            continue;
        }
        let parent = item.parent_identifier.as_deref();
        let listed = parents
            .iter()
            .filter(|p| Some(p.identifier.as_str()) == parent)
            .any(|p| p.child_titles.iter().any(|t| t.trim() == title));
        if listed || !seen.insert((parent, title)) {
            found.insert(item.key.clone());
        }
    }
    found
}

fn item_errors(item: &Item, weekdays: &[Date], parents: &[Parent]) -> Vec<String> {
    let mut errors = Vec::new();
    if item.title.trim().is_empty() {
        errors.push("title is required".to_owned());
    }
    if item.description.trim().is_empty() {
        errors.push("description is required".to_owned());
    }
    if !(1..=MAX_ESTIMATE).contains(&item.estimate) {
        errors.push(format!("estimate must be 1 to {MAX_ESTIMATE} hours"));
    }
    if !item.due.is_some_and(|d| weekdays.contains(&d)) {
        errors.push("due must be a weekday of the sprint".to_owned());
    }
    let parent = item.parent_identifier.as_deref().map(|id| {
        parents
            .iter()
            .find(|p| p.identifier == id)
            .ok_or_else(|| format!("parent {id} not found"))
    });
    if let Some(Err(missing)) = &parent {
        errors.push(missing.clone());
    }
    let inherited = matches!(&parent, Some(Ok(p)) if !p.label_ids.is_empty());
    if item.label_ids.is_empty() && !inherited {
        errors.push("at least one label is required".to_owned());
    }
    errors
}

pub fn check(
    items: &[Item],
    weekdays: &[Date],
    parents: &[Parent],
    existing_hours_by_day: &BTreeMap<Date, u32>,
) -> Check {
    let duplicates = duplicates(items, parents);
    let sent: Vec<&Item> = items
        .iter()
        .filter(|i| !duplicates.contains(&i.key))
        .collect();
    let mut errors: HashMap<String, Vec<String>> = HashMap::new();
    for item in &sent {
        let found = item_errors(item, weekdays, parents);
        if !found.is_empty() {
            errors.insert(item.key.clone(), found);
        }
    }
    let mut hours_by_day = existing_hours_by_day.clone();
    let mut total: u32 = existing_hours_by_day.values().sum();
    for item in &sent {
        total = total.saturating_add(item.estimate);
        if let Some(day) = item.due {
            let slot = hours_by_day.entry(day).or_insert(0);
            *slot = slot.saturating_add(item.estimate);
        }
    }
    for item in &sent {
        let Some(day) = item.due else { continue };
        let hours = hours_by_day[&day];
        if hours > DAY_HOURS {
            errors.entry(item.key.clone()).or_default().push(format!(
                "{} would hold {hours} h, over {DAY_HOURS} h",
                format_date(day)
            ));
        }
    }
    Check {
        valid: !sent.is_empty() && errors.is_empty(),
        errors,
        duplicates,
        hours_by_day,
        total,
    }
}

pub fn with_default_labels(items: Vec<Item>, labels: &[String]) -> Vec<Item> {
    items
        .into_iter()
        .map(|mut item| {
            if item.parent_identifier.is_none() && item.label_ids.is_empty() {
                item.label_ids = labels.to_vec();
            }
            item
        })
        .collect()
}

pub fn target_gap(total: u32, target: u32) -> i64 {
    i64::from(target) - i64::from(total)
}

fn preset(key: String, title: String, description: &str, hours: u32, day: Date) -> Item {
    Item {
        key,
        parent_identifier: None,
        title,
        description: description.to_owned(),
        estimate: hours,
        due: Some(day),
        label_ids: Vec::new(),
    }
}

pub fn sync_items(weekdays: &[Date], labels: &[String]) -> Vec<Item> {
    weekdays
        .iter()
        .filter(|d| {
            matches!(
                d.weekday(),
                Weekday::Monday | Weekday::Wednesday | Weekday::Friday
            )
        })
        .map(|d| {
            let day = format_date(*d);
            let item = preset(
                format!("sync-{day}"),
                format!("Team sync, {day}"),
                SYNC_DESCRIPTION,
                1,
                *d,
            );
            Item {
                label_ids: labels.to_vec(),
                ..item
            }
        })
        .collect()
}

pub fn consultation_item(weekdays: &[Date], hours: u32, labels: &[String]) -> Option<Item> {
    let first = |wanted: Weekday| weekdays.iter().find(|d| d.weekday() == wanted).copied();
    let day = first(Weekday::Wednesday).or_else(|| first(Weekday::Monday))?;
    let back = Duration::days(i64::from(day.weekday().number_days_from_monday()));
    let monday = format_date(day.checked_sub(back).unwrap_or(day));
    let item = preset(
        "consultation".to_owned(),
        format!("Team consultations in chat and calls, week of {monday}"),
        CONSULTATION_DESCRIPTION,
        hours,
        day,
    );
    Some(Item {
        label_ids: labels.to_vec(),
        ..item
    })
}

#[cfg(test)]
mod tests;
