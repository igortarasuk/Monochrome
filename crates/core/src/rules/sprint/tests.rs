use super::*;
use time::macros::{date, datetime, offset};

fn kyiv() -> LocalZone {
    LocalZone::fixed(offset!(+3))
}

fn utc() -> LocalZone {
    LocalZone::utc()
}

fn issue(identifier: &str, kind: StateKind) -> SprintIssue {
    SprintIssue {
        id: format!("id-{identifier}"),
        identifier: identifier.into(),
        title: format!("Title of {identifier}"),
        url: String::new(),
        state_name: "Todo".into(),
        state_type: kind,
        estimate: Some(2),
        due: None,
        completed_at: None,
        updated_at: datetime!(2026-10-16 09:00 UTC),
        last_comment_at: None,
        parent_identifier: None,
        child_count: 0,
        has_description: Some(true),
        label_ids: vec![],
        description: None,
        project: None,
    }
}

fn cycle(starts_at: OffsetDateTime, ends_at: OffsetDateTime) -> Cycle {
    Cycle {
        id: "c1".into(),
        number: 76,
        name: "Week 42".into(),
        starts_at,
        ends_at,
    }
}

fn week_42() -> Cycle {
    cycle(
        datetime!(2026-10-11 21:00 UTC),
        datetime!(2026-10-18 21:00 UTC),
    )
}

fn state(id: &str, name: &str, kind: StateKind, position: f64) -> WorkflowState {
    WorkflowState {
        id: id.into(),
        name: name.into(),
        kind,
        position,
    }
}

#[test]
fn dates_and_instants_parse_and_format() {
    assert_eq!(parse_date("2026-10-16"), Some(date!(2026 - 10 - 16)));
    for bad in ["", "2026-13-01", "16.10.2026", "2026-10-16T00:00:00Z"] {
        assert_eq!(parse_date(bad), None, "{bad}");
    }
    assert_eq!(format_date(date!(2026 - 01 - 05)), "2026-01-05");
    assert_eq!(
        parse_instant("2026-10-16T08:48:03.800Z"),
        Some(datetime!(2026-10-16 08:48:03.8 UTC))
    );
    assert_eq!(parse_instant("yesterday"), None);
}

#[test]
fn weekdays_are_local_monday_to_friday() {
    let got = weekdays(&week_42(), &kyiv());
    assert_eq!(
        got,
        [
            date!(2026 - 10 - 12),
            date!(2026 - 10 - 13),
            date!(2026 - 10 - 14),
            date!(2026 - 10 - 15),
            date!(2026 - 10 - 16),
        ]
    );
}

#[test]
fn the_offset_decides_which_day_the_cycle_starts_on() {
    let c = cycle(
        datetime!(2026-10-16 22:00 UTC),
        datetime!(2026-10-23 22:00 UTC),
    );
    let local = weekdays(&c, &kyiv());
    let utc = weekdays(&c, &utc());
    assert_eq!(local.first(), Some(&date!(2026 - 10 - 19)));
    assert_eq!(local.last(), Some(&date!(2026 - 10 - 23)));
    assert_eq!(utc.first(), Some(&date!(2026 - 10 - 16)));
    assert_eq!(utc.last(), Some(&date!(2026 - 10 - 23)));
}

#[test]
fn the_end_is_exclusive() {
    let at_midnight = cycle(
        datetime!(2026-10-11 21:00 UTC),
        datetime!(2026-10-25 21:00 UTC),
    );
    assert_eq!(weekdays(&at_midnight, &kyiv()).len(), 10);
    let past_midnight = cycle(
        datetime!(2026-10-11 21:00 UTC),
        datetime!(2026-10-25 21:00:00.001 UTC),
    );
    assert_eq!(weekdays(&past_midnight, &kyiv()).len(), 11);
    let one_week = cycle(
        datetime!(2026-10-11 21:00 UTC),
        datetime!(2026-10-18 21:00:00.001 UTC),
    );
    assert_eq!(weekdays(&one_week, &kyiv()).len(), 6);
}

