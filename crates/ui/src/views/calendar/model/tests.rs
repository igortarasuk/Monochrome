use std::sync::Arc;

use mono_agents::linear::sprint::{Comment, IssueDetail, Label, Sprint, Which};
use mono_core::domain::RepoId;
use mono_core::rules::plan_draft::Check;
use mono_core::rules::planning::PlanSource;
use mono_core::rules::sprint::{Cycle, SprintIssue, StateKind, WorkflowState};
use mono_core::store::planning::Entry;
use mono_core::zone::LocalZone;
use time::macros::{date, datetime};
use time::{Date, OffsetDateTime};

use super::detail::*;
use super::doc::*;
use super::draft::{Draft, Edit, first_problem, verdict};
use super::hours::*;
use super::{
    CalendarAction as A, CalendarModel, CreateRow, Editor, Effect, LANDED, LAST_LABEL, Msg,
    NO_COMMENT, NO_DONE, STALE, Step, done_off_due,
};

pub(crate) const NOW: OffsetDateTime = datetime!(2026-10-14 12:00 UTC);

pub(crate) fn issue(n: u32, kind: StateKind, due: Option<Date>, hours: Option<u32>) -> SprintIssue {
    SprintIssue {
        id: format!("id-{n}"),
        identifier: format!("ENG-{n}"),
        title: format!("Issue {n}"),
        url: format!("https://example.com/ENG-{n}"),
        state_name: match kind {
            StateKind::Completed => "Done".into(),
            StateKind::Started => "In Progress".into(),
            _ => "Todo".into(),
        },
        state_type: kind,
        estimate: hours,
        due,
        completed_at: None,
        updated_at: datetime!(2026-10-14 09:00 UTC),
        last_comment_at: None,
        parent_identifier: None,
        child_count: 0,
        has_description: Some(true),
        label_ids: vec!["l1".into()],
        description: Some("Why it matters.".into()),
        project: None,
    }
}

pub(crate) fn states() -> Vec<WorkflowState> {
    let s = |id: &str, name: &str, kind, position| WorkflowState {
        id: id.into(),
        name: name.into(),
        kind,
        position,
    };
    vec![
        s("s-done", "Done", StateKind::Completed, 3.0),
        s("s-todo", "Todo", StateKind::Unstarted, 1.0),
        s("s-prog", "In Progress", StateKind::Started, 2.0),
    ]
}

pub(crate) fn label(id: &str, name: &str, color: Option<&str>) -> Label {
    Label {
        id: id.into(),
        name: name.into(),
        color: color.map(Into::into),
        is_group: false,
        team: None,
    }
}

pub(crate) fn sample_sprint() -> Sprint {
    let mut done = issue(
        3,
        StateKind::Completed,
        Some(date!(2026 - 10 - 12)),
        Some(2),
    );
    done.completed_at = Some(datetime!(2026-10-12 10:00 UTC));
    let mut parent = issue(5, StateKind::Started, Some(date!(2026 - 10 - 15)), None);
    parent.child_count = 1;
    let mut child = issue(
        6,
        StateKind::Unstarted,
        Some(date!(2026 - 10 - 14)),
        Some(2),
    );
    child.parent_identifier = Some("ENG-5".into());
    let issues = vec![
        issue(1, StateKind::Started, Some(date!(2026 - 10 - 13)), Some(5)),
        issue(2, StateKind::Started, Some(date!(2026 - 10 - 13)), Some(4)),
        done,
        issue(4, StateKind::Unstarted, None, Some(1)),
        parent,
        child,
        issue(
            7,
            StateKind::Unstarted,
            Some(date!(2026 - 10 - 12)),
            Some(1),
        ),
    ];
    Sprint {
        cycle: Some(Cycle {
            id: "c1".into(),
            number: 76,
            name: "Cycle 7".into(),
            starts_at: datetime!(2026-10-12 00:00 UTC),
            ends_at: datetime!(2026-10-19 00:00 UTC),
        }),
        issues,
        team_id: "t1".into(),
        team_name: "acme".into(),
        states: states(),
    }
}

pub(crate) fn sample_doc() -> SprintDoc {
    let labels = vec![
        label("l2", "ops", Some("4cb782")),
        label("l1", "api", Some("#5e6ad2")),
        label("lg", "group", None),
        label("lx", "theirs", None),
    ];
    let mut labels = labels;
    labels[2].is_group = true;
    labels[3].team = Some("t2".into());
    let settings = SprintSettings { target: 40 };
    build_doc(sample_sprint(), &labels, settings, &LocalZone::utc(), NOW)
}

pub(crate) fn calendar() -> CalendarModel {
    let mut m = CalendarModel::default();
    let fx = m.update(Msg::Opened);
    assert!(matches!(
        &fx[..],
        [Effect::Fetch {
            generation: 1,
            which: Which::Active
        }]
    ));
    let fx = m.update(Msg::Loaded {
        generation: 1,
        which: Which::Active,
        result: Ok(Arc::new(sample_doc())),
    });
    assert!(matches!(&fx[..], [Effect::LoadHours { ask: 1, .. }]));
    m
}

fn notice(m: &CalendarModel) -> String {
    m.notice
        .as_ref()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

fn loaded(m: &mut CalendarModel, generation: u64, which: Which, doc: SprintDoc) {
    m.update(Msg::Loaded {
        generation,
        which,
        result: Ok(Arc::new(doc)),
    });
}

fn selected(id: &str) -> CalendarModel {
    let mut m = calendar();
    let fx = m.update(Msg::Select(id.into()));
    assert!(matches!(
        &fx[..],
        [
            Effect::FetchDetail { .. },
            Effect::Clear(Editor::Closing),
            Effect::Clear(Editor::Comment)
        ]
    ));
    m
}

fn op_of(fx: &[Effect]) -> Op {
    match fx {
        [Effect::Mutate { op, .. }] => op.clone(),
        other => panic!("{other:?}"),
    }
}

fn time_of(fx: &[Effect]) -> TimeOp {
    match fx {
        [Effect::Time { op, .. }] => op.clone(),
        other => panic!("{other:?}"),
    }
}

pub(crate) fn entry_for(issue: &str, day: Date, hours: f64) -> Entry {
    Entry {
        id: mono_core::store::planning::EntryId::from_u128(u128::from(day.day())),
        issue_id: issue.into(),
        identifier: "ENG-1".into(),
        day,
        hours,
        note: String::new(),
        created_at: 0,
    }
}

#[test]
fn the_board_has_five_days_with_their_cards_and_hours() {
    let d = sample_doc();
    assert_eq!(d.plan.days.len(), 5);
    let ids = |ix: usize| -> Vec<&str> {
        d.plan.days[ix]
            .issues
            .iter()
            .map(|i| i.identifier.as_str())
            .collect()
    };
    assert_eq!(ids(0), ["ENG-3", "ENG-7"]);
    assert_eq!(ids(1), ["ENG-1", "ENG-2"]);
    assert_eq!(d.plan.days[1].hours, 9);
    assert_eq!(d.plan.unscheduled[0].identifier, "ENG-4");
    assert_eq!(d.plan.parents[0].identifier, "ENG-5");
    assert_eq!((d.plan.total_hours, d.plan.done_hours), (15, 2));
    assert_eq!(d.unscheduled_hours(), 1);
    assert_eq!(d.dates(), "12.10–16.10");
    assert_eq!(day_header(date!(2026 - 10 - 12)), "Mon 12");
    assert_eq!(short_date(date!(2026 - 10 - 02)), "02.10");
    assert_eq!(weekday_word(time::Weekday::Sunday), "Sun");
    assert_eq!(d.today(), date!(2026 - 10 - 14));
}

#[test]
fn a_long_cycle_keeps_five_columns_and_puts_later_days_aside() {
    let mut sprint = sample_sprint();
    sprint.cycle.as_mut().unwrap().ends_at = datetime!(2026-10-26 00:00 UTC);
    sprint.issues.push(issue(
        8,
        StateKind::Unstarted,
        Some(date!(2026 - 10 - 21)),
        Some(2),
    ));
    let d = build_doc(
        sprint,
        &[],
        SprintSettings::default(),
        &LocalZone::utc(),
        NOW,
    );
    assert_eq!(d.plan.days.len(), 5);
    assert!(d.plan.unscheduled.iter().any(|i| i.identifier == "ENG-8"));
    assert_eq!(d.placed_day(d.issue("id-8").unwrap()), None);
}

#[test]
fn the_snapshot_keeps_team_labels_and_states_in_board_order() {
    let d = sample_doc();
    let names: Vec<&str> = d.labels.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["api", "ops"]);
    let order: Vec<&str> = d.states.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(order, ["s-todo", "s-prog", "s-done"]);
    assert_eq!(d.new_issue_state().unwrap().id, "s-todo");
    assert_eq!(d.started_state().unwrap().id, "s-prog");
    assert_eq!(d.done_state().unwrap().id, "s-done");
    assert_eq!(d.team_name, "acme");
    let one = d.issue("id-1").unwrap();
    assert_eq!(d.labels_of(one)[0].name, "api");
    assert!(d.issue("nope").is_none());
}

