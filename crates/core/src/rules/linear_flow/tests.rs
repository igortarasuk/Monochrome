use time::macros::date;

use super::*;

const TODAY: Date = date!(2026 - 11 - 26);

#[test]
fn starting_never_pushes_an_earlier_deadline_out() {
    assert_eq!(tightened_due(Some(date!(2026 - 11 - 27)), TODAY), None);
    assert_eq!(tightened_due(Some(date!(2026 - 11 - 29)), TODAY), None);
    assert_eq!(
        tightened_due(Some(date!(2026 - 12 - 10)), TODAY),
        Some(date!(2026 - 11 - 29))
    );
    assert_eq!(tightened_due(None, TODAY), Some(date!(2026 - 11 - 29)));
}

#[test]
fn a_new_issue_gets_seven_days_or_three_when_started() {
    assert_eq!(
        due_on_create(Due::Default, false, TODAY),
        Some(date!(2026 - 12 - 03))
    );
    assert_eq!(
        due_on_create(Due::Default, true, TODAY),
        Some(date!(2026 - 11 - 29))
    );
    assert_eq!(due_on_create(Due::Clear, false, TODAY), None);
}

#[test]
fn due_accepts_a_date_days_or_none() {
    assert_eq!(
        parse_due(Some("2026-12-01"), TODAY),
        Ok(Due::On(date!(2026 - 12 - 01)))
    );
    assert_eq!(
        parse_due(Some("2d"), TODAY),
        Ok(Due::On(date!(2026 - 11 - 28)))
    );
    assert_eq!(
        parse_due(Some("5"), TODAY),
        Ok(Due::On(date!(2026 - 12 - 01)))
    );
    assert_eq!(parse_due(Some("none"), TODAY), Ok(Due::Clear));
    assert_eq!(parse_due(None, TODAY), Ok(Due::Default));
    assert!(parse_due(Some("next friday"), TODAY).is_err());
}

#[test]
fn planned_hours_win_over_a_new_estimate_unless_overridden() {
    let desc = "Build the image.\n\n*Planned: 3h, week 2026-11-23*";
    let kept = estimate_choice(Some(5), Some(desc), false);
    assert_eq!(kept.write, None);
    assert!(kept.note.unwrap().contains("planned 3h kept"));
    assert_eq!(estimate_choice(Some(5), Some(desc), true).write, Some(5));
    assert_eq!(estimate_choice(Some(3), Some(desc), false).write, Some(3));
    assert_eq!(
        estimate_choice(Some(4), Some("no plan"), false).write,
        Some(4)
    );
}

#[test]
fn a_rewritten_description_keeps_the_plan_marker() {
    let old = "Old text.\n\n*Planned: 3h, week 2026-11-23*";
    assert_eq!(
        keep_plan_marker(Some(old), "New text.\n"),
        "New text.\n\n*Planned: 3h, week 2026-11-23*"
    );
    let own = "New.\n\n_Planned: 2h, week 2026-11-23_";
    assert_eq!(keep_plan_marker(Some(old), own), own);
    assert_eq!(keep_plan_marker(Some("plain"), "New."), "New.");
}

#[test]
fn closing_ticks_every_open_checklist_item() {
    let (text, n) =
        ticked("Steps:\n- [ ] build\n  * [ ] push\n- [x] tag\n-[ ] tight\nnot - [ ] a box");
    assert_eq!(n, 3);
    assert_eq!(
        text,
        "Steps:\n- [x] build\n  * [x] push\n- [x] tag\n-[x] tight\nnot - [ ] a box"
    );
}

#[test]
fn closing_without_estimate_or_labels_warns_but_does_not_block() {
    assert_eq!(close_warnings(Some(3.0), 2), Vec::<String>::new());
    assert_eq!(close_warnings(None, 0).len(), 2);
}

#[test]
fn a_model_that_dumps_too_many_labels_sets_none() {
    let known: Vec<String> = ["zabbix", "monitoring", "update", "setup"]
        .map(String::from)
        .to_vec();
    let many: Vec<String> = ["zabbix", "monitoring", "update", "setup"]
        .map(String::from)
        .to_vec();
    assert!(kept_tags(many, &known).is_empty());
    assert_eq!(
        kept_tags(vec!["zabbix".into(), "invented".into()], &known),
        vec!["zabbix".to_owned()]
    );
}