#[test]
fn an_empty_or_reversed_cycle_has_no_days() {
    let t = datetime!(2026-10-12 09:00 UTC);
    assert!(weekdays(&cycle(t, t), &utc()).is_empty());
    assert!(weekdays(&cycle(t, datetime!(2026-10-01 09:00 UTC)), &utc()).is_empty());
}

#[test]
fn a_weekend_cycle_has_no_weekdays() {
    let c = cycle(
        datetime!(2026-10-17 00:00 UTC),
        datetime!(2026-10-19 00:00 UTC),
    );
    assert!(weekdays(&c, &utc()).is_empty());
}

#[test]
fn weekdays_stop_at_thirty_one() {
    let c = cycle(
        datetime!(2026-10-12 00:00 UTC),
        datetime!(2027-12-31 00:00 UTC),
    );
    let got = weekdays(&c, &utc());
    assert_eq!(got.len(), 31);
    assert_eq!(got[0], date!(2026 - 10 - 12));
}

#[test]
fn hours_are_the_estimate_or_nothing() {
    let mut i = issue("ENG-1", StateKind::Started);
    assert_eq!(issue_hours(&i), 2);
    i.estimate = None;
    assert_eq!(issue_hours(&i), 0);
}

#[test]
fn state_predicates_follow_the_state_type() {
    let table = [
        (StateKind::Unstarted, false, true),
        (StateKind::Started, false, true),
        (StateKind::Backlog, false, true),
        (StateKind::Triage, false, true),
        (StateKind::Completed, true, false),
        (StateKind::Canceled, false, false),
    ];
    for (kind, done, open) in table {
        let i = issue("ENG-1", kind);
        assert_eq!(is_done(&i), done, "{kind:?}");
        assert_eq!(is_open(&i), open, "{kind:?}");
    }
}

#[test]
fn only_an_open_issue_before_today_is_overdue() {
    let today = date!(2026 - 10 - 16);
    let mut i = issue("ENG-1", StateKind::Started);
    assert!(!is_overdue(&i, today));
    i.due = Some(date!(2026 - 10 - 15));
    assert!(is_overdue(&i, today));
    i.due = Some(today);
    assert!(!is_overdue(&i, today));
    i.due = Some(date!(2026 - 10 - 15));
    i.state_type = StateKind::Completed;
    assert!(!is_overdue(&i, today));
    i.state_type = StateKind::Canceled;
    assert!(!is_overdue(&i, today));
}

#[test]
fn a_done_issue_sits_on_the_local_day_it_closed() {
    let mut i = issue("ENG-1", StateKind::Completed);
    i.completed_at = Some(datetime!(2026-10-15 22:30 UTC));
    i.due = Some(date!(2026 - 10 - 14));
    assert_eq!(placement(&i, &kyiv()), Some(date!(2026 - 10 - 16)));
    assert_eq!(placement(&i, &utc()), Some(date!(2026 - 10 - 15)));
}

#[test]
fn placement_falls_back_to_the_due_date_then_nothing() {
    let mut done = issue("ENG-1", StateKind::Completed);
    done.due = Some(date!(2026 - 10 - 14));
    assert_eq!(placement(&done, &utc()), Some(date!(2026 - 10 - 14)));
    let mut open = issue("ENG-2", StateKind::Started);
    open.completed_at = Some(datetime!(2026-10-15 10:00 UTC));
    assert_eq!(placement(&open, &utc()), None);
    open.due = Some(date!(2026 - 10 - 17));
    assert_eq!(placement(&open, &utc()), Some(date!(2026 - 10 - 17)));
    done.due = None;
    assert_eq!(placement(&done, &utc()), None);
}

