use super::*;
use crate::linear::testserver::fixture;
use serde_json::Value;

fn viewer_issues() -> Vec<Issue> {
    let v: Value = serde_json::from_slice(&fixture("viewer_issues.json")).unwrap();
    serde_json::from_value(v["data"]["viewer"]["assignedIssues"]["nodes"].clone()).unwrap()
}

fn issue(identifier: &str) -> Issue {
    viewer_issues()
        .into_iter()
        .find(|i| i.identifier == identifier)
        .unwrap()
}

#[test]
fn every_state_type_maps_to_a_stage_or_leaves_the_tree() {
    use StateType::*;
    for (kind, name, want) in [
        (Triage, "Triage", Some(Stage::Todo)),
        (Backlog, "Backlog", Some(Stage::Todo)),
        (Unstarted, "Todo", Some(Stage::Todo)),
        (Unknown, "Whatever", Some(Stage::Todo)),
        (Started, "In Progress", Some(Stage::Doing)),
        (Started, "In Code REVIEW", Some(Stage::Review)),
        (Completed, "Done", Some(Stage::Merged)),
        (Canceled, "Canceled", None),
        (Duplicate, "Duplicate", None),
    ] {
        assert_eq!(stage_of(kind, name), want, "{kind:?} {name}");
    }
    assert!(is_review("Peer review") && !is_review("Approve"));
}

#[test]
fn state_types_in_the_captured_replies_parse() {
    let issues = viewer_issues();
    assert_eq!(issues.len(), 9);
    let kinds: Vec<_> = issues.iter().map(|i| i.state.kind).collect();
    assert!(kinds.contains(&StateType::Unstarted));
    assert!(kinds.contains(&StateType::Backlog));
    assert!(kinds.contains(&StateType::Started));
    assert!(kinds.contains(&StateType::Duplicate));
    let v: Value = serde_json::from_slice(&fixture("issue.json")).unwrap();
    let one: Issue = serde_json::from_value(v["data"]["issue"].clone()).unwrap();
    assert_eq!(one.identifier, "ENG-1");
    assert_eq!(one.state.kind, StateType::Started);
    let done: State =
        serde_json::from_value(v["data"]["issue"]["children"]["nodes"][0]["state"].clone())
            .unwrap();
    assert_eq!(stage_of(done.kind, &done.name), Some(Stage::Merged));
}

#[test]
fn a_new_issue_becomes_a_todo_task_with_labels_as_tags() {
    let id = TaskId::new();
    let t = merge(None, &issue("ENG-15"), id, None, &[]);
    assert_eq!(t.id, id);
    assert_eq!(t.title, "Rotate deploy keys for the widget service");
    assert_eq!(t.stage, Stage::Todo);
    assert_eq!(t.tags, ["General", "Monitoring"]);
    assert_eq!(t.purpose, "");
    assert!(t.blocked_by.is_empty());
    assert_eq!(
        t.source,
        TaskSource::Linear {
            identifier: "ENG-15".into(),
            url: "https://linear.app/acme/issue/ENG-15/task".into()
        }
    );
}

#[test]
fn a_started_issue_is_doing_and_a_parent_is_kept() {
    let parent = TaskId::new();
    let t = merge(None, &issue("ENG-18"), TaskId::new(), Some(parent), &[]);
    assert_eq!((t.stage, t.parent), (Stage::Todo, Some(parent)));
    let t = merge(None, &issue("ENG-1"), TaskId::new(), None, &[]);
    assert_eq!(t.stage, Stage::Doing);
}

#[test]
fn a_duplicate_is_tagged_stays_in_the_store_and_loses_its_parent() {
    let t = merge(
        None,
        &issue("ENG-24"),
        TaskId::new(),
        Some(TaskId::new()),
        &[],
    );
    assert_eq!(t.parent, None);
    assert_eq!(t.tags, ["Monitoring", "canceled"]);
    assert_eq!(t.stage, Stage::Todo);
    let again = merge(Some(&t), &issue("ENG-24"), t.id, None, &[]);
    assert_eq!(again, t, "the tag is not added twice");
}

#[test]
fn local_fields_survive_a_merge_and_a_higher_stage_is_kept() {
    let first = merge(None, &issue("ENG-15"), TaskId::new(), None, &[]);
    let blocker = TaskId::new();
    let local = Task {
        purpose: "mine".into(),
        blocked_by: vec![blocker],
        stage: Stage::Review,
        title: "old".into(),
        ..first.clone()
    };
    let t = merge(Some(&local), &issue("ENG-15"), local.id, None, &[]);
    assert_eq!(t.purpose, "mine");
    assert_eq!(t.blocked_by, [blocker]);
    assert_eq!(t.stage, Stage::Review);
    assert_eq!(t.title, first.title, "the title follows Linear");
    let started = merge(Some(&first), &issue("ENG-1"), first.id, None, &[]);
    assert_eq!(started.stage, Stage::Doing, "a lower local stage rises");
    let canceled = merge(Some(&local), &issue("ENG-24"), local.id, None, &[]);
    assert_eq!(
        canceled.stage,
        Stage::Review,
        "cancel keeps the local stage"
    );
}

#[test]
fn label_names_are_deduplicated() {
    let mut i = issue("ENG-15");
    i.labels.nodes.push(Label {
        name: "General".into(),
    });
    assert_eq!(
        merge(None, &i, TaskId::new(), None, &[]).tags,
        ["General", "Monitoring"]
    );
}

#[test]
fn nodes_default_is_empty_and_missing_labels_parse() {
    assert!(Nodes::<Label>::default().nodes.is_empty());
    let i: Issue = serde_json::from_str(
        r#"{"identifier":"ENG-9","title":"t","url":"u","state":{"name":"Todo","type":"unstarted"},"parent":null}"#,
    )
    .unwrap();
    assert!(i.labels.nodes.is_empty());
}

#[test]
fn local_tags_stay_and_only_a_vanished_label_is_dropped() {
    let first = merge(None, &issue("ENG-15"), TaskId::new(), None, &[]);
    let mut local = first;
    local.tags.push("mine".into());
    local.tags.push("Gone".into());
    let previous = vec![
        "General".to_owned(),
        "Monitoring".to_owned(),
        "Gone".to_owned(),
    ];
    let t = merge(Some(&local), &issue("ENG-15"), local.id, None, &previous);
    assert_eq!(t.tags, ["General", "Monitoring", "mine"]);
    let unknown = merge(Some(&local), &issue("ENG-15"), local.id, None, &[]);
    assert_eq!(unknown.tags, ["General", "Monitoring", "mine", "Gone"]);
}

#[test]
fn the_canceled_tag_goes_when_the_issue_comes_back() {
    let gone = merge(None, &issue("ENG-24"), TaskId::new(), None, &[]);
    assert!(gone.tags.contains(&"canceled".to_owned()));
    let back = merge(Some(&gone), &issue("ENG-18"), gone.id, None, &[]);
    assert!(!back.tags.contains(&"canceled".to_owned()));
}