#[test]
fn hygiene_is_computed_with_the_snapshot() {
    let d = sample_doc();
    let late = d.problems_of("id-7");
    assert_eq!(late[0].label, "overdue");
    assert_eq!(d.problems_of("id-4")[0].label, "no due date");
    assert_eq!(d.problems_of("id-6")[0].label, "due today");
    assert!(d.problems_of("id-3").is_empty() && d.problems_of("id-5").is_empty());
    assert_eq!(d.problems.len(), 5, "{:?}", d.problems.keys());
}

#[test]
fn a_done_card_off_its_due_day_says_when_it_was_due() {
    let mut sprint = sample_sprint();
    let late = &mut sprint.issues[2];
    late.due = Some(date!(2026 - 10 - 09));
    late.completed_at = Some(datetime!(2026-10-13 10:00 UTC));
    let d = build_doc(
        sprint,
        &[],
        SprintSettings::default(),
        &LocalZone::utc(),
        NOW,
    );
    let i = d.issue("id-3").unwrap();
    assert_eq!(done_off_due(&d, i), Some((date!(2026 - 10 - 09), true)));
    assert_eq!(done_off_due(&d, d.issue("id-1").unwrap()), None);
}

#[test]
fn planned_hours_follow_the_local_plan_then_the_marker_then_linear() {
    let d = sample_doc();
    let mut one = d.issue("id-1").unwrap().clone();
    assert_eq!(planned_of(None, &one).source, PlanSource::Linear);
    one.description = Some("*Planned: 3h, week 2026-10-12*".into());
    assert_eq!(planned_of(None, &one).hours, Some(3.0));
    let hours = HoursDoc {
        plans: [("id-1".to_owned(), 6.5)].into(),
        ..HoursDoc::default()
    };
    let p = planned_of(Some(&hours), &one);
    assert_eq!((p.hours, p.source), (Some(6.5), PlanSource::Local));
}

#[test]
fn day_hours_take_local_plans_once_read() {
    let d = sample_doc();
    assert!((day_hours(&d, None, 1) - 9.0).abs() < 1e-9);
    let hours = HoursDoc {
        plans: [("id-1".to_owned(), 1.0)].into(),
        entries: vec![entry_for("id-1", date!(2026 - 10 - 13), 2.5)],
        ..HoursDoc::default()
    };
    assert!((day_hours(&d, Some(&hours), 1) - 5.0).abs() < 1e-9);
    assert!(day_hours(&d, Some(&hours), 9).abs() < 1e-9);
    let s = summary(&d, &hours);
    assert!((s.spent - 2.5).abs() < 1e-9);
    assert!((s.planned - 11.0).abs() < 1e-9, "{}", s.planned);
    assert!((hours.spent("id-1") - 2.5).abs() < 1e-9);
    assert_eq!(hours.entries_of("id-1").len(), 1);
    assert!(hours.entries_of("id-2").is_empty());
}

#[test]
fn selecting_a_card_opens_its_panel_and_reads_its_body() {
    let mut m = selected("id-1");
    assert_eq!(m.selected_issue().unwrap().identifier, "ENG-1");
    assert_eq!(m.drafts.log_day, "2026-10-14");
    assert!(
        m.update(Msg::Select("id-1".into())).is_empty(),
        "already open"
    );
    let body = Arc::new(DetailDoc {
        detail: IssueDetail {
            description: Some("Body".into()),
            creator: Some("A. Example".into()),
            comments: Vec::new(),
            more: false,
        },
        markdown: None,
        summary: None,
    });
    m.update(Msg::DetailLoaded {
        issue: "id-2".into(),
        result: Ok(body.clone()),
    });
    assert!(m.detail().is_none(), "another issue's body is dropped");
    m.update(Msg::DetailLoaded {
        issue: "id-1".into(),
        result: Ok(body),
    });
    assert_eq!(
        m.detail().unwrap().detail.creator.as_deref(),
        Some("A. Example")
    );
    m.update(Msg::DetailLoaded {
        issue: "id-1".into(),
        result: Err("down".into()),
    });
    assert_eq!(m.drafts.error.as_deref(), Some("comments not read: down"));
    m.update(Msg::Select("id-2".into()));
    assert!(
        m.detail().is_none() && m.drafts.error.is_none(),
        "drafts reset"
    );
}

#[test]
fn an_issue_that_left_the_cycle_closes_its_panel() {
    let mut m = selected("id-1");
    let mut sprint = sample_sprint();
    sprint.issues.remove(0);
    let doc = build_doc(
        sprint,
        &[],
        SprintSettings::default(),
        &LocalZone::utc(),
        NOW,
    );
    m.update(Msg::Action(A::Refresh));
    loaded(&mut m, 2, Which::Active, doc);
    assert!(m.selected.is_none());
    assert_eq!(notice(&m), "ENG-1 is no longer in this cycle");
}

#[test]
fn the_due_field_checks_its_date_and_skips_the_same_one() {
    let mut m = selected("id-1");
    m.update(Msg::DueEdited("23.10".into()));
    assert!(m.update(Msg::DueSubmit).is_empty());
    assert_eq!(m.drafts.error.as_deref(), Some(super::BAD_DUE));
    m.update(Msg::DueEdited("2026-10-13".into()));
    assert!(m.update(Msg::DueSubmit).is_empty(), "same date");
    assert!(m.drafts.due.is_none());
    m.update(Msg::DueEdited(" 2026-10-15 ".into()));
    let fx = m.update(Msg::DueSubmit);
    assert_eq!(
        op_of(&fx),
        Op::Due {
            due: Some(date!(2026 - 10 - 15))
        }
    );
    assert_eq!(m.busy.as_deref(), Some("id-1"));
    m.update(Msg::DueEdited(String::new()));
    assert!(m.update(Msg::DueSubmit).is_empty(), "busy");
}

#[test]
fn clearing_the_due_field_sends_no_date() {
    let mut m = selected("id-1");
    m.update(Msg::DueEdited("  ".into()));
    assert_eq!(op_of(&m.update(Msg::DueSubmit)), Op::Due { due: None });
}

#[test]
fn the_status_select_moves_or_opens_the_closing_form() {
    let mut m = selected("id-4");
    assert!(
        m.update(Msg::StatusPicked("s-todo".into())).is_empty(),
        "same"
    );
    assert!(m.update(Msg::StatusPicked("nope".into())).is_empty());
    let fx = m.update(Msg::StatusPicked("s-done".into()));
    assert!(matches!(
        &fx[..],
        [Effect::Clear(Editor::Closing), Effect::Focus(_)]
    ));
    assert_eq!(m.drafts.closing.as_deref(), Some(""));
    let fx = m.update(Msg::StatusPicked("s-prog".into()));
    assert_eq!(
        op_of(&fx),
        Op::State {
            state_id: "s-prog".into()
        }
    );
}

#[test]
fn taking_in_work_starts_and_dates_an_undated_issue() {
    let mut m = selected("id-4");
    let fx = m.update(Msg::TakeInWork);
    assert_eq!(
        op_of(&fx),
        Op::TakeInWork {
            started: "s-prog".into(),
            due: Some(date!(2026 - 10 - 17))
        }
    );
    let mut dated = selected("id-7");
    assert_eq!(
        op_of(&dated.update(Msg::TakeInWork)),
        Op::TakeInWork {
            started: "s-prog".into(),
            due: None
        }
    );
    let mut started = selected("id-1");
    assert!(started.update(Msg::TakeInWork).is_empty());
}

#[test]
fn closing_needs_a_comment_and_starts_an_unstarted_issue() {
    let mut m = selected("id-4");
    m.update(Msg::CloseOpen);
    m.update(Msg::ClosingEdited("  ".into()));
    assert!(m.update(Msg::CloseSubmit).is_empty());
    assert_eq!(m.drafts.error.as_deref(), Some(NO_COMMENT));
    m.update(Msg::ClosingEdited(" shipped ".into()));
    assert_eq!(
        op_of(&m.update(Msg::CloseSubmit)),
        Op::Close {
            started: Some("s-prog".into()),
            done: "s-done".into(),
            comment: "shipped".into(),
            from: 0
        }
    );
    let mut s = selected("id-1");
    s.update(Msg::CloseOpen);
    s.update(Msg::ClosingEdited("done".into()));
    assert!(matches!(
        op_of(&s.update(Msg::CloseSubmit)),
        Op::Close { started: None, .. }
    ));
}

#[test]
fn a_team_without_a_done_state_cannot_close() {
    let mut sprint = sample_sprint();
    sprint.states.retain(|s| s.kind != StateKind::Completed);
    let doc = build_doc(
        sprint,
        &[],
        SprintSettings::default(),
        &LocalZone::utc(),
        NOW,
    );
    let mut m = selected("id-1");
    m.update(Msg::Action(A::Refresh));
    loaded(&mut m, 2, Which::Active, doc);
    assert!(m.update(Msg::CloseOpen).is_empty());
    assert_eq!(m.drafts.error.as_deref(), Some(NO_DONE));
}