#[test]
fn identifiers_compare_by_number() {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let table = [
        ("ENG-9", "ENG-10", Less),
        ("ENG-10", "ENG-9", Greater),
        ("ENG-2", "ENG-2", Equal),
        ("ENG-100", "OPS-1", Less),
        ("A-B-2", "A-B-10", Less),
        ("ENG-x", "ENG-1", Less),
        ("none", "none", Equal),
    ];
    for (a, b, want) in table {
        assert_eq!(identifier_order(a, b), want, "{a} {b}");
    }
}

#[test]
fn the_plan_puts_each_leaf_on_its_day() {
    let mut a = issue("ENG-10", StateKind::Started);
    a.due = Some(date!(2026 - 10 - 13));
    let mut b = issue("ENG-9", StateKind::Unstarted);
    b.due = Some(date!(2026 - 10 - 13));
    b.estimate = Some(3);
    let mut c = issue("ENG-11", StateKind::Completed);
    c.completed_at = Some(datetime!(2026-10-15 22:30 UTC));
    c.estimate = Some(4);
    let plan = build_plan(Some(&week_42()), &[a, b, c], &kyiv());
    assert_eq!(plan.days.len(), 5);
    let tuesday = &plan.days[1];
    assert_eq!(tuesday.date, date!(2026 - 10 - 13));
    let order: Vec<&str> = tuesday.issues.iter().map(|i| &*i.identifier).collect();
    assert_eq!(order, ["ENG-9", "ENG-10"]);
    assert_eq!(tuesday.hours, 5);
    let friday = &plan.days[4];
    assert_eq!(friday.issues[0].identifier, "ENG-11");
    assert_eq!(friday.hours, 4);
    assert!(plan.unscheduled.is_empty() && plan.parents.is_empty());
    assert_eq!((plan.total_hours, plan.done_hours), (9, 4));
}

#[test]
fn leaves_off_every_day_are_unscheduled() {
    let none = issue("ENG-2", StateKind::Unstarted);
    let mut weekend = issue("ENG-1", StateKind::Unstarted);
    weekend.due = Some(date!(2026 - 10 - 17));
    let mut outside = issue("ENG-3", StateKind::Unstarted);
    outside.due = Some(date!(2026 - 11 - 02));
    let plan = build_plan(Some(&week_42()), &[none, weekend, outside], &kyiv());
    let order: Vec<&str> = plan.unscheduled.iter().map(|i| &*i.identifier).collect();
    assert_eq!(order, ["ENG-1", "ENG-2", "ENG-3"]);
    assert!(
        plan.days
            .iter()
            .all(|d| d.issues.is_empty() && d.hours == 0)
    );
    assert_eq!(plan.total_hours, 6);
}

#[test]
fn a_parent_is_listed_apart_and_never_counted() {
    let mut parent = issue("ENG-5", StateKind::Started);
    parent.child_count = 2;
    parent.estimate = Some(7);
    parent.due = Some(date!(2026 - 10 - 13));
    let mut child = issue("ENG-6", StateKind::Completed);
    child.parent_identifier = Some("ENG-5".into());
    child.due = Some(date!(2026 - 10 - 13));
    let plan = build_plan(Some(&week_42()), &[child, parent], &kyiv());
    assert_eq!(plan.parents.len(), 1);
    assert_eq!(plan.parents[0].identifier, "ENG-5");
    assert_eq!(plan.days[1].hours, 2);
    assert_eq!(plan.days[1].issues.len(), 1);
    assert_eq!((plan.total_hours, plan.done_hours), (2, 2));
}

#[test]
fn a_canceled_leaf_is_placed_but_not_counted() {
    let mut gone = issue("ENG-7", StateKind::Canceled);
    gone.estimate = Some(4);
    gone.due = Some(date!(2026 - 10 - 13));
    let kept = issue("ENG-8", StateKind::Unstarted);
    let plan = build_plan(Some(&week_42()), &[gone, kept], &kyiv());
    assert_eq!(plan.days[1].issues.len(), 1);
    assert_eq!(plan.days[1].hours, 0);
    assert_eq!((plan.total_hours, plan.done_hours), (2, 0));
    assert_eq!(plan.unscheduled.len(), 1);
}

