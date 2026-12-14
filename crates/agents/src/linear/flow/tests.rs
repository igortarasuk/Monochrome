use serde_json::{Value, json};
use time::macros::date;

use super::*;
use crate::linear::client::{Client, Secret};
use crate::linear::testserver::{fixture, serve};

const TODAY: Date = date!(2026 - 10 - 15);

fn client(endpoint: &str) -> Client {
    Client::new(endpoint.to_owned(), Secret::new("lin_api_test"))
        .unwrap()
        .with_sleep(|_| {})
}

fn json_of(name: &str) -> Value {
    serde_json::from_slice(&fixture(name)).unwrap()
}

fn reply(v: &Value) -> (u16, Vec<u8>) {
    (200, serde_json::to_vec(v).unwrap())
}

fn body(request: &str) -> Value {
    let (_, text) = request.split_once("\r\n\r\n").unwrap();
    serde_json::from_str(text).unwrap()
}

fn team() -> Team {
    let teams = json_of("team_states.json");
    let node = &teams["data"]["teams"]["nodes"][0];
    let states: Vec<State> = serde_json::from_value(node["states"]["nodes"].clone()).unwrap();
    Team {
        id: node["id"].as_str().unwrap().to_owned(),
        key: node["key"].as_str().unwrap().to_owned(),
        name: node["name"].as_str().unwrap().to_owned(),
        states,
        projects: Vec::new(),
        mine: Vec::new(),
        pinned: Vec::new(),
        members: Vec::new(),
        labels: Vec::new(),
        me: "me".to_owned(),
        active_cycle: None,
    }
}

fn comment_ok() -> Value {
    json!({"data": {"commentCreate": {"success": true}}})
}

fn issue_in(kind: &str, name: &str) -> Value {
    let mut v = json_of("issue.json");
    v["data"]["issue"]["state"]["type"] = kind.into();
    v["data"]["issue"]["state"]["name"] = name.into();
    v
}

fn calls(requests: &[String]) -> Vec<String> {
    requests
        .iter()
        .map(|r| {
            let b = body(r);
            let q = b["query"].as_str().unwrap();
            if q.contains("commentCreate") {
                "comment".to_owned()
            } else if q.contains("issueUpdate") {
                let input = &b["variables"]["input"];
                let state = input["stateId"].as_str().unwrap_or("");
                format!(
                    "update {}",
                    input
                        .as_object()
                        .unwrap()
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(",")
                ) + if state.is_empty() { "" } else { " " }
                    + state
            } else {
                "read".to_owned()
            }
        })
        .collect()
}

#[test]
fn closing_a_todo_issue_passes_in_progress_then_comments_then_done() {
    let t = team();
    let started = t.started().unwrap().id.clone();
    let done = t.done().unwrap().id.clone();
    let server = serve(vec![
        reply(&issue_in("unstarted", "Todo")),
        reply(&json_of("update_state.json")),
        reply(&comment_ok()),
        reply(&json_of("update_state.json")),
    ]);
    let c = Close {
        comment: "Keys rotated, old ones revoked.".into(),
        ..Close::default()
    };
    let out = close(&client(&server.endpoint), &t, "ENG-1", &c, TODAY).unwrap();
    let seen = calls(&server.finish());
    assert_eq!(
        seen,
        vec![
            "read".to_owned(),
            format!("update stateId {started}"),
            "comment".to_owned(),
            format!("update stateId {done}"),
        ]
    );
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}

#[test]
fn closing_without_a_comment_touches_nothing() {
    let server = serve(Vec::new());
    let got = close(
        &client(&server.endpoint),
        &team(),
        "ENG-1",
        &Close::default(),
        TODAY,
    );
    assert!(got.unwrap_err().to_string().contains("comment is required"));
    assert!(server.finish().is_empty());
}

#[test]
fn closing_an_issue_without_estimate_warns_and_still_closes() {
    let mut issue = issue_in("started", "In Progress");
    issue["data"]["issue"]["estimate"] = Value::Null;
    issue["data"]["issue"]["labels"]["nodes"] = json!([]);
    let server = serve(vec![
        reply(&issue),
        reply(&comment_ok()),
        reply(&json_of("update_state.json")),
    ]);
    let c = Close {
        comment: "Done.".into(),
        ..Close::default()
    };
    let out = close(&client(&server.endpoint), &team(), "ENG-1", &c, TODAY).unwrap();
    assert_eq!(server.finish().len(), 3);
    assert_eq!(out.warnings.len(), 2, "{:?}", out.warnings);
    assert!(out.done.last().unwrap().starts_with("→ "));
}

#[test]
fn starting_keeps_a_deadline_already_tighter_than_three_days() {
    let server = serve(vec![
        reply(&issue_in("unstarted", "Todo")),
        reply(&json_of("update_state.json")),
    ]);
    let out = start(
        &client(&server.endpoint),
        &team(),
        "ENG-1",
        None,
        None,
        TODAY,
    )
    .unwrap();
    assert_eq!(server.finish().len(), 2, "no due date write");
    assert_eq!(out.done.last().unwrap(), "due 2026-10-16 kept");
}

#[test]
fn the_started_state_is_in_progress_not_another_started_column() {
    assert_eq!(team().started().unwrap().name, "In Progress");
}

fn cycle_without_monday() -> Sprint {
    let mut cycle = json_of("cycle_current.json");
    let nodes = cycle["data"]["cycles"]["nodes"][0]["issues"]["nodes"]
        .as_array_mut()
        .unwrap();
    nodes.retain(|i| i["dueDate"] != "2026-10-12");
    let server = serve(vec![(200, fixture("team_states.json")), reply(&cycle)]);
    let got = crate::linear::sprint::fetch_cycle(
        &client(&server.endpoint),
        Some("ENG"),
        crate::linear::sprint::Which::Active,
    );
    server.finish();
    got.unwrap()
}