#[test]
fn labels_are_sent_as_the_whole_new_list_and_never_emptied() {
    let mut m = selected("id-1");
    assert_eq!(
        op_of(&m.update(Msg::LabelAdd("l2".into()))),
        Op::Labels {
            ids: vec!["l1".into(), "l2".into()]
        }
    );
    let mut m = selected("id-1");
    assert!(m.update(Msg::LabelAdd("l1".into())).is_empty(), "no change");
    assert!(m.update(Msg::LabelRemove("l1".into())).is_empty());
    assert_eq!(m.drafts.error.as_deref(), Some(LAST_LABEL));
}

#[test]
fn a_press_while_a_newer_read_is_out_changes_nothing() {
    let mut m = selected("id-1");
    m.update(Msg::Action(A::Refresh));
    assert!(m.update(Msg::TakeInWork).is_empty());
    assert!(m.update(Msg::LabelAdd("l2".into())).is_empty());
    assert_eq!(notice(&m), STALE);
    loaded(&mut m, 2, Which::Active, sample_doc());
    assert_eq!(m.update(Msg::LabelAdd("l2".into())).len(), 1);
}

#[test]
fn a_change_that_lands_reloads_and_says_so() {
    let mut m = selected("id-1");
    m.update(Msg::DueEdited("2026-10-15".into()));
    let op = op_of(&m.update(Msg::DueSubmit));
    let fx = m.update(Msg::Mutated {
        generation: 1,
        issue: "id-1".into(),
        op,
        result: Ok(()),
    });
    assert!(matches!(&fx[..], [Effect::Fetch { generation: 2, .. }]));
    assert_eq!(notice(&m), "ENG-1 due date set");
    assert!(m.busy.is_none() && m.drafts.due.is_none());
}

#[test]
fn a_change_for_an_older_read_is_dropped_with_a_notice() {
    let mut m = selected("id-1");
    let op = op_of(&m.update(Msg::LabelAdd("l2".into())));
    m.update(Msg::Action(A::Refresh));
    let fx = m.update(Msg::Mutated {
        generation: 1,
        issue: "id-1".into(),
        op,
        result: Ok(()),
    });
    assert_eq!(notice(&m), format!("ENG-1: {LANDED}"));
    assert!(!m.notice.as_ref().unwrap().error, "the change landed");
    assert!(matches!(&fx[..], [Effect::Fetch { generation: 3, .. }]));
}

#[test]
fn a_failed_change_keeps_the_drafts_and_says_why() {
    let mut m = selected("id-1");
    m.update(Msg::CloseOpen);
    m.update(Msg::ClosingEdited("shipped".into()));
    let op = op_of(&m.update(Msg::CloseSubmit));
    let fx = m.update(Msg::Mutated {
        generation: 1,
        issue: "id-1".into(),
        op: op.clone(),
        result: Err(Failed {
            done: 2,
            error: "refused".into(),
        }),
    });
    assert!(
        matches!(&fx[..], [Effect::Fetch { .. }]),
        "reload on failure"
    );
    assert_eq!(
        m.drafts.error.as_deref(),
        Some("refused (already done: moved to In Progress, posted the comment)")
    );
    assert_eq!(m.drafts.closing.as_deref(), Some("shipped"));
    loaded(&mut m, 2, Which::Active, sample_doc());
    let again = op_of(&m.update(Msg::CloseSubmit));
    assert!(matches!(again, Op::Close { from: 2, .. }), "{again:?}");
    m.update(Msg::Select("id-2".into()));
    m.update(Msg::Mutated {
        generation: 2,
        issue: "id-1".into(),
        op,
        result: Err(Failed::at_once("refused")),
    });
    assert_eq!(notice(&m), "ENG-1 not changed: refused");
}

#[test]
fn a_landed_close_and_comment_clear_only_what_was_sent() {
    let mut m = selected("id-1");
    m.update(Msg::CloseOpen);
    m.update(Msg::ClosingEdited("shipped".into()));
    let op = op_of(&m.update(Msg::CloseSubmit));
    let fx = m.update(Msg::Mutated {
        generation: 1,
        issue: "id-1".into(),
        op,
        result: Ok(()),
    });
    assert!(matches!(
        &fx[..],
        [
            Effect::Clear(Editor::Closing),
            Effect::FetchDetail { .. },
            Effect::Fetch { .. }
        ]
    ));
    assert!(m.drafts.closing.is_none());
    loaded(&mut m, 2, Which::Active, sample_doc());
    m.update(Msg::Reply(Some(ReplyTo {
        id: "c1".into(),
        author: "A. Example".into(),
    })));
    m.update(Msg::CommentEdited("yes".into()));
    let op = op_of(&m.update(Msg::CommentSubmit));
    assert_eq!(
        op,
        Op::Comment {
            body: "yes".into(),
            parent: Some("c1".into())
        }
    );
    m.update(Msg::CommentEdited("yes, and more".into()));
    let fx = m.update(Msg::Mutated {
        generation: 2,
        issue: "id-1".into(),
        op,
        result: Ok(()),
    });
    assert!(!fx.iter().any(|e| matches!(e, Effect::Clear(_))));
    assert_eq!(m.drafts.comment, "yes, and more", "typed since: kept");
}

#[test]
fn an_empty_comment_is_not_sent_and_a_sent_one_clears() {
    let mut m = selected("id-1");
    m.update(Msg::CommentEdited("  ".into()));
    assert!(m.update(Msg::CommentSubmit).is_empty());
    m.update(Msg::CommentEdited("progress".into()));
    let op = op_of(&m.update(Msg::CommentSubmit));
    let fx = m.update(Msg::Mutated {
        generation: 1,
        issue: "id-1".into(),
        op,
        result: Ok(()),
    });
    assert!(matches!(&fx[0], Effect::Clear(Editor::Comment)));
    assert!(m.drafts.comment.is_empty() && m.drafts.reply_to.is_none());
}

#[test]
fn the_plan_field_saves_resets_and_says_what_is_wrong() {
    let mut m = selected("id-1");
    m.update(Msg::PlanEdited("lots".into()));
    assert!(m.update(Msg::PlanSave).is_empty());
    assert!(m.drafts.time_error.is_some());
    m.update(Msg::PlanEdited("2,5".into()));
    assert_eq!(time_of(&m.update(Msg::PlanSave)), TimeOp::Plan(Some(2.5)));
    assert!(m.drafts.time_error.is_none());
    m.update(Msg::TimeWritten {
        issue: "id-1".into(),
        op: TimeOp::Plan(None),
        result: Err("later".into()),
    });
    assert_eq!(time_of(&m.update(Msg::PlanReset)), TimeOp::Plan(None));
    let fx = m.update(Msg::TimeWritten {
        issue: "id-1".into(),
        op: TimeOp::Plan(Some(2.5)),
        result: Ok(()),
    });
    assert!(m.drafts.plan.is_empty(), "the saved text goes");
    assert!(matches!(&fx[..], [Effect::LoadHours { ask: 2, .. }]));
}

#[test]
fn time_is_logged_for_the_chosen_day_with_its_note() {
    let mut m = selected("id-1");
    m.update(Msg::LogNoteEdited("  pairing  ".into()));
    assert_eq!(
        time_of(&m.update(Msg::Quick(0.5))),
        TimeOp::Log {
            day: date!(2026 - 10 - 14),
            hours: 0.5,
            note: "pairing".into()
        }
    );
    m.update(Msg::TimeWritten {
        issue: "id-1".into(),
        op: TimeOp::Plan(None),
        result: Err("later".into()),
    });
    m.update(Msg::LogHoursEdited("0".into()));
    assert!(m.update(Msg::LogSubmit).is_empty());
    assert_eq!(m.drafts.time_error.as_deref(), Some("Enter hours above 0"));
    m.update(Msg::LogHoursEdited("1,5".into()));
    m.update(Msg::LogDayEdited("someday".into()));
    assert!(m.update(Msg::LogSubmit).is_empty());
    m.update(Msg::LogDayEdited("2026-10-13".into()));
    let op = time_of(&m.update(Msg::LogSubmit));
    m.update(Msg::TimeWritten {
        issue: "id-1".into(),
        op,
        result: Ok(()),
    });
    assert!(m.drafts.log_hours.is_empty() && m.drafts.log_note.is_empty());
    let id = entry_for("id-1", date!(2026 - 10 - 13), 1.0).id;
    assert_eq!(time_of(&m.update(Msg::EntryDelete(id))), TimeOp::Delete(id));
}

