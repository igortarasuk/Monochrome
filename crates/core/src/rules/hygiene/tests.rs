use super::*;
use crate::rules::sprint::StateKind;
use time::macros::{date, datetime};

const TODAY: Date = date!(2026 - 10 - 16);
const NOW: OffsetDateTime = datetime!(2026-10-16 12:00 UTC);

fn clean(identifier: &str) -> SprintIssue {
    SprintIssue {
        id: format!("id-{identifier}"),
        identifier: identifier.into(),
        title: "Rotate keys".into(),
        url: String::new(),
        state_name: "In Progress".into(),
        state_type: StateKind::Started,
        estimate: Some(2),
        due: Some(date!(2026 - 10 - 20)),
        completed_at: None,
        updated_at: datetime!(2026-10-15 09:00 UTC),
        last_comment_at: None,
        parent_identifier: None,
        child_count: 0,
        has_description: Some(true),
        label_ids: vec!["l1".into()],
        description: None,
        project: None,
    }
}

fn codes(issue: &SprintIssue) -> Vec<Code> {
    problems(issue, &Context::new(TODAY, NOW))
        .into_iter()
        .map(|p| p.code)
        .collect()
}

#[test]
fn a_clean_issue_has_no_problems() {
    assert!(codes(&clean("ENG-1")).is_empty());
}

#[test]
fn the_context_defaults_to_a_week_and_no_children() {
    let ctx = Context::new(TODAY, NOW);
    assert_eq!(ctx.stale_after, Duration::days(7));
    assert_eq!(ctx.latest_child_due, None);
    assert_eq!((ctx.today, ctx.now), (TODAY, NOW));
}

#[test]
fn each_missing_field_is_one_problem() {
    let mut i = clean("ENG-1");
    i.due = None;
    assert_eq!(codes(&i), [Code::NoDue]);
    let mut i = clean("ENG-1");
    i.label_ids.clear();
    assert_eq!(codes(&i), [Code::NoLabels]);
    let mut i = clean("ENG-1");
    i.estimate = None;
    assert_eq!(codes(&i), [Code::NoEstimate]);
    let mut i = clean("ENG-1");
    i.has_description = Some(false);
    assert_eq!(codes(&i), [Code::NoDescription]);
}

#[test]
fn an_unfetched_description_is_not_a_problem() {
    let mut i = clean("ENG-1");
    i.has_description = None;
    assert!(codes(&i).is_empty());
}

#[test]
fn a_parent_needs_no_estimate() {
    let mut i = clean("ENG-1");
    i.estimate = None;
    i.child_count = 3;
    assert!(codes(&i).is_empty());
}

#[test]
fn missing_fields_come_first_in_a_fixed_order() {
    let mut i = clean("ENG-1");
    i.due = None;
    i.label_ids.clear();
    i.estimate = None;
    i.has_description = Some(false);
    i.updated_at = datetime!(2026-10-01 09:00 UTC);
    assert_eq!(
        codes(&i),
        [
            Code::NoDue,
            Code::NoLabels,
            Code::NoEstimate,
            Code::NoDescription,
            Code::Stale { days: 15 },
        ]
    );
}

#[test]
fn a_closed_issue_only_reports_missing_fields() {
    for kind in [StateKind::Completed, StateKind::Canceled] {
        let mut i = clean("ENG-1");
        i.state_type = kind;
        i.due = None;
        i.updated_at = datetime!(2026-09-01 09:00 UTC);
        assert_eq!(codes(&i), [Code::NoDue], "{kind:?}");
        i.due = Some(date!(2026 - 10 - 01));
        assert!(codes(&i).is_empty(), "{kind:?}");
    }
}

#[test]
fn overdue_replaces_due_today() {
    let mut i = clean("ENG-1");
    i.due = Some(date!(2026 - 10 - 15));
    assert_eq!(codes(&i), [Code::Overdue]);
    i.due = Some(TODAY);
    assert_eq!(codes(&i), [Code::DueToday]);
    i.due = Some(date!(2026 - 10 - 17));
    assert!(codes(&i).is_empty());
}