fn labelled() -> Team {
    let mut t = team();
    t.labels = vec![Label {
        id: "l-ops".into(),
        name: "ops".into(),
        color: None,
        is_group: false,
        team: None,
    }];
    t
}

fn row(v: Value) -> PlanRow {
    serde_json::from_value(v).unwrap()
}

#[test]
fn a_plan_with_mistakes_names_each_row_and_reaches_nobody() {
    let rows = vec![
        row(
            json!({"title": "Ok", "description": "d", "estimate": 2, "due": "2026-10-12", "labels": ["ops"]}),
        ),
        row(
            json!({"title": "No hours", "description": "d", "estimate": 0, "due": "2026-10-12", "labels": ["ops"]}),
        ),
        row(
            json!({"title": "Late", "description": "d", "estimate": 1, "due": "2026-10-20", "labels": ["ops"]}),
        ),
        row(
            json!({"parent": "ENG-999", "title": "Orphan", "description": "d", "estimate": 1, "due": "2026-10-12", "labels": ["ops"]}),
        ),
        row(
            json!({"title": "Typo", "description": "d", "estimate": 1, "due": "2026-10-12", "labels": ["opz"]}),
        ),
    ];
    let err = plan_rows(
        &labelled(),
        &cycle_without_monday(),
        rows,
        &LocalZone::utc(),
    )
    .unwrap_err()
    .to_string();
    let mut rows: Vec<&str> = err.lines().map(|l| l.split(':').next().unwrap()).collect();
    rows.dedup();
    assert_eq!(rows, ["#2", "#3", "#4", "#5"], "{err}");
    assert!(err.contains("ENG-999"), "{err}");
    assert!(err.contains("opz"), "{err}");
}

#[test]
fn a_clean_plan_carries_label_ids_and_skips_a_step_that_exists() {
    let rows = vec![
        row(
            json!({"parent": "ENG-3", "title": "Bake the new runner image", "description": "Result: image pushed.", "estimate": 3, "due": "2026-10-12", "labels": ["OPS"]}),
        ),
        row(
            json!({"parent": "ENG-3", "title": "Consultations", "description": "d", "estimate": 1, "due": "2026-10-12"}),
        ),
    ];
    let ready = plan_rows(
        &labelled(),
        &cycle_without_monday(),
        rows,
        &LocalZone::utc(),
    )
    .unwrap();
    assert_eq!((ready.cycle, ready.rows, ready.hours), (76, 1, 3));
    assert_eq!(ready.items[0].label_ids, ["l-ops"]);
    assert_eq!(ready.items[0].key, "agent-1");
    assert_eq!(ready.day_totals["2026-10-12"], 3);
    assert_eq!(ready.skipped.len(), 1, "{:?}", ready.skipped);
    assert!(ready.skipped[0].starts_with("#2"));
}

#[test]
fn a_cycle_issue_without_subtasks_is_a_parent_and_its_hours_leave_the_day() {
    let rows = vec![row(
        json!({"parent": "ENG-7", "title": "Pin the gateway health check timeout", "description": "Result: the check stops flapping.", "estimate": 3, "due": "2026-10-16"}),
    )];
    let ready = plan_rows(
        &labelled(),
        &cycle_without_monday(),
        rows,
        &LocalZone::utc(),
    )
    .unwrap();
    assert!(ready.items[0].label_ids.is_empty());
    assert_eq!(ready.day_totals["2026-10-16"], 8);
}

#[test]
fn hygiene_scores_each_member_on_the_four_marks_of_a_closed_issue() {
    let server = serve(vec![(200, fixture("hygiene_closed.json"))]);
    let ask = HygieneAsk {
        assignee: Some("me".into()),
        days: Some(7),
        ..HygieneAsk::default()
    };
    let now = time::macros::datetime!(2026-11-26 12:00 UTC);
    let view = hygiene(&client(&server.endpoint), &team(), &ask, now).unwrap();
    let sent = body(&server.finish()[0]);
    let filter = &sent["variables"]["filter"];
    assert_eq!(filter["state"]["type"]["eq"], "completed");
    assert_eq!(filter["completedAt"]["gte"], "2026-11-19T12:00:00Z");
    assert_eq!(filter["assignee"]["id"]["eq"], "me");
    assert_eq!(
        (view.scope.as_str(), view.threshold, view.issues),
        ("last 7 days", 75, 18)
    );
    let score: Vec<(&str, usize, usize, u32)> = view
        .members
        .iter()
        .map(|m| (m.member.as_str(), m.issues, m.fully_ok, m.percent))
        .collect();
    assert_eq!(
        score,
        [
            ("ada.acme", 9, 2, 22),
            ("bo.acme", 3, 0, 0),
            ("cy.acme", 2, 2, 100),
            ("di.acme", 4, 2, 50)
        ]
    );
    assert_eq!(view.below, ["ada.acme", "bo.acme", "di.acme"]);
    let ada = &view.members[0];
    assert_eq!((ada.estimate, ada.comment, ada.workflow), (8, 5, 5));
    let first = &ada.failing[0];
    assert_eq!(first.identifier, "ENG-101");
    assert_eq!(first.missing, ["comment", "workflow"]);
}

#[test]
fn hygiene_refuses_a_window_wider_than_one_page() {
    let mut paged = json_of("hygiene_closed.json");
    paged["data"]["issues"]["pageInfo"]["hasNextPage"] = true.into();
    let err = closed_of(paged["data"].clone()).unwrap_err();
    assert!(err.to_string().contains("narrow the window"), "{err}");
}