#[test]
fn a_failed_time_write_says_why_where_it_was_typed() {
    let mut m = selected("id-1");
    m.update(Msg::TimeWritten {
        issue: "id-1".into(),
        op: TimeOp::Plan(None),
        result: Err("disk".into()),
    });
    assert_eq!(m.drafts.time_error.as_deref(), Some("disk"));
    m.update(Msg::TimeWritten {
        issue: "id-2".into(),
        op: TimeOp::Plan(None),
        result: Err("disk".into()),
    });
    assert_eq!(notice(&m), "time not saved: disk");
    let mut none = calendar();
    assert!(none.update(Msg::PlanReset).is_empty(), "no panel open");
}

#[test]
fn the_newest_hours_win_and_a_current_failure_is_told() {
    let mut m = calendar();
    m.update(Msg::Action(A::Refresh));
    loaded(&mut m, 2, Which::Active, sample_doc());
    let newer = HoursDoc {
        plans: [("id-1".to_owned(), 2.0)].into(),
        ..HoursDoc::default()
    };
    m.update(Msg::HoursLoaded {
        ask: 2,
        result: Ok(Arc::new(newer)),
    });
    m.update(Msg::HoursLoaded {
        ask: 1,
        result: Ok(Arc::new(HoursDoc::default())),
    });
    assert!(!m.hours.get().unwrap().plans.is_empty(), "older dropped");
    m.update(Msg::HoursLoaded {
        ask: 1,
        result: Err("old".into()),
    });
    assert!(m.notice.is_none());
    m.update(Msg::HoursLoaded {
        ask: 2,
        result: Err("locked".into()),
    });
    assert_eq!(notice(&m), "hours not read: locked");
}

#[test]
fn projects_are_sorted_and_the_choice_falls_back_in_order() {
    let mut m = calendar();
    let (a, b) = (RepoId::new(), RepoId::new());
    let list = |m: &mut CalendarModel, current| {
        m.set_projects(
            vec![
                ProjectChoice {
                    id: b,
                    name: "beta".into(),
                },
                ProjectChoice {
                    id: a,
                    name: "Alpha".into(),
                },
            ],
            current,
        );
    };
    list(&mut m, None);
    assert_eq!(m.projects[0].name, "Alpha");
    assert_eq!(m.project, Some(a));
    m.project = None;
    list(&mut m, Some(b));
    assert_eq!(m.project, Some(b), "the current project");
    list(&mut m, Some(a));
    assert_eq!(m.project, Some(b), "a choice stays");
    m.update(Msg::ProjectPicked(a));
    assert_eq!(m.project, Some(a));
    assert_eq!(m.projects[1].to_string(), "beta");
}