#[test]
fn without_a_cycle_every_leaf_is_unscheduled() {
    let mut a = issue("ENG-1", StateKind::Started);
    a.due = Some(date!(2026 - 10 - 13));
    a.estimate = None;
    let plan = build_plan(None, &[a], &kyiv());
    assert!(plan.days.is_empty());
    assert_eq!(plan.unscheduled.len(), 1);
    assert_eq!(plan.total_hours, 0);
    let empty = build_plan(None, &[], &kyiv());
    assert!(empty.unscheduled.is_empty() && empty.parents.is_empty());
}

#[test]
fn the_done_state_prefers_the_name_then_the_lowest_position() {
    let states = [
        state("a", "Shipped", StateKind::Completed, 7.0),
        state("b", "Released", StateKind::Completed, 3.0),
        state("c", "Done", StateKind::Started, 1.0),
    ];
    assert_eq!(done_state(&states).map(|s| &*s.id), Some("b"));
    let named = [
        state("a", "Released", StateKind::Completed, 3.0),
        state("b", "DONE", StateKind::Completed, 9.0),
    ];
    assert_eq!(done_state(&named).map(|s| &*s.id), Some("b"));
    assert!(done_state(&[state("c", "Done", StateKind::Started, 1.0)]).is_none());
    assert!(done_state(&[]).is_none());
}

#[test]
fn the_started_state_prefers_the_name_then_the_lowest_position() {
    let states = [
        state("a", "Blocked", StateKind::Started, 1060.9),
        state("b", "In Review", StateKind::Started, 2.5),
        state("c", "Todo", StateKind::Unstarted, 1.0),
    ];
    assert_eq!(started_state(&states).map(|s| &*s.id), Some("a"));
    let only_review = [state("b", "In Review", StateKind::Started, 2.5)];
    assert!(started_state(&only_review).is_none());
    let named = [
        state("a", "Blocked", StateKind::Started, 1.0),
        state("b", "in progress", StateKind::Started, 2.0),
    ];
    assert_eq!(started_state(&named).map(|s| &*s.id), Some("b"));
    assert!(started_state(&[state("c", "Todo", StateKind::Unstarted, 1.0)]).is_none());
}

fn spec_cycle() -> Cycle {
    cycle(
        datetime!(2026-09-27 21:00 UTC),
        datetime!(2026-10-04 21:00 UTC),
    )
}

fn leaf(
    identifier: &str,
    estimate: Option<u32>,
    due: Option<Date>,
    kind: StateKind,
) -> SprintIssue {
    SprintIssue {
        estimate,
        due,
        ..issue(identifier, kind)
    }
}

#[test]
fn the_spec_weekdays_start_on_the_local_monday() {
    let days: Vec<String> = weekdays(&spec_cycle(), &kyiv())
        .into_iter()
        .map(format_date)
        .collect();
    assert_eq!(
        days,
        [
            "2026-09-28",
            "2026-09-29",
            "2026-09-30",
            "2026-10-01",
            "2026-10-02"
        ]
    );
}

#[test]
fn the_spec_plan_splits_parents_and_sums_leaves() {
    let mut parent = leaf(
        "ENG-10",
        Some(1),
        Some(date!(2026 - 10 - 09)),
        StateKind::Unstarted,
    );
    parent.child_count = 3;
    let issues = [
        parent,
        leaf(
            "ENG-2",
            Some(4),
            Some(date!(2026 - 09 - 29)),
            StateKind::Unstarted,
        ),
        leaf(
            "ENG-3",
            Some(5),
            Some(date!(2026 - 09 - 29)),
            StateKind::Unstarted,
        ),
        leaf(
            "ENG-4",
            Some(2),
            Some(date!(2026 - 09 - 28)),
            StateKind::Completed,
        ),
        leaf("ENG-5", None, None, StateKind::Unstarted),
    ];
    let plan = build_plan(Some(&spec_cycle()), &issues, &kyiv());
    let ids = |v: &[SprintIssue]| v.iter().map(|i| i.identifier.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&plan.parents), ["ENG-10"]);
    assert_eq!((plan.total_hours, plan.done_hours), (11, 2));
    assert_eq!(ids(&plan.days[1].issues), ["ENG-2", "ENG-3"]);
    assert_eq!(plan.days[1].hours, 9);
    assert_eq!(ids(&plan.unscheduled), ["ENG-5"]);
}

