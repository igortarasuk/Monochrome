use std::collections::{BTreeMap, HashMap};

use mono_core::rules::planning::{
    HoursItem, HoursSummary, PlanSource, Planned, planned, summarize_hours,
};
use mono_core::rules::sprint::{SprintIssue, StateKind};
use mono_core::store::planning::Entry;
use time::Date;

use super::doc::SprintDoc;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HoursDoc {
    pub(crate) plans: HashMap<String, f64>,
    pub(crate) entries: Vec<Entry>,
    pub(crate) spent_by_day: BTreeMap<Date, f64>,
    pub(crate) figures: Figures,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Figures {
    pub(crate) planned: HashMap<String, Planned>,
    pub(crate) spent: HashMap<String, f64>,
    pub(crate) days: Vec<f64>,
    pub(crate) summary: HoursSummary,
}

impl Figures {
    pub(crate) fn planned(&self, id: &str) -> Planned {
        self.planned.get(id).copied().unwrap_or(Planned {
            hours: None,
            source: PlanSource::None,
        })
    }

    pub(crate) fn spent(&self, id: &str) -> f64 {
        self.spent.get(id).copied().unwrap_or(0.0)
    }

    pub(crate) fn day(&self, ix: usize) -> f64 {
        self.days.get(ix).copied().unwrap_or(0.0)
    }
}

pub(crate) fn figures(doc: &SprintDoc, hours: Option<&HoursDoc>) -> Figures {
    let planned = doc
        .issues
        .iter()
        .map(|i| (i.id.clone(), planned_of(hours, i)))
        .collect();
    let spent = doc
        .issues
        .iter()
        .map(|i| (i.id.clone(), hours.map_or(0.0, |h| h.spent(&i.id))))
        .collect();
    let days = (0..doc.plan.days.len())
        .map(|ix| day_hours(doc, hours, ix))
        .collect();
    let summary = hours.map(|h| summary(doc, h)).unwrap_or_default();
    Figures {
        planned,
        spent,
        days,
        summary,
    }
}

impl HoursDoc {
    #[must_use]
    pub(crate) fn with_figures(mut self, doc: &SprintDoc) -> Self {
        self.figures = figures(doc, Some(&self));
        self
    }

    pub(crate) fn spent(&self, id: &str) -> f64 {
        self.entries
            .iter()
            .filter(|e| e.issue_id == id)
            .map(|e| e.hours)
            .sum()
    }

    pub(crate) fn entries_of(&self, id: &str) -> Vec<&Entry> {
        self.entries.iter().filter(|e| e.issue_id == id).collect()
    }
}

pub(crate) fn planned_of(hours: Option<&HoursDoc>, issue: &SprintIssue) -> Planned {
    let local = hours.and_then(|h| h.plans.get(&issue.id).copied());
    planned(local, issue.description.as_deref(), issue.estimate)
}

pub(crate) fn day_hours(doc: &SprintDoc, hours: Option<&HoursDoc>, ix: usize) -> f64 {
    let Some(day) = doc.plan.days.get(ix) else {
        return 0.0;
    };
    match hours {
        Some(h) => day
            .issues
            .iter()
            .filter(|i| i.state_type != StateKind::Canceled)
            .filter_map(|i| planned_of(Some(h), i).hours)
            .sum(),
        None => f64::from(day.hours),
    }
}

pub(crate) fn summary(doc: &SprintDoc, hours: &HoursDoc) -> HoursSummary {
    let items: Vec<HoursItem> = doc
        .issues
        .iter()
        .map(|i| HoursItem {
            parent: i.child_count > 0,
            day: doc.placed_day(i),
            planned: planned_of(Some(hours), i).hours,
            spent: hours.spent(&i.id),
        })
        .collect();
    summarize_hours(&items)
}