#[test]
fn send_to_agent_hands_off_the_issue_with_its_prompt() {
    let mut m = selected("id-1");
    assert!(m.update(Msg::SendToAgent).is_empty());
    assert_eq!(m.drafts.error.as_deref(), Some("Choose a project first"));
    let repo = RepoId::new();
    m.set_projects(
        vec![ProjectChoice {
            id: repo,
            name: "acme".into(),
        }],
        None,
    );
    let fx = m.update(Msg::SendToAgent);
    let [Effect::Handoff(h)] = &fx[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(h.repo, repo);
    assert_eq!(h.title, "ENG-1 Issue 1");
    assert!(
        h.prompt
            .starts_with("Work on this Linear issue:\n\nENG-1 Issue 1\n")
    );
    assert!(h.prompt.contains("https://example.com/ENG-1"));
    assert!(h.prompt.contains("Why it matters."));
    m.update(Msg::DetailLoaded {
        issue: "id-1".into(),
        result: Ok(Arc::new(DetailDoc {
            detail: IssueDetail {
                description: Some("Fresh body".into()),
                creator: None,
                comments: Vec::new(),
                more: false,
            },
            markdown: None,
            summary: None,
        })),
    });
    m.update(Msg::Sent(Ok(())));
    let fx = m.update(Msg::SendToAgent);
    let [Effect::Handoff(h)] = &fx[..] else {
        panic!("{fx:?}")
    };
    assert!(h.prompt.contains("Fresh body"), "the read body wins");
}

#[test]
fn links_open_only_web_addresses_and_empty_ones_do_nothing() {
    let mut m = selected("id-1");
    let fx = m.update(Msg::OpenInLinear);
    assert!(matches!(&fx[..], [Effect::OpenUrl(u)] if u == "https://example.com/ENG-1"));
    assert!(m.update(Msg::Link(String::new())).is_empty());
    assert!(m.update(Msg::Link("file:///etc".into())).is_empty());
    assert_eq!(notice(&m), "the issue has no web link");
    assert_eq!(m.update(Msg::Link("http://example.com".into())).len(), 1);
    let mut none = calendar();
    assert!(none.update(Msg::OpenInLinear).is_empty());
    none.update(Msg::UrlOpened(Err("no browser".into())));
    assert_eq!(notice(&none), "link not opened: no browser");
}

#[test]
fn escape_closes_the_innermost_thing_first() {
    let mut m = selected("id-1");
    m.update(Msg::CloseOpen);
    m.update(Msg::Reply(Some(ReplyTo {
        id: "c1".into(),
        author: "A. Example".into(),
    })));
    m.update(Msg::Copy("ENG-1".into()));
    assert!(matches!(
        &m.update(Msg::Escape)[..],
        [Effect::Clear(Editor::Closing)]
    ));
    assert!(m.drafts.closing.is_none() && m.drafts.reply_to.is_some());
    m.update(Msg::Escape);
    assert!(m.drafts.reply_to.is_none() && m.selected.is_some());
    m.update(Msg::Escape);
    assert!(m.selected.is_none() && m.notice.is_some());
    m.update(Msg::Escape);
    assert!(m.notice.is_none());
    m.update(Msg::Copy("ENG-1".into()));
    m.update(Msg::Dismiss);
    assert!(m.notice.is_none());
}

#[test]
fn deselect_closes_the_panel_whole_and_clears_both_editors() {
    let mut m = selected("id-1");
    m.update(Msg::CloseOpen);
    m.update(Msg::Reply(Some(ReplyTo {
        id: "c1".into(),
        author: "A. Example".into(),
    })));
    let fx = m.update(Msg::Deselect);
    assert!(matches!(
        &fx[..],
        [
            Effect::Clear(Editor::Closing),
            Effect::Clear(Editor::Comment)
        ]
    ));
    assert!(m.selected.is_none() && m.drafts.closing.is_none() && m.drafts.reply_to.is_none());
}

#[test]
fn the_panel_rules_decide_its_buttons() {
    let d = sample_doc();
    let started = d.issue("id-1").unwrap();
    let todo = d.issue("id-4").unwrap();
    let parent = d.issue("id-5").unwrap();
    let done = d.issue("id-3").unwrap();
    let fresh = Drafts::new(d.today());
    assert!(!can_take(&d, started) && can_take(&d, todo) && !can_take(&d, parent));
    assert!(can_close(&d, todo, &fresh) && !can_close(&d, done, &fresh));
    let open = Drafts {
        closing: Some(String::new()),
        ..fresh.clone()
    };
    assert!(!can_close(&d, todo, &open));
    assert_eq!(closing_hint(started), "Posts the comment, then marks Done.");
    assert!(closing_hint(todo).starts_with("Moves to In Progress"));
    let free: Vec<&str> = labels_to_add(&d, started)
        .iter()
        .map(|l| l.id.as_str())
        .collect();
    assert_eq!(free, ["l2"]);
    assert_eq!(due_text(&fresh, started), "2026-10-13");
    let typed = Drafts {
        due: Some("x".into()),
        ..fresh
    };
    assert_eq!(due_text(&typed, started), "x");
    assert_eq!(due_text(&Drafts::default(), todo), "");
}

#[test]
fn every_op_names_what_it_did() {
    let words: Vec<&str> = [
        Op::State {
            state_id: String::new(),
        },
        Op::Due { due: None },
        Op::Labels { ids: Vec::new() },
        Op::TakeInWork {
            started: String::new(),
            due: None,
        },
        Op::Close {
            started: None,
            done: String::new(),
            comment: String::new(),
            from: 0,
        },
        Op::Comment {
            body: String::new(),
            parent: None,
        },
    ]
    .iter()
    .map(Op::done_words)
    .collect();
    assert_eq!(
        words,
        [
            "moved",
            "due date set",
            "labels set",
            "taken in work",
            "closed",
            "commented"
        ]
    );
}

#[test]
fn a_thread_puts_replies_under_their_comment() {
    let c = |id: &str, parent: Option<&str>| Comment {
        id: id.into(),
        body: String::new(),
        created_at: NOW,
        author: "A. Example".into(),
        parent_id: parent.map(Into::into),
        url: String::new(),
    };
    let all = [
        c("a", None),
        c("b", None),
        c("r", Some("a")),
        c("o", Some("gone")),
    ];
    let order: Vec<(usize, &str)> = thread(&all)
        .into_iter()
        .map(|(d, c)| (d, c.id.as_str()))
        .collect();
    assert_eq!(order, [(0, "a"), (1, "r"), (0, "b"), (0, "o")]);
}

#[test]
fn the_week_target_falls_back_to_the_settings_default() {
    let m = CalendarModel::default();
    assert_eq!(m.target(), 40);
    assert!(m.number().is_none());
    assert!(m.live().is_none() && m.selected_issue().is_none());
    assert_eq!(A::ALL.map(A::title), ["Plan week", "Refresh cycle"]);
}

#[test]
fn create_rows_say_what_happened() {
    let row = |identifier: Option<&str>, error: Option<&str>, skipped| CreateRow {
        key: "k".into(),
        title: "Plan".into(),
        identifier: identifier.map(Into::into),
        url: None,
        skipped,
        error: error.map(Into::into),
    };
    assert_eq!(row(Some("ENG-9"), None, false).line(), "ENG-9");
    assert_eq!(row(None, None, true).line(), "Plan: already exists");
    assert_eq!(row(None, None, false).line(), "Plan: not created");
}

#[test]
fn the_verdict_types_check_hours() {
    let c: Check = verdict(&sample_doc(), &Draft::default());
    assert!(!c.valid);
    assert!(first_problem(&c, "none").is_none());
}

fn valid_draft(m: &mut CalendarModel) -> String {
    m.update(Msg::AddItem);
    let key = m.draft.items[0].key.clone();
    for edit in [
        Edit::Title("Plan".into()),
        Edit::Description("Why".into()),
        Edit::Due(date!(2026 - 10 - 14)),
    ] {
        m.update(Msg::Edit {
            key: key.clone(),
            edit,
        });
    }
    key
}

#[test]
fn draft_rows_edit_toggle_and_go() {
    let mut d = Draft::default();
    let k = d.add(Some(date!(2026 - 10 - 12)));
    assert_ne!(d.add(None), k);
    assert!(d.edit(&k, Edit::Title("T".into())));
    assert!(d.edit(&k, Edit::Hours(3)));
    assert!(d.edit(&k, Edit::Parent(" ENG-5 ".into())));
    assert!(d.edit(&k, Edit::ToggleLabel("l2".into())));
    let it = &d.items[0];
    assert_eq!((it.title.as_str(), it.estimate), ("T", 3));
    assert_eq!(it.parent_identifier.as_deref(), Some("ENG-5"));
    assert_eq!(it.label_ids, ["l2"]);
    assert!(d.edit(&k, Edit::ToggleLabel("l2".into())));
    assert!(d.edit(&k, Edit::Parent(String::new())));
    assert!(d.items[0].label_ids.is_empty() && d.items[0].parent_identifier.is_none());
    assert!(!d.edit("nope", Edit::Hours(2)));
    assert_eq!(d.effective().len(), 2);
    assert_eq!(d.effective()[0].title, "T");
    let other = d.items[1].key.clone();
    d.drop_keys(&[other]);
    assert_eq!(d.items.len(), 1);
    assert!(d.remove(&k) && !d.remove(&k));
}

#[test]
fn the_verdict_needs_a_filled_row_and_marks_the_first_problem() {
    let doc = sample_doc();
    let mut d = Draft::default();
    assert!(!verdict(&doc, &d).valid, "nothing to send");
    let k = d.add(Some(date!(2026 - 10 - 14)));
    let v: Check = verdict(&doc, &d);
    assert!(!v.valid);
    assert_eq!(first_problem(&v, &k).unwrap(), "title is required");
    d.edit(&k, Edit::Title("Plan".into()));
    d.edit(&k, Edit::Description("Why".into()));
    let v = verdict(&doc, &d);
    assert_eq!(
        first_problem(&v, &k).unwrap(),
        "at least one label is required"
    );
    d.edit(&k, Edit::ToggleLabel("l1".into()));
    let v = verdict(&doc, &d);
    assert!(v.valid, "{:?}", v.errors);
    assert_eq!(v.total, 15, "scheduled hours only");
    d.edit(&k, Edit::Hours(7));
    let v = verdict(&doc, &d);
    assert!(!v.valid, "Wed would hold 9 h");
    assert!(first_problem(&v, &k).unwrap().contains("over 8 h"));
}

#[test]
fn a_new_parent_without_subtasks_passes_and_drops_its_hours() {
    let doc = sample_doc();
    let mut d = Draft::default();
    let k = d.add(Some(date!(2026 - 10 - 12)));
    d.edit(&k, Edit::Parent("ENG-7".into()));
    d.edit(&k, Edit::Title("Plan".into()));
    d.edit(&k, Edit::Description("Why".into()));
    d.edit(&k, Edit::Hours(6));
    let v = verdict(&doc, &d);
    assert!(v.valid, "{:?}", v.errors);
    assert_eq!(v.hours_by_day[&date!(2026 - 10 - 12)], 8);
}

#[test]
fn a_duplicate_title_is_marked_not_sent() {
    let doc = sample_doc();
    let mut d = Draft::default();
    let k = d.add(Some(date!(2026 - 10 - 14)));
    d.edit(&k, Edit::Parent("ENG-5".into()));
    d.edit(&k, Edit::Title("Issue 6".into()));
    let v = verdict(&doc, &d);
    assert!(v.duplicates.contains(&k) && !v.valid);
    assert_eq!(first_problem(&v, &k).unwrap(), "already exists, not sent");
}

#[test]
fn opening_reads_once_and_refresh_reads_again() {
    let mut m = CalendarModel::default();
    assert!(m.available(A::PlanWeek) && m.available(A::Refresh));
    assert_eq!(m.update(Msg::Opened).len(), 1);
    assert!(m.loading && !m.available(A::Refresh));
    assert!(m.update(Msg::Opened).is_empty(), "already on its way");
    loaded(&mut m, 1, Which::Active, sample_doc());
    assert!(!m.loading);
    assert!(m.update(Msg::Opened).is_empty(), "already loaded");
    let fx = m.update(Msg::Action(A::Refresh));
    assert!(matches!(
        &fx[..],
        [Effect::Fetch {
            generation: 2,
            which: Which::Active
        }]
    ));
}

#[test]
fn stepping_asks_for_the_neighbour_cycle_by_number() {
    let mut m = calendar();
    assert_eq!(m.number(), Some(76));
    let fx = m.update(Msg::Step(Step::Previous));
    assert!(matches!(
        &fx[..],
        [Effect::Fetch {
            generation: 2,
            which: Which::Number(75)
        }]
    ));
    let fx = m.update(Msg::Step(Step::Next));
    assert!(matches!(
        &fx[..],
        [Effect::Fetch {
            generation: 3,
            which: Which::Number(76)
        }]
    ));
    let fx = m.update(Msg::Step(Step::Current));
    assert!(matches!(
        &fx[..],
        [Effect::Fetch {
            generation: 4,
            which: Which::Active
        }]
    ));
}

#[test]
fn a_step_shows_the_new_cycle_and_the_next_step_starts_from_it() {
    let mut m = calendar();
    m.update(Msg::Step(Step::Previous));
    let mut earlier = sample_doc();
    earlier.cycle.as_mut().unwrap().number = 75;
    loaded(&mut m, 2, Which::Number(75), earlier);
    assert_eq!((m.number(), m.shown), (Some(75), Which::Number(75)));
    let fx = m.update(Msg::Step(Step::Previous));
    assert!(matches!(
        &fx[..],
        [Effect::Fetch {
            which: Which::Number(74),
            ..
        }]
    ));
    let fx = m.update(Msg::Action(A::Refresh));
    assert!(
        matches!(
            &fx[..],
            [Effect::Fetch {
                which: Which::Number(75),
                ..
            }]
        ),
        "refresh keeps the shown cycle"
    );
}

#[test]
fn stepping_before_the_first_cycle_or_without_one_says_so() {
    let mut m = CalendarModel::default();
    assert!(m.update(Msg::Step(Step::Next)).is_empty());
    assert_eq!(notice(&m), "no cycle to step from");
    assert_eq!(
        m.update(Msg::Step(Step::Current)).len(),
        1,
        "current needs none"
    );
    let mut first = calendar();
    let mut one = sample_doc();
    one.cycle.as_mut().unwrap().number = 1;
    first.update(Msg::Action(A::Refresh));
    loaded(&mut first, 2, Which::Active, one);
    assert!(first.update(Msg::Step(Step::Previous)).is_empty());
}

#[test]
fn a_missing_neighbour_keeps_the_shown_cycle_and_says_so() {
    let mut m = calendar();
    m.update(Msg::Step(Step::Next));
    let mut none = sample_doc();
    none.cycle = None;
    loaded(&mut m, 2, Which::Number(77), none);
    assert_eq!(m.number(), Some(76), "the old cycle stays");
    assert_eq!(m.shown, Which::Active);
    assert_eq!(notice(&m), "the team has no such cycle");
    assert!(!m.loading);
    let fx = m.update(Msg::Step(Step::Next));
    assert!(
        matches!(
            &fx[..],
            [Effect::Fetch {
                which: Which::Number(77),
                ..
            }]
        ),
        "the next step counts from the shown cycle: {fx:?}"
    );
}

#[test]
fn an_old_failure_says_nothing_and_a_current_one_does() {
    let mut m = calendar();
    m.update(Msg::Action(A::Refresh));
    m.update(Msg::Action(A::Refresh));
    m.update(Msg::Loaded {
        generation: 2,
        which: Which::Active,
        result: Err("old".into()),
    });
    assert!(m.notice.is_none());
    assert!(m.loading);
    m.update(Msg::Loaded {
        generation: 3,
        which: Which::Active,
        result: Err("down".into()),
    });
    assert_eq!(notice(&m), "cycle not read: down");
    assert!(!m.loading);
}

#[test]
fn copying_an_identifier_copies_it_and_says_so() {
    let mut m = calendar();
    let fx = m.update(Msg::Copy("ENG-1".into()));
    assert!(matches!(&fx[..], [Effect::Copy(t)] if t == "ENG-1"));
    assert_eq!(notice(&m), "copied ENG-1");
}

#[test]
fn presets_add_rows_once() {
    let mut m = calendar();
    m.update(Msg::AddSyncs);
    assert_eq!(m.draft.items.len(), 3);
    m.update(Msg::AddSyncs);
    assert_eq!(m.draft.items.len(), 3);
    assert_eq!(notice(&m), "those rows are in the draft already");
    m.update(Msg::AddConsultations);
    assert_eq!(m.draft.items.len(), 4);
    m.update(Msg::AddItem);
    assert_eq!(m.draft.items[4].due, Some(date!(2026 - 10 - 12)));
    assert!(m.check.is_some());
}

#[test]
fn plan_week_opens_the_panel_and_the_draft_survives_a_step() {
    let mut m = CalendarModel::default();
    let fx = m.update(Msg::Action(A::PlanWeek));
    assert!(m.plan_open && fx.len() == 1);
    loaded(&mut m, 1, Which::Active, sample_doc());
    m.update(Msg::AddItem);
    m.update(Msg::Step(Step::Next));
    assert_eq!(m.draft.items.len(), 1);
    m.update(Msg::TogglePlan);
    assert!(!m.plan_open);
}

#[test]
fn create_is_refused_while_the_draft_is_invalid() {
    let mut m = calendar();
    assert!(m.update(Msg::Create).is_empty(), "empty draft");
    m.update(Msg::AddItem);
    assert!(m.update(Msg::Create).is_empty());
    assert!(!m.creating);
    assert!(!m.check.as_ref().unwrap().valid);
}

#[test]
fn create_is_refused_when_the_shown_cycle_is_missing() {
    let mut m = CalendarModel::default();
    m.update(Msg::Opened);
    let mut none = sample_doc();
    none.cycle = None;
    loaded(&mut m, 1, Which::Active, none);
    assert!(m.update(Msg::Create).is_empty());
    assert_eq!(notice(&m), "the team has no such cycle");
}

#[test]
fn create_sends_the_chosen_labels_and_runs_once() {
    let mut m = calendar();
    let key = valid_draft(&mut m);
    m.update(Msg::Edit {
        key: key.clone(),
        edit: Edit::ToggleLabel("l1".into()),
    });
    m.update(Msg::Edit {
        key: key.clone(),
        edit: Edit::ToggleLabel("l2".into()),
    });
    assert!(m.check.as_ref().unwrap().valid);
    let fx = m.update(Msg::Create);
    match &fx[..] {
        [
            Effect::CreatePlan {
                items, state_id, ..
            },
        ] => {
            assert_eq!(items[0].label_ids, ["l2"], "this draft's labels only");
            assert_eq!(state_id, "s-todo");
        }
        other => panic!("{other:?}"),
    }
    assert!(m.update(Msg::Create).is_empty(), "one at a time");
    let row = |key: &str, id: Option<&str>, error: Option<&str>| CreateRow {
        key: key.into(),
        title: "Plan".into(),
        identifier: id.map(Into::into),
        url: id.map(|i| format!("https://example.com/{i}")),
        skipped: false,
        error: error.map(Into::into),
    };
    let fx = m.update(Msg::Created(Ok(vec![row(&key, Some("ENG-9"), None)])));
    assert!(matches!(&fx[..], [Effect::Fetch { .. }]));
    assert!(m.draft.items.is_empty(), "cleared");
    assert_eq!(m.results[0].line(), "ENG-9  https://example.com/ENG-9");
    assert_eq!(notice(&m), "1 created, 0 failed");
}

#[test]
fn a_failed_row_stays_in_the_draft() {
    let mut m = calendar();
    let key = valid_draft(&mut m);
    m.update(Msg::AddSyncs);
    m.update(Msg::Create);
    let done = |key: &str, id: &str| CreateRow {
        key: key.into(),
        title: "Sync".into(),
        identifier: Some(id.into()),
        url: None,
        skipped: false,
        error: None,
    };
    let rows = vec![
        CreateRow {
            key: key.clone(),
            title: "Plan".into(),
            identifier: None,
            url: None,
            skipped: false,
            error: Some("rejected".into()),
        },
        done("sync-2026-10-12", "ENG-10"),
        done("sync-2026-10-14", "ENG-11"),
        done("sync-2026-10-16", "ENG-12"),
    ];
    m.update(Msg::Created(Ok(rows)));
    assert_eq!(m.draft.items.len(), 1);
    assert_eq!(m.draft.items[0].key, key);
    assert_eq!(m.results[0].line(), "Plan: rejected");
    assert_eq!(notice(&m), "3 created, 1 failed");
    m.update(Msg::Created(Err("no key".into())));
    assert_eq!(notice(&m), "plan not created: no key");
}

#[test]
fn rows_added_or_edited_during_a_create_survive_its_result() {
    let mut m = calendar();
    let sent = valid_draft(&mut m);
    assert_eq!(m.update(Msg::Create).len(), 1);
    m.update(Msg::AddItem);
    let added = m.draft.items[1].key.clone();
    m.update(Msg::Edit {
        key: sent.clone(),
        edit: Edit::Title("Plan, retitled".into()),
    });
    let row = CreateRow {
        key: sent,
        title: "Plan".into(),
        identifier: Some("ENG-9".into()),
        url: None,
        skipped: false,
        error: None,
    };
    m.update(Msg::Created(Ok(vec![row])));
    let keys: Vec<&str> = m.draft.items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys, [added.as_str()], "only the created row left");
}