#[test]
fn the_spec_places_done_work_on_its_local_closing_day() {
    let mut late_close = leaf(
        "ENG-6",
        Some(3),
        Some(date!(2026 - 09 - 28)),
        StateKind::Completed,
    );
    late_close.completed_at = Some(datetime!(2026-09-30 20:30 UTC));
    let mut after = leaf(
        "ENG-7",
        Some(1),
        Some(date!(2026 - 10 - 02)),
        StateKind::Completed,
    );
    after.completed_at = Some(datetime!(2026-10-05 07:00 UTC));
    let plan = build_plan(Some(&spec_cycle()), &[late_close.clone(), after], &kyiv());
    assert!(plan.days[0].issues.is_empty());
    assert_eq!(plan.days[2].issues[0].identifier, "ENG-6");
    assert_eq!(plan.days[2].hours, 3);
    assert_eq!(plan.unscheduled[0].identifier, "ENG-7");
    late_close.state_type = StateKind::Started;
    assert_eq!(placement(&late_close, &kyiv()), Some(date!(2026 - 09 - 28)));
}

#[test]
fn the_spec_state_selection_and_date_cases_hold() {
    let blocked = state("b", "Blocked", StateKind::Started, 1060.0);
    let progress = state("p", "In Progress", StateKind::Started, 2.0);
    let todo = state("t", "Todo", StateKind::Unstarted, 1.0);
    let both = [blocked.clone(), progress, todo.clone()];
    assert_eq!(started_state(&both).unwrap().name, "In Progress");
    assert_eq!(
        started_state(&[blocked, todo.clone()]).unwrap().name,
        "Blocked"
    );
    assert!(started_state(std::slice::from_ref(&todo)).is_none());
    let released = state("r", "Released", StateKind::Completed, 9.0);
    let done = state("d", "Done", StateKind::Completed, 8.0);
    assert_eq!(
        done_state(&[released.clone(), done, todo.clone()])
            .unwrap()
            .name,
        "Done"
    );
    assert_eq!(
        done_state(&[released, todo.clone()]).unwrap().name,
        "Released"
    );
    assert!(done_state(&[todo]).is_none());
    assert_eq!(
        add_days(date!(2026 - 10 - 30), 3),
        Some(date!(2026 - 11 - 02))
    );
    assert_eq!(
        add_days(date!(2026 - 10 - 09), 0),
        Some(date!(2026 - 10 - 09))
    );
    let today = date!(2026 - 09 - 29);
    let mut open = leaf(
        "ENG-1",
        None,
        Some(date!(2026 - 09 - 28)),
        StateKind::Started,
    );
    assert!(is_overdue(&open, today));
    open.due = Some(today);
    assert!(!is_overdue(&open, today));
    let closed = leaf(
        "ENG-2",
        None,
        Some(date!(2026 - 09 - 28)),
        StateKind::Completed,
    );
    assert!(!is_overdue(&closed, today));
}

#[test]
fn a_close_is_placed_with_the_offset_of_its_own_day_across_a_switch() {
    let zone = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    let mut i = issue("ENG-1", StateKind::Completed);
    i.completed_at = Some(datetime!(2026-07-15 21:30 UTC));
    assert_eq!(
        placement(&i, &zone),
        Some(date!(2026 - 07 - 16)),
        "+03:00 in summer"
    );
    i.completed_at = Some(datetime!(2026-01-15 21:30 UTC));
    assert_eq!(
        placement(&i, &zone),
        Some(date!(2026 - 01 - 15)),
        "+02:00 in winter"
    );
}
