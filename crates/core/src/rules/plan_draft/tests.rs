use super::*;
use std::collections::BTreeMap;
use time::macros::date;

const MON: Date = date!(2026 - 10 - 12);
const TUE: Date = date!(2026 - 10 - 13);
const WED: Date = date!(2026 - 10 - 14);
const THU: Date = date!(2026 - 10 - 15);
const FRI: Date = date!(2026 - 10 - 16);
const WEEK: [Date; 5] = [MON, TUE, WED, THU, FRI];

fn item(key: &str, due: Date) -> Item {
    Item {
        key: key.into(),
        parent_identifier: None,
        title: format!("Task {key}"),
        description: "Why and what".into(),
        estimate: 2,
        due: Some(due),
        label_ids: vec!["l1".into()],
    }
}

fn parent(identifier: &str, labels: &[&str], children: &[&str]) -> Parent {
    Parent {
        identifier: identifier.into(),
        label_ids: labels.iter().map(|s| (*s).to_owned()).collect(),
        child_titles: children.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn run(items: &[Item], parents: &[Parent]) -> Check {
    check(items, &WEEK, parents, &BTreeMap::new())
}

fn messages(check: &Check, key: &str) -> Vec<String> {
    check.errors.get(key).cloned().unwrap_or_default()
}

#[test]
fn a_good_draft_is_valid() {
    let got = run(&[item("a", MON), item("b", TUE)], &[]);
    assert!(got.valid);
    assert!(got.errors.is_empty() && got.duplicates.is_empty());
    assert_eq!(got.total, 4);
    assert_eq!(got.hours_by_day[&MON], 2);
}

#[test]
fn a_draft_of_only_duplicates_is_not_valid() {
    let mut a = item("a", MON);
    a.parent_identifier = Some("ENG-1".into());
    a.title = "Task a".into();
    let got = run(&[a], &[parent("ENG-1", &["l"], &["Task a"])]);
    assert_eq!(got.duplicates.len(), 1);
    assert!(got.errors.is_empty());
    assert!(!got.valid);
}

#[test]
fn an_empty_draft_is_not_valid() {
    let got = run(&[], &[]);
    assert!(!got.valid);
    assert_eq!(got.total, 0);
}

#[test]
fn title_and_description_are_required() {
    let mut a = item("a", MON);
    a.title = "  ".into();
    a.description = String::new();
    let got = run(&[a], &[]);
    assert_eq!(
        messages(&got, "a"),
        ["title is required", "description is required"]
    );
    assert!(!got.valid);
}

#[test]
fn the_estimate_is_one_to_seven() {
    for (hours, ok) in [(0, false), (1, true), (7, true), (8, false), (100, false)] {
        let mut a = item("a", MON);
        a.estimate = hours;
        let got = run(&[a], &[]);
        assert_eq!(got.valid, ok, "{hours}");
        if !ok {
            assert_eq!(messages(&got, "a")[0], "estimate must be 1 to 7 hours");
        }
    }
}

#[test]
fn the_due_date_must_be_a_weekday_of_the_sprint() {
    let mut none = item("a", MON);
    none.due = None;
    let weekend = item("b", date!(2026 - 10 - 17));
    let later = item("c", date!(2026 - 10 - 19));
    let got = run(&[none, weekend, later], &[]);
    for key in ["a", "b", "c"] {
        assert_eq!(
            messages(&got, key),
            ["due must be a weekday of the sprint"],
            "{key}"
        );
    }
}

#[test]
fn a_named_parent_must_exist() {
    let mut a = item("a", MON);
    a.parent_identifier = Some("ENG-9".into());
    let got = run(&[a.clone()], &[]);
    assert_eq!(messages(&got, "a"), ["parent ENG-9 not found"]);
    let got = run(&[a], &[parent("ENG-9", &[], &[])]);
    assert!(got.valid);
}

#[test]
fn labels_are_required_unless_the_parent_has_some() {
    let mut a = item("a", MON);
    a.label_ids.clear();
    let got = run(&[a.clone()], &[]);
    assert_eq!(messages(&got, "a"), ["at least one label is required"]);
    a.parent_identifier = Some("ENG-1".into());
    assert!(!run(&[a.clone()], &[parent("ENG-1", &[], &[])]).valid);
    assert!(run(&[a], &[parent("ENG-1", &["p1"], &[])]).valid);
}

#[test]
fn a_repeated_title_under_the_same_parent_is_a_duplicate() {
    let a = item("a", MON);
    let mut b = item("b", TUE);
    b.title = "  Task a ".into();
    let got = run(&[a, b], &[]);
    assert_eq!(got.duplicates, HashSet::from(["b".to_owned()]));
    assert!(got.valid);
    assert_eq!(got.total, 2);
    assert_eq!(got.hours_by_day.get(&TUE), None);
}

#[test]
fn a_title_among_the_parents_children_is_a_duplicate() {
    let mut a = item("a", MON);
    a.parent_identifier = Some("ENG-1".into());
    a.title = "Task a".into();
    let other = parent("ENG-2", &["l"], &["Task a"]);
    let own = parent("ENG-1", &["l"], &[" Task a"]);
    assert!(run(&[a.clone()], &[other]).duplicates.is_empty());
    assert!(run(&[a], &[own]).duplicates.contains("a"));
}

#[test]
fn the_same_title_under_different_parents_is_not_a_duplicate() {
    let mut a = item("a", MON);
    a.parent_identifier = Some("ENG-1".into());
    let mut b = item("b", MON);
    b.title = a.title.clone();
    let mut c = item("c", MON);
    c.title = a.title.clone();
    c.parent_identifier = Some("ENG-2".into());
    let parents = [parent("ENG-1", &["l"], &[]), parent("ENG-2", &["l"], &[])];
    assert!(duplicates(&[a, b, c], &parents).is_empty());
}

#[test]
fn empty_titles_are_not_duplicates_of_each_other() {
    let mut a = item("a", MON);
    a.title = String::new();
    let mut b = item("b", TUE);
    b.title = " ".into();
    assert!(duplicates(&[a, b], &[]).is_empty());
}

#[test]
fn a_duplicate_is_not_checked() {
    let a = item("a", MON);
    let mut b = item("b", TUE);
    b.description = String::new();
    b.title = a.title.clone();
    let got = run(&[a, b], &[]);
    assert!(got.errors.is_empty());
    assert!(got.valid);
}

#[test]
fn a_day_over_eight_hours_marks_every_item_on_it() {
    let mut a = item("a", MON);
    a.estimate = 5;
    let mut b = item("b", MON);
    b.estimate = 4;
    let c = item("c", TUE);
    let got = run(&[a, b, c], &[]);
    assert_eq!(got.hours_by_day[&MON], 9);
    let want = ["2026-10-12 would hold 9 h, over 8 h"];
    assert_eq!(messages(&got, "a"), want);
    assert_eq!(messages(&got, "b"), want);
    assert!(messages(&got, "c").is_empty());
    assert!(!got.valid);
}

#[test]
fn eight_hours_fill_a_day_exactly() {
    let mut a = item("a", MON);
    a.estimate = 7;
    let mut b = item("b", MON);
    b.estimate = 1;
    assert!(run(&[a, b], &[]).valid);
}

#[test]
fn existing_hours_count_toward_the_day() {
    let mut a = item("a", MON);
    a.estimate = 3;
    let existing = BTreeMap::from([(MON, 6), (TUE, 8)]);
    let got = check(&[a], &WEEK, &[], &existing);
    assert_eq!(got.hours_by_day[&MON], 9);
    assert_eq!(got.hours_by_day[&TUE], 8);
    assert_eq!(got.total, 17);
    assert!(!got.valid);
}

#[test]
fn defaults_go_to_parentless_unlabelled_items_only() {
    let labels = vec!["d1".to_owned(), "d2".to_owned()];
    let mut bare = item("a", MON);
    bare.label_ids.clear();
    let mut child = bare.clone();
    child.key = "b".into();
    child.parent_identifier = Some("ENG-1".into());
    let own = item("c", MON);
    let got = with_default_labels(vec![bare, child, own], &labels);
    assert_eq!(got[0].label_ids, labels);
    assert!(got[1].label_ids.is_empty());
    assert_eq!(got[2].label_ids, ["l1"]);
}

#[test]
fn the_gap_is_signed() {
    assert_eq!(target_gap(32, 40), 8);
    assert_eq!(target_gap(40, 40), 0);
    assert_eq!(target_gap(45, 40), -5);
    assert_eq!(target_gap(0, 0), 0);
}

#[test]
fn the_sync_preset_runs_on_monday_wednesday_and_friday() {
    let labels = vec!["l1".to_owned()];
    let got = sync_items(&WEEK, &labels);
    let days: Vec<Date> = got.iter().filter_map(|i| i.due).collect();
    assert_eq!(days, [MON, WED, FRI]);
    assert_eq!(got[0].title, "Team sync, 2026-10-12");
    assert_eq!(got[0].key, "sync-2026-10-12");
    assert!(got.iter().all(|i| i.estimate == 1));
    assert!(got.iter().all(|i| !i.description.is_empty()));
    assert!(got.iter().all(|i| i.label_ids == labels));
    assert!(got.iter().all(|i| i.parent_identifier.is_none()));
    assert!(run(&got, &[]).valid);
    assert!(sync_items(&[TUE, THU], &labels).is_empty());
}

#[test]
fn the_consultation_prefers_wednesday() {
    let labels = vec!["l1".to_owned()];
    let got = consultation_item(&WEEK, CONSULTATION_HOURS, &labels).unwrap();
    assert_eq!(got.due, Some(WED));
    assert_eq!(got.estimate, 2);
    assert_eq!(
        got.title,
        "Team consultations in chat and calls, week of 2026-10-12"
    );
    assert_eq!(got.label_ids, labels);
    assert!(run(&[got], &[]).valid);
}

#[test]
fn the_consultation_falls_back_to_monday_then_nothing() {
    let got = consultation_item(&[MON, TUE], 3, &[]).unwrap();
    assert_eq!(got.due, Some(MON));
    assert_eq!(got.estimate, 3);
    assert!(got.title.ends_with("week of 2026-10-12"));
    assert!(consultation_item(&[TUE, THU, FRI], 2, &[]).is_none());
    assert!(consultation_item(&[], 2, &[]).is_none());
}

#[test]
fn the_consultation_names_the_monday_of_its_own_week() {
    let next = [date!(2026 - 10 - 20), date!(2026 - 10 - 21)];
    let got = consultation_item(&next, 2, &[]).unwrap();
    assert!(got.title.ends_with("week of 2026-10-19"));
}