#[test]
fn a_failed_row_edited_during_the_create_keeps_its_edit() {
    let mut m = calendar();
    let key = valid_draft(&mut m);
    m.update(Msg::Create);
    m.update(Msg::Edit {
        key: key.clone(),
        edit: Edit::Title("Fixed".into()),
    });
    let row = CreateRow {
        key,
        title: "Plan".into(),
        identifier: None,
        url: None,
        skipped: false,
        error: Some("no".into()),
    };
    m.update(Msg::Created(Ok(vec![row])));
    assert_eq!(m.draft.items[0].title, "Fixed");
}

#[test]
fn the_target_box_opens_checks_saves_and_wins_over_an_older_read() {
    let mut m = calendar();
    assert_eq!(m.target(), 40);
    let fx = m.update(Msg::TargetOpen);
    assert!(matches!(&fx[..], [Effect::Focus(_)]));
    assert_eq!(m.target_box.as_deref(), Some("40"));
    m.update(Msg::TargetEdited("0".into()));
    assert!(m.update(Msg::TargetSubmit).is_empty());
    assert!(notice(&m).starts_with("week target: "), "{}", notice(&m));
    assert!(m.target_box.is_some(), "the box stays on a bad number");
    m.update(Msg::TargetEdited("32".into()));
    let fx = m.update(Msg::TargetSubmit);
    assert!(matches!(
        &fx[..],
        [Effect::SaveTarget {
            generation: 1,
            hours: 32
        }]
    ));
    m.update(Msg::TargetSaved {
        generation: 1,
        hours: 32,
        result: Ok(()),
    });
    assert_eq!((m.target(), m.target_box.clone()), (32, None));
    assert_eq!(notice(&m), "week target 32 h");
    m.update(Msg::Action(A::Refresh));
    loaded(&mut m, 2, Which::Active, sample_doc());
    assert_eq!(m.target(), 40, "a read begun after the save brings its own");
}

#[test]
fn a_failed_target_save_keeps_the_box_and_the_old_value() {
    let mut m = calendar();
    m.update(Msg::TargetOpen);
    m.update(Msg::TargetEdited("32".into()));
    m.update(Msg::TargetSubmit);
    m.update(Msg::TargetSaved {
        generation: 1,
        hours: 32,
        result: Err("disk".into()),
    });
    assert_eq!(m.target(), 40);
    assert!(m.target_box.is_some());
    assert_eq!(notice(&m), "week target not saved: disk");
    m.update(Msg::TargetEdited("x".into()));
    m.update(Msg::Escape);
    assert!(m.target_box.is_none(), "Esc closes the box first");
    assert!(m.notice.is_some());
    m.update(Msg::Escape);
    assert!(m.notice.is_none());
}