#[test]
fn an_issue_is_stale_after_the_threshold() {
    let mut i = clean("ENG-1");
    i.updated_at = NOW - Duration::days(7);
    assert!(codes(&i).is_empty());
    i.updated_at = NOW - Duration::days(7) - Duration::seconds(1);
    assert_eq!(codes(&i), [Code::Stale { days: 7 }]);
    i.updated_at = NOW - Duration::days(30);
    let found = problems(&i, &Context::new(TODAY, NOW));
    assert_eq!(found[0].label, "no update 30d");
    assert!(!found[0].hint.is_empty());
}

#[test]
fn a_recent_comment_keeps_an_issue_fresh() {
    let mut i = clean("ENG-1");
    i.updated_at = NOW - Duration::days(20);
    i.last_comment_at = Some(NOW - Duration::days(2));
    assert!(codes(&i).is_empty());
    i.last_comment_at = Some(NOW - Duration::days(25));
    assert_eq!(codes(&i), [Code::Stale { days: 20 }]);
}

#[test]
fn the_threshold_comes_from_the_context() {
    let mut i = clean("ENG-1");
    i.updated_at = NOW - Duration::days(2);
    let ctx = Context {
        stale_after: Duration::days(1),
        ..Context::new(TODAY, NOW)
    };
    assert_eq!(problems(&i, &ctx)[0].code, Code::Stale { days: 2 });
}

#[test]
fn a_parent_due_before_its_latest_child_is_flagged() {
    let i = clean("ENG-1");
    let later = date!(2026 - 10 - 23);
    let ctx = Context {
        latest_child_due: Some(later),
        ..Context::new(TODAY, NOW)
    };
    let found = problems(&i, &ctx);
    assert_eq!(found[0].code, Code::ParentDue { until: later });
    assert_eq!(found[0].label, "due before subtasks");
    assert_eq!(
        found[0].hint,
        "Subtasks run until 2026-10-23; move the parent's due date there."
    );
    let same = Context {
        latest_child_due: i.due,
        ..Context::new(TODAY, NOW)
    };
    assert!(problems(&i, &same).is_empty());
}

#[test]
fn every_problem_has_a_label_and_a_hint() {
    let mut i = clean("ENG-1");
    i.due = Some(date!(2026 - 10 - 01));
    i.label_ids.clear();
    i.estimate = None;
    i.has_description = Some(false);
    i.updated_at = datetime!(2026-09-01 09:00 UTC);
    let ctx = Context {
        latest_child_due: Some(date!(2026 - 10 - 30)),
        ..Context::new(TODAY, NOW)
    };
    let found = problems(&i, &ctx);
    assert_eq!(found.len(), 6);
    assert!(
        found
            .iter()
            .all(|p| !p.label.is_empty() && !p.hint.is_empty())
    );
}

#[test]
fn the_sprint_report_holds_only_issues_with_problems() {
    let mut bad = clean("ENG-2");
    bad.due = None;
    let report = sprint_hygiene(&[clean("ENG-1"), bad], TODAY, NOW);
    assert_eq!(report.len(), 1);
    assert_eq!(report["id-ENG-2"][0].code, Code::NoDue);
}

#[test]
fn a_parent_is_checked_against_its_latest_open_child() {
    let mut parent = clean("ENG-1");
    parent.child_count = 3;
    parent.due = Some(date!(2026 - 10 - 20));
    let mut early = clean("ENG-2");
    early.parent_identifier = Some("ENG-1".into());
    early.due = Some(date!(2026 - 10 - 19));
    let mut late = clean("ENG-3");
    late.parent_identifier = Some("ENG-1".into());
    late.due = Some(date!(2026 - 10 - 22));
    let mut closed = clean("ENG-4");
    closed.parent_identifier = Some("ENG-1".into());
    closed.due = Some(date!(2026 - 10 - 29));
    closed.state_type = StateKind::Completed;
    let report = sprint_hygiene(&[parent, early, late, closed], TODAY, NOW);
    assert_eq!(report.len(), 1);
    assert_eq!(
        report["id-ENG-1"][0].code,
        Code::ParentDue {
            until: date!(2026 - 10 - 22)
        }
    );
}

#[test]
fn children_of_a_parent_outside_the_set_are_ignored() {
    let mut orphan = clean("ENG-2");
    orphan.parent_identifier = Some("ENG-99".into());
    orphan.due = Some(date!(2026 - 12 - 01));
    assert!(sprint_hygiene(&[orphan], TODAY, NOW).is_empty());
}

