use std::collections::{BTreeMap, HashMap};

use mono_agents::linear::sprint::{Label, Sprint, team_labels};
use mono_core::rules::hygiene::{Problem, sprint_hygiene};
use mono_core::rules::plan_draft::{
    Item, Parent, hours_of, named_parents, parents_of, weekdays_of,
};
use mono_core::rules::planning::{Summary, summary};
use mono_core::rules::sprint::{
    Cycle, Plan, SprintIssue, StateKind, WorkflowState, done_state, placement, started_state,
    week_plan, week_plan_named,
};
use mono_core::zone::LocalZone;
use time::{Date, OffsetDateTime, Weekday};

use super::hours::{Figures, figures};

pub(crate) const DAYS: usize = mono_core::rules::sprint::WEEK_DAYS;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SprintSettings {
    pub(crate) target: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct SprintDoc {
    pub(crate) cycle: Option<Cycle>,
    pub(crate) issues: Vec<SprintIssue>,
    pub(crate) team_id: String,
    pub(crate) team_name: String,
    pub(crate) states: Vec<WorkflowState>,
    pub(crate) labels: Vec<Label>,
    pub(crate) plan: Plan,
    pub(crate) zone: LocalZone,
    pub(crate) now: OffsetDateTime,
    pub(crate) settings: SprintSettings,
    pub(crate) problems: HashMap<String, Vec<Problem>>,
    pub(crate) figures: Figures,
    pub(crate) summaries: HashMap<String, Summary>,
    pub(crate) refresh_secs: u16,
    pub(crate) parent_tones: HashMap<String, u32>,
}

pub(crate) fn parent_tones(plan: &Plan) -> HashMap<String, u32> {
    let mut order: Vec<&str> = plan.parents.iter().map(|p| p.identifier.as_str()).collect();
    let cards = plan
        .days
        .iter()
        .flat_map(|d| d.issues.iter())
        .chain(plan.unscheduled.iter());
    for issue in cards {
        if let Some(parent) = issue.parent_identifier.as_deref()
            && !order.contains(&parent)
        {
            order.push(parent);
        }
    }
    order
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            (
                id.to_owned(),
                crate::theme::EPICS[i % crate::theme::EPICS.len()],
            )
        })
        .collect()
}

pub(crate) fn build_doc(
    sprint: Sprint,
    labels: &[Label],
    settings: SprintSettings,
    zone: &LocalZone,
    now: OffsetDateTime,
) -> SprintDoc {
    let Sprint {
        cycle,
        issues,
        team_id,
        team_name,
        mut states,
    } = sprint;
    states.sort_by(|a, b| a.position.total_cmp(&b.position));
    let today = zone.date_at(now);
    let plan = week_plan(cycle.as_ref(), &issues, zone);
    let summaries = issues
        .iter()
        .filter_map(|i| Some((i.id.clone(), summary(i.description.as_deref()?))))
        .collect();
    let tones = parent_tones(&plan);
    let mut doc = SprintDoc {
        parent_tones: tones,
        plan,
        problems: sprint_hygiene(&issues, today, now),
        labels: team_labels(labels, &team_id),
        cycle,
        issues,
        team_id,
        team_name,
        states,
        zone: zone.clone(),
        now,
        settings,
        refresh_secs: mono_core::settings::LINEAR_REFRESH_DEFAULT,
        figures: Figures::default(),
        summaries,
    };
    doc.figures = figures(&doc, None);
    doc
}

pub(crate) fn weekday_word(d: Weekday) -> &'static str {
    match d {
        Weekday::Monday => "Mon",
        Weekday::Tuesday => "Tue",
        Weekday::Wednesday => "Wed",
        Weekday::Thursday => "Thu",
        Weekday::Friday => "Fri",
        Weekday::Saturday => "Sat",
        Weekday::Sunday => "Sun",
    }
}

pub(crate) fn day_header(d: Date) -> String {
    format!("{} {}", weekday_word(d.weekday()), d.day())
}

pub(crate) fn short_date(d: Date) -> String {
    format!("{:02}.{:02}", d.day(), u8::from(d.month()))
}

impl SprintDoc {
    pub(crate) fn weekdays(&self) -> Vec<Date> {
        weekdays_of(&self.plan)
    }

    pub(crate) fn unscheduled_hours(&self) -> u32 {
        self.plan
            .unscheduled
            .iter()
            .filter(|i| i.state_type != StateKind::Canceled)
            .map(|i| i.estimate.unwrap_or(0))
            .sum()
    }

    pub(crate) fn issue(&self, id: &str) -> Option<&SprintIssue> {
        self.issues.iter().find(|i| i.id == id)
    }

    pub(crate) fn existing_hours(&self) -> BTreeMap<Date, u32> {
        hours_of(&self.plan)
    }

    pub(crate) fn week_for(&self, items: &[Item]) -> Plan {
        let named = named_parents(items);
        week_plan_named(self.cycle.as_ref(), &self.issues, &self.zone, &named)
    }

    pub(crate) fn parents_for(&self, items: &[Item]) -> Vec<Parent> {
        parents_of(&self.week_for(items), &self.issues)
    }

    pub(crate) fn new_issue_state(&self) -> Option<&WorkflowState> {
        [StateKind::Unstarted, StateKind::Backlog]
            .into_iter()
            .find_map(|kind| self.states.iter().find(|s| s.kind == kind))
    }

    pub(crate) fn started_state(&self) -> Option<&WorkflowState> {
        started_state(&self.states)
    }

    pub(crate) fn done_state(&self) -> Option<&WorkflowState> {
        done_state(&self.states)
    }

    pub(crate) fn is_past(&self) -> bool {
        self.cycle.as_ref().is_some_and(|c| c.ends_at <= self.now)
    }

    pub(crate) fn today(&self) -> Date {
        self.zone.date_at(self.now)
    }

    pub(crate) fn dates(&self) -> String {
        match (self.plan.days.first(), self.plan.days.last()) {
            (Some(a), Some(b)) => format!("{}–{}", short_date(a.date), short_date(b.date)),
            _ => String::new(),
        }
    }

    pub(crate) fn labels_of(&self, issue: &SprintIssue) -> Vec<&Label> {
        self.labels
            .iter()
            .filter(|l| issue.label_ids.contains(&l.id))
            .collect()
    }

    pub(crate) fn problems_of(&self, id: &str) -> &[Problem] {
        self.problems.get(id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn placed_day(&self, issue: &SprintIssue) -> Option<Date> {
        placement(issue, &self.zone).filter(|d| self.plan.days.iter().any(|x| x.date == *d))
    }
}