#[test]
fn the_first_row_takes_the_first_label_and_a_new_row_the_previous_ones() {
    let mut m = calendar();
    m.update(Msg::AddItem);
    assert_eq!(
        m.draft.items[0].label_ids,
        ["l1"],
        "the first fetched label"
    );
    let key = m.draft.items[0].key.clone();
    m.update(Msg::Edit {
        key,
        edit: Edit::ToggleLabel("l2".into()),
    });
    m.update(Msg::AddItem);
    assert_eq!(
        m.draft.items[1].label_ids,
        ["l1", "l2"],
        "the previous row's"
    );
    m.update(Msg::Edit {
        key: m.draft.items[1].key.clone(),
        edit: Edit::ToggleLabel("l1".into()),
    });
    assert_eq!(m.draft.items[0].label_ids, ["l1", "l2"], "rows stay apart");
    m.update(Msg::AddItem);
    assert_eq!(m.draft.items[2].label_ids, ["l2"]);
}

#[test]
fn presets_take_the_seed_and_a_valid_plan_needs_no_picking() {
    let mut m = calendar();
    m.update(Msg::AddSyncs);
    assert!(m.draft.items.iter().all(|i| i.label_ids == ["l1"]));
    assert!(m.check.is_some());
    let mut none = sample_doc();
    none.labels.clear();
    m.update(Msg::Action(A::Refresh));
    loaded(&mut m, 2, Which::Active, none);
    m.update(Msg::AddItem);
    assert!(m.draft.items.last().unwrap().label_ids.len() <= 1);
}

#[test]
fn two_quick_previous_steps_go_back_two_cycles() {
    let mut m = calendar();
    let first = m.update(Msg::Step(Step::Previous));
    let second = m.update(Msg::Step(Step::Previous));
    assert!(matches!(
        &first[..],
        [Effect::Fetch {
            which: Which::Number(75),
            ..
        }]
    ));
    assert!(
        matches!(
            &second[..],
            [Effect::Fetch {
                which: Which::Number(74),
                ..
            }]
        ),
        "{second:?}"
    );
    m.update(Msg::Step(Step::Next));
    let third = m.update(Msg::Step(Step::Next));
    assert!(matches!(
        &third[..],
        [Effect::Fetch {
            which: Which::Number(76),
            ..
        }]
    ));
}

#[test]
fn a_step_after_current_waits_for_the_cycle_it_asked_for() {
    let mut m = calendar();
    m.update(Msg::Step(Step::Previous));
    let mut earlier = sample_doc();
    earlier.cycle.as_mut().unwrap().number = 75;
    loaded(&mut m, 2, Which::Number(75), earlier);
    m.update(Msg::Step(Step::Current));
    assert!(m.update(Msg::Step(Step::Next)).is_empty());
    assert_eq!(notice(&m), "no cycle to step from");
}

#[test]
fn a_past_cycle_cannot_get_a_plan() {
    let mut m = calendar();
    let key = {
        m.update(Msg::AddItem);
        m.draft.items[0].key.clone()
    };
    for edit in [Edit::Title("T".into()), Edit::Description("D".into())] {
        m.update(Msg::Edit {
            key: key.clone(),
            edit,
        });
    }
    assert!(m.check.as_ref().unwrap().valid);
    let mut past = sample_doc();
    past.now = datetime!(2026-10-30 12:00 UTC);
    assert!(past.is_past() && !sample_doc().is_past());
    m.update(Msg::Action(A::Refresh));
    loaded(&mut m, 2, Which::Active, past);
    assert!(m.update(Msg::Create).is_empty());
    assert_eq!(notice(&m), super::PAST_CYCLE);
    assert!(!m.creating);
}

#[test]
fn a_later_good_read_clears_the_notice_of_a_failed_read() {
    let mut m = CalendarModel::default();
    m.update(Msg::Opened);
    m.update(Msg::Loaded {
        generation: 1,
        which: Which::Active,
        result: Err("set the Linear API token in Settings".into()),
    });
    assert!(notice(&m).starts_with("cycle not read"));
    m.update(Msg::Action(A::Refresh));
    loaded(&mut m, 2, Which::Active, sample_doc());
    assert!(m.notice.is_none(), "{:?}", m.notice);
}

#[test]
fn a_good_read_keeps_a_notice_that_is_not_a_failed_read() {
    let mut m = calendar();
    m.update(Msg::Action(A::Refresh));
    m.update(Msg::Copy("ENG-1".into()));
    loaded(&mut m, 2, Which::Active, sample_doc());
    assert_eq!(notice(&m), "copied ENG-1");
}

#[test]
fn a_page_without_a_store_says_so_and_reads_nothing() {
    let mut m = CalendarModel::default();
    assert!(m.update(Msg::NoStore).is_empty());
    assert!(
        notice(&m).starts_with("no data directory"),
        "{}",
        notice(&m)
    );
    assert!(!notice(&m).contains("token"));
    assert!(!m.loading);
}

#[test]
fn send_to_agent_waits_for_the_app_before_another_press() {
    let mut m = selected("id-1");
    let repo = RepoId::new();
    m.set_projects(
        vec![ProjectChoice {
            id: repo,
            name: "acme".into(),
        }],
        None,
    );
    let fx = m.update(Msg::SendToAgent);
    assert!(matches!(&fx[..], [Effect::Handoff(h)] if h.project == "acme"));
    assert!(m.sending);
    assert!(m.update(Msg::SendToAgent).is_empty(), "a double press");
    m.update(Msg::Sent(Err("acme is archived".into())));
    assert!(!m.sending);
    assert_eq!(notice(&m), "acme is archived");
    assert_eq!(m.update(Msg::SendToAgent).len(), 1);
    m.update(Msg::Sent(Ok(())));
    m.update(Msg::Action(A::Refresh));
    assert!(
        m.update(Msg::SendToAgent).is_empty(),
        "acts on the latest read"
    );
    assert_eq!(notice(&m), STALE);
}

#[test]
fn a_time_write_in_flight_refuses_another() {
    let mut m = selected("id-1");
    assert_eq!(m.update(Msg::Quick(1.0)).len(), 1);
    assert!(m.time_busy);
    assert!(m.update(Msg::Quick(1.0)).is_empty(), "a double press");
    m.update(Msg::TimeWritten {
        issue: "id-1".into(),
        op: TimeOp::Plan(None),
        result: Ok(()),
    });
    assert!(!m.time_busy);
    m.update(Msg::Action(A::Refresh));
    assert!(
        m.update(Msg::Quick(1.0)).is_empty(),
        "acts on the latest read"
    );
    assert_eq!(notice(&m), STALE);
}

#[test]
fn a_failure_names_the_steps_already_done() {
    let take = Op::TakeInWork {
        started: "s".into(),
        due: None,
    };
    let f = |done| Failed {
        done,
        error: "down".into(),
    };
    assert_eq!(take.failure(&f(0)), "down");
    assert_eq!(
        take.failure(&f(9)),
        "down (already done: moved to In Progress, set the due date)"
    );
    assert!(Op::Due { due: None }.steps().is_empty());
}

#[test]
fn figures_are_worked_out_with_the_snapshot_and_the_hours() {
    let d = sample_doc();
    assert!((d.figures.day(1) - 9.0).abs() < 1e-9);
    assert_eq!(d.figures.planned("id-1").hours, Some(5.0));
    assert_eq!(d.figures.planned("nope").source, PlanSource::None);
    assert!(d.figures.spent("id-1").abs() < 1e-9);
    assert!(d.figures.day(9).abs() < 1e-9);
    assert_eq!(d.summaries["id-1"].text, "Why it matters.");
    let h = HoursDoc {
        plans: [("id-1".to_owned(), 1.0)].into(),
        entries: vec![entry_for("id-1", date!(2026 - 10 - 13), 2.5)],
        ..HoursDoc::default()
    }
    .with_figures(&d);
    assert!((h.figures.day(1) - 5.0).abs() < 1e-9);
    assert!((h.figures.spent("id-1") - 2.5).abs() < 1e-9);
    assert!((h.figures.summary.planned - 11.0).abs() < 1e-9);
    let mut m = calendar();
    assert!((m.figures().unwrap().day(1) - 9.0).abs() < 1e-9);
    m.update(Msg::HoursLoaded {
        ask: 1,
        result: Ok(Arc::new(h)),
    });
    assert!((m.figures().unwrap().day(1) - 5.0).abs() < 1e-9);
    assert!(CalendarModel::default().figures().is_none());
}

#[test]
fn a_change_of_an_issue_not_in_the_cycle_is_named_by_its_id() {
    let mut m = selected("id-1");
    m.update(Msg::CloseOpen);
    m.update(Msg::ClosingEdited("shipped".into()));
    let op = op_of(&m.update(Msg::CloseSubmit));
    m.update(Msg::Select("id-2".into()));
    m.update(Msg::Mutated {
        generation: 1,
        issue: "id-gone".into(),
        op,
        result: Err(Failed::at_once("refused")),
    });
    assert_eq!(notice(&m), "id-gone not changed: refused");
}