#[test]
fn a_child_without_a_due_date_sets_no_bound() {
    let mut parent = clean("ENG-1");
    parent.child_count = 1;
    let mut child = clean("ENG-2");
    child.parent_identifier = Some("ENG-1".into());
    child.due = None;
    let report = sprint_hygiene(&[parent, child], TODAY, NOW);
    assert!(!report.contains_key("id-ENG-1"));
    assert_eq!(report["id-ENG-2"][0].code, Code::NoDue);
}

fn spec_issue(identifier: &str) -> SprintIssue {
    SprintIssue {
        estimate: Some(1),
        due: Some(date!(2026 - 10 - 12)),
        state_type: StateKind::Unstarted,
        updated_at: datetime!(2026-10-09 08:00 UTC),
        ..clean(identifier)
    }
}

const SPEC_TODAY: Date = date!(2026 - 10 - 09);
const SPEC_NOW: OffsetDateTime = datetime!(2026-10-09 12:00 UTC);

fn spec_codes(issue: &SprintIssue) -> Vec<Code> {
    problems(issue, &Context::new(SPEC_TODAY, SPEC_NOW))
        .into_iter()
        .map(|p| p.code)
        .collect()
}

#[test]
fn the_spec_case_table_of_hygiene_holds() {
    assert!(spec_codes(&spec_issue("ENG-1")).is_empty());
    let mut bare = spec_issue("ENG-2");
    bare.due = None;
    bare.estimate = None;
    bare.has_description = Some(false);
    bare.label_ids.clear();
    assert_eq!(
        spec_codes(&bare),
        [
            Code::NoDue,
            Code::NoLabels,
            Code::NoEstimate,
            Code::NoDescription
        ]
    );
    let mut done = spec_issue("ENG-3");
    done.state_type = StateKind::Completed;
    done.due = Some(date!(2026 - 10 - 01));
    done.label_ids.clear();
    assert_eq!(spec_codes(&done), [Code::NoLabels]);
    let mut today = spec_issue("ENG-4");
    today.due = Some(SPEC_TODAY);
    assert_eq!(spec_codes(&today), [Code::DueToday]);
    let mut late = spec_issue("ENG-5");
    late.due = Some(date!(2026 - 10 - 08));
    assert_eq!(spec_codes(&late), [Code::Overdue]);
}

#[test]
fn the_spec_cases_of_staleness_and_parents_hold() {
    let mut idle = spec_issue("ENG-6");
    idle.updated_at = datetime!(2026-09-30 08:00 UTC);
    let found = problems(&idle, &Context::new(SPEC_TODAY, SPEC_NOW));
    assert_eq!(found[0].code, Code::Stale { days: 9 });
    assert_eq!(found[0].label, "no update 9d");
    idle.last_comment_at = Some(datetime!(2026-10-07 08:00 UTC));
    assert!(spec_codes(&idle).is_empty());
    idle.last_comment_at = None;
    idle.state_type = StateKind::Completed;
    assert!(spec_codes(&idle).is_empty());
    let mut parent = spec_issue("ENG-7");
    parent.child_count = 2;
    parent.estimate = None;
    assert!(spec_codes(&parent).is_empty());
}

#[test]
fn the_spec_parent_due_before_its_open_child_is_one_problem_issue() {
    let mut parent = spec_issue("ENG-10");
    parent.child_count = 2;
    parent.due = Some(SPEC_TODAY);
    let mut open = spec_issue("ENG-11");
    open.parent_identifier = Some("ENG-10".into());
    open.due = Some(date!(2026 - 10 - 13));
    let mut done = spec_issue("ENG-12");
    done.parent_identifier = Some("ENG-10".into());
    done.due = Some(date!(2026 - 10 - 20));
    done.state_type = StateKind::Completed;
    let report = sprint_hygiene(&[parent, open, done], SPEC_TODAY, SPEC_NOW);
    assert_eq!(report.len(), 1);
    let found = &report["id-ENG-10"];
    let codes: Vec<Code> = found.iter().map(|p| p.code).collect();
    let until = date!(2026 - 10 - 13);
    assert_eq!(codes, [Code::DueToday, Code::ParentDue { until }]);
    assert!(found[1].hint.contains("2026-10-13"));
}