fn fetched(fx: &[Effect]) -> bool {
    fx.iter().any(|e| matches!(e, Effect::Fetch { .. }))
}

fn tick(m: &mut CalendarModel, secs: i64) -> Vec<Effect> {
    let seq = match m.update(Msg::Visible(true)).as_slice() {
        [Effect::Wait { seq }] => *seq,
        fx => panic!("{fx:?}"),
    };
    let _ = m.update(Msg::Tick { seq, now: NOW });
    m.update(Msg::Tick {
        seq,
        now: NOW + time::Duration::seconds(secs),
    })
}

#[test]
fn a_shown_calendar_reads_the_cycle_again_quietly_once_the_interval_passed() {
    let mut m = calendar();
    let early = tick(&mut m, 59);
    assert!(!fetched(&early), "{early:?}");
    assert!(
        matches!(early.as_slice(), [Effect::Wait { .. }]),
        "the loop goes on"
    );
    let due = tick(&mut m, 60);
    assert!(fetched(&due), "{due:?}");
    assert!(
        m.loading && !m.reading(),
        "a background read does not say Reading"
    );
}

#[test]
fn a_hidden_or_busy_calendar_or_a_zero_interval_reads_nothing() {
    let mut m = calendar();
    let seq = match m.update(Msg::Visible(true)).as_slice() {
        [Effect::Wait { seq }] => *seq,
        fx => panic!("{fx:?}"),
    };
    assert!(m.update(Msg::Visible(false)).is_empty());
    let later = NOW + time::Duration::seconds(600);
    assert!(
        m.update(Msg::Tick { seq, now: later }).is_empty(),
        "the loop stopped"
    );
    m.busy = Some("i1".into());
    assert!(!fetched(&tick(&mut m, 600)), "a change is being sent");
    m.busy = None;
    let mut off = sample_doc();
    off.refresh_secs = 0;
    let next = m.latest + 1;
    loaded(&mut m, next, Which::Active, off);
    assert!(!fetched(&tick(&mut m, 600)), "0 turns it off");
}

#[test]
fn returning_to_the_calendar_reads_a_cycle_older_than_ten_seconds() {
    let mut m = calendar();
    let seq = match m.update(Msg::Visible(true)).as_slice() {
        [Effect::Wait { seq }] => *seq,
        fx => panic!("{fx:?}"),
    };
    let now = NOW + time::Duration::seconds(10);
    let back = m.update(Msg::Tick { seq, now });
    assert!(fetched(&back), "{back:?}");
}

#[test]
fn the_chosen_checkout_goes_with_the_handoff_and_falls_back_after_a_send() {
    use mono_core::settings::Checkout;
    let mut m = selected("id-1");
    m.set_projects(
        vec![ProjectChoice {
            id: RepoId::new(),
            name: "acme".into(),
        }],
        None,
    );
    let place = |fx: Vec<Effect>| match &fx[..] {
        [Effect::Handoff(h)] => h.checkout,
        other => panic!("{other:?}"),
    };
    assert_eq!(place(m.update(Msg::SendToAgent)), Checkout::Worktree);
    m.update(Msg::Sent(Ok(())));
    m.update(Msg::PlacePicked(Checkout::Current));
    assert_eq!(place(m.update(Msg::SendToAgent)), Checkout::Current);
    m.update(Msg::Sent(Ok(())));
    assert_eq!(place(m.update(Msg::SendToAgent)), Checkout::Worktree);
}

#[test]
fn subtasks_share_their_epic_colour_and_epics_get_distinct_ones() {
    let mut sprint = sample_sprint();
    let mut other = issue(8, StateKind::Started, Some(date!(2026 - 10 - 16)), None);
    other.child_count = 1;
    let mut second = issue(
        9,
        StateKind::Unstarted,
        Some(date!(2026 - 10 - 16)),
        Some(1),
    );
    second.parent_identifier = Some("ENG-5".into());
    let mut under = issue(
        10,
        StateKind::Unstarted,
        Some(date!(2026 - 10 - 13)),
        Some(1),
    );
    under.parent_identifier = Some("ENG-8".into());
    let mut stray = issue(
        11,
        StateKind::Unstarted,
        Some(date!(2026 - 10 - 15)),
        Some(1),
    );
    stray.parent_identifier = Some("ENG-90".into());
    sprint.issues.extend([other, second, under, stray]);
    let doc = super::doc::build_doc(
        sprint,
        &[],
        super::doc::SprintSettings { target: 40 },
        &LocalZone::utc(),
        NOW,
    );
    let tones = &doc.parent_tones;
    let epics: Vec<&str> = doc
        .plan
        .parents
        .iter()
        .map(|p| p.identifier.as_str())
        .collect();
    assert_eq!(epics, ["ENG-5", "ENG-8"]);
    assert_eq!(tones["ENG-5"], crate::theme::EPICS[0]);
    assert_eq!(tones["ENG-8"], crate::theme::EPICS[1]);
    assert_eq!(
        tones["ENG-90"],
        crate::theme::EPICS[2],
        "a parent from another cycle still gets one"
    );
    let cards: Vec<&SprintIssue> = doc.plan.days.iter().flat_map(|d| d.issues.iter()).collect();
    let tone_of = |n: &str| {
        let card = cards.iter().find(|i| i.identifier == n).unwrap();
        card.parent_identifier.as_ref().map(|p| tones[p])
    };
    assert_eq!(tone_of("ENG-6"), tone_of("ENG-9"), "two subtasks of ENG-5");
    assert_ne!(tone_of("ENG-6"), tone_of("ENG-10"));
    assert_eq!(tone_of("ENG-1"), None, "no parent, no stripe");
}

fn agent_plan(cycle: u32, titles: &[&str]) -> mono_core::events::WeekPlan {
    let items = titles
        .iter()
        .enumerate()
        .map(|(i, t)| mono_core::rules::plan_draft::Item {
            key: format!("agent-{}", i + 1),
            parent_identifier: None,
            title: (*t).into(),
            description: "d".into(),
            estimate: 2,
            due: Some(date!(2026 - 10 - 13)),
            label_ids: vec!["l1".into()],
        })
        .collect();
    mono_core::events::WeekPlan {
        session: None,
        cycle,
        items,
    }
}

fn titles(m: &CalendarModel) -> Vec<String> {
    m.draft.items.iter().map(|i| i.title.clone()).collect()
}

#[test]
fn the_planners_plan_fills_an_empty_draft_and_asks_before_replacing_own_rows() {
    let mut m = calendar();
    assert!(
        m.update(Msg::Offered(agent_plan(76, &["Bake", "Ship"])))
            .is_empty()
    );
    assert!(m.plan_open);
    assert_eq!(titles(&m), ["Bake", "Ship"]);
    assert!(notice(&m).contains("2 items, 4 h"), "{}", notice(&m));
    m.update(Msg::Offered(agent_plan(76, &["Bake on Wednesday"])));
    assert_eq!(
        titles(&m),
        ["Bake on Wednesday"],
        "a resent plan replaces the planner's own rows"
    );
    m.update(Msg::AddItem);
    m.update(Msg::Offered(agent_plan(76, &["Other"])));
    assert_eq!(titles(&m).len(), 2, "own rows wait for an answer");
    assert_eq!(m.own_rows(), 1);
    m.update(Msg::OfferAnswer(false));
    assert!(m.offer.is_none());
    assert_eq!(titles(&m).len(), 2, "cancel keeps the draft");
    m.update(Msg::Offered(agent_plan(76, &["Other"])));
    m.update(Msg::OfferAnswer(true));
    assert_eq!(titles(&m), ["Other"]);
}

#[test]
fn a_plan_for_another_cycle_brings_that_cycle_up() {
    let mut m = calendar();
    let fx = m.update(Msg::Offered(agent_plan(77, &["Next week step"])));
    assert!(
        matches!(
            &fx[..],
            [Effect::Fetch {
                which: Which::Number(77),
                ..
            }]
        ),
        "{fx:?}"
    );
}

#[test]
fn today_follows_the_zone_on_both_sides_of_midnight_and_of_a_switch() {
    let kyiv = LocalZone::posix("EET-2EEST,M3.5.0/3,M10.5.0/4").unwrap();
    let today = |now| {
        build_doc(sample_sprint(), &[], SprintSettings::default(), &kyiv, now)
            .today()
            .to_string()
    };
    assert_eq!(today(datetime!(2026-01-15 21:59:59 UTC)), "2026-01-15");
    assert_eq!(today(datetime!(2026-01-15 22:00 UTC)), "2026-01-16");
    assert_eq!(today(datetime!(2026-07-15 20:59:59 UTC)), "2026-07-15");
    assert_eq!(today(datetime!(2026-07-15 21:00 UTC)), "2026-07-16");
}
