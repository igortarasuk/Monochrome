use super::*;
use crate::linear::client::Secret;
use crate::linear::testserver::{fixture, serve};
use mono_core::rules::sprint::build_plan;
use mono_core::zone::LocalZone;
use time::macros::offset;

fn client(endpoint: &str) -> Client {
    Client::new(endpoint.to_owned(), Secret::new("lin_api_test"))
        .unwrap()
        .with_sleep(|_| {})
}

fn closed_client() -> Client {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    client(&format!(
        "http://{}/graphql",
        listener.local_addr().unwrap()
    ))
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

fn cycle_nodes(v: &mut Value) -> &mut Vec<Value> {
    v["data"]["cycles"]["nodes"][0]["issues"]["nodes"]
        .as_array_mut()
        .unwrap()
}

fn node<'a>(v: &'a mut Value, identifier: &str) -> &'a mut Value {
    cycle_nodes(v)
        .iter_mut()
        .find(|n| n["identifier"] == identifier)
        .unwrap()
}

fn fetch(replies: Vec<(u16, Vec<u8>)>, team: Option<&str>) -> (Result<Sprint>, Vec<String>) {
    let server = serve(replies);
    let got = fetch_sprint(&client(&server.endpoint), team);
    (got, server.finish())
}

fn sprint_from(cycle: &Value) -> Sprint {
    let (got, _) = fetch(
        vec![(200, fixture("team_states.json")), reply(cycle)],
        Some("ENG"),
    );
    got.unwrap()
}

fn issue<'a>(sprint: &'a Sprint, identifier: &str) -> &'a SprintIssue {
    sprint
        .issues
        .iter()
        .find(|i| i.identifier == identifier)
        .unwrap()
}

fn states() -> Vec<WorkflowState> {
    let data: TeamsData =
        serde_json::from_value(json_of("team_states.json")["data"].clone()).unwrap();
    let team = data.teams.nodes.into_iter().next().unwrap();
    workflow_states(team.states.nodes)
}

fn without(kind: StateKind) -> Vec<WorkflowState> {
    states().into_iter().filter(|s| s.kind != kind).collect()
}

fn item(key: &str, title: &str) -> Item {
    Item {
        key: key.into(),
        parent_identifier: None,
        title: title.into(),
        description: "Why".into(),
        estimate: 2,
        due: parse_date("2026-10-12"),
        label_ids: vec!["l1".into()],
    }
}

fn created(identifier: &str) -> (u16, Vec<u8>) {
    reply(&json!({"data": {"issueCreate": {"success": true, "issue": {
        "id": format!("uuid-{identifier}"),
        "identifier": identifier,
        "url": format!("https://linear.app/acme/issue/{identifier}/task"),
    }}}}))
}

fn commented(success: bool) -> (u16, Vec<u8>) {
    reply(&json!({"data": {"commentCreate": {"success": success}}}))
}

fn updated(success: bool) -> (u16, Vec<u8>) {
    let mut v = json_of("update_state.json");
    v["data"]["issueUpdate"]["success"] = json!(success);
    reply(&v)
}

fn close(
    replies: Vec<(u16, Vec<u8>)>,
    kind: StateKind,
    comment: &str,
    states: &[WorkflowState],
) -> (Result<()>, Vec<String>) {
    let mut target = issue_sample();
    target.state_type = kind;
    let server = serve(replies);
    let got = close_issue(&client(&server.endpoint), &target, comment, states);
    (got, server.finish())
}

fn issue_sample() -> SprintIssue {
    let sprint = sprint_from(&json_of("active_cycle.json"));
    issue(&sprint, "ENG-39").clone()
}

fn state_of(request: &str) -> String {
    body(request)["variables"]["stateId"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn the_team_and_the_cycle_are_asked_for_in_order() {
    let (got, seen) = fetch(
        vec![
            (200, fixture("team_states.json")),
            (200, fixture("active_cycle.json")),
        ],
        Some(" eng "),
    );
    let sprint = got.unwrap();
    let first = body(&seen[0]);
    assert!(first["query"].as_str().unwrap().contains("teams(first: 1"));
    assert_eq!(
        first["variables"],
        json!({"filter": {"key": {"eqIgnoreCase": "eng"}}})
    );
    let second = body(&seen[1]);
    assert!(second["query"].as_str().unwrap().contains("isActive"));
    assert_eq!(second["variables"], json!({"team": sprint.team_id}));
    assert_eq!(sprint.team_id, "78f5709e-3f5c-4a3a-898f-8284e00ca88a");
}

#[test]
fn the_sprint_is_read_from_the_captured_cycle() {
    let sprint = sprint_from(&json_of("active_cycle.json"));
    let cycle = sprint.cycle.clone().unwrap();
    assert_eq!(cycle.id, "e6216c71-7352-491f-a58e-77431240a2a2");
    assert_eq!(cycle.name, "2026 | Week 42");
    assert_eq!(
        parse_instant("2026-10-11T21:00:00.000Z"),
        Some(cycle.starts_at)
    );
    assert_eq!(
        parse_instant("2026-10-18T21:00:00.000Z"),
        Some(cycle.ends_at)
    );
    assert_eq!(sprint.issues.len(), 25);
    assert_eq!(sprint.states.len(), 10);
    let done = issue(&sprint, "ENG-45");
    assert_eq!(done.id, "7f5005f2-1d2e-407c-99b9-e02177437191");
    assert_eq!(done.state_type, StateKind::Completed);
    assert_eq!(done.state_name, "Done");
    assert_eq!(done.due, parse_date("2026-10-16"));
    assert_eq!(done.completed_at, parse_instant("2026-10-15T16:11:18.170Z"));
    assert_eq!(done.estimate, Some(1));
}

#[test]
fn what_the_capture_lacks_defaults_to_nothing() {
    let sprint = sprint_from(&json_of("active_cycle.json"));
    let first = issue(&sprint, "ENG-39");
    assert_eq!(first.label_ids, ["07c82618-3d51-4de8-aafb-ced47abc2b21"]);
    assert_eq!(first.estimate, Some(2));
    assert_eq!(first.due, None);
    assert!(first.url.is_empty());
    assert_eq!(first.parent_identifier, None);
    assert_eq!(first.child_count, 0);
    assert_eq!(first.has_description, None);
    assert_eq!(first.last_comment_at, None);
    assert!(issue(&sprint, "ENG-40").label_ids.is_empty());
}

#[test]
fn the_plan_of_the_captured_sprint_adds_up() {
    let raw = json_of("active_cycle.json");
    let nodes = raw["data"]["cycles"]["nodes"][0]["issues"]["nodes"]
        .as_array()
        .unwrap();
    let hours = |only_done: bool| -> u32 {
        nodes
            .iter()
            .filter(|n| !only_done || n["state"]["type"] == "completed")
            .map(|n| u32::try_from(n["estimate"].as_u64().unwrap()).unwrap())
            .sum()
    };
    let sprint = sprint_from(&raw);
    let plan = build_plan(
        sprint.cycle.as_ref(),
        &sprint.issues,
        &LocalZone::fixed(offset!(+3)),
    );
    assert_eq!(plan.days.len(), 5);
    assert_eq!(Some(plan.days[0].date), parse_date("2026-10-12"));
    assert_eq!(Some(plan.days[4].date), parse_date("2026-10-16"));
    assert_eq!(plan.total_hours, hours(false));
    assert_eq!(plan.done_hours, hours(true));
    let placed: u32 = plan.days.iter().map(|d| d.hours).sum();
    let loose: u32 = plan
        .unscheduled
        .iter()
        .map(mono_core::rules::sprint::issue_hours)
        .sum();
    assert_eq!(placed + loose, plan.total_hours);
    assert!(plan.parents.is_empty());
}

#[test]
fn the_local_day_of_closing_decides_the_column() {
    let sprint = sprint_from(&json_of("active_cycle.json"));
    let plan = build_plan(
        sprint.cycle.as_ref(),
        &sprint.issues,
        &LocalZone::fixed(offset!(+3)),
    );
    let tuesday: Vec<&str> = plan.days[1].issues.iter().map(|i| &*i.identifier).collect();
    assert_eq!(tuesday, ["ENG-59", "ENG-61"]);
    let ids_of = |day: usize| -> Vec<&str> {
        plan.days[day]
            .issues
            .iter()
            .map(|i| &*i.identifier)
            .collect()
    };
    assert_eq!(
        ids_of(2),
        [
            "ENG-48", "ENG-51", "ENG-52", "ENG-53", "ENG-54", "ENG-55", "ENG-56"
        ]
    );
    assert_eq!(
        ids_of(3),
        ["ENG-2", "ENG-33", "ENG-45", "ENG-47", "ENG-50", "ENG-60"]
    );
    assert_eq!(ids_of(4), ["ENG-42", "ENG-44", "ENG-46", "ENG-49"]);
    let ids: Vec<&str> = plan.unscheduled.iter().map(|i| &*i.identifier).collect();
    assert_eq!(
        ids,
        ["ENG-39", "ENG-40", "ENG-41", "ENG-43", "ENG-57", "ENG-58"]
    );
}

#[test]
fn the_viewers_first_team_is_used_without_a_key() {
    let teams = json_of("team_states.json")["data"]["teams"].clone();
    let viewer = json!({"data": {"viewer": {"teams": teams}}});
    for key in [None, Some(""), Some("  ")] {
        let (got, seen) = fetch(
            vec![reply(&viewer), (200, fixture("active_cycle.json"))],
            key,
        );
        assert_eq!(got.unwrap().issues.len(), 25);
        let first = body(&seen[0]);
        assert!(first["query"].as_str().unwrap().contains("viewer"));
        assert_eq!(first["variables"], json!({}));
    }
}

#[test]
fn a_missing_team_is_an_error() {
    let mut none = json_of("team_states.json");
    none["data"]["teams"]["nodes"] = json!([]);
    let (got, seen) = fetch(vec![reply(&none)], Some("NOPE"));
    assert!(matches!(got, Err(Error::NoTeam)));
    assert_eq!(seen.len(), 1);
}

#[test]
fn no_active_cycle_gives_an_empty_sprint() {
    let mut none = json_of("active_cycle.json");
    none["data"]["cycles"]["nodes"] = json!([]);
    let sprint = sprint_from(&none);
    assert!(sprint.cycle.is_none() && sprint.issues.is_empty());
    assert_eq!(sprint.states.len(), 10);
    assert!(!sprint.team_id.is_empty());
}

#[test]
fn another_page_of_issues_is_refused() {
    let mut paged = json_of("active_cycle.json");
    paged["data"]["cycles"]["nodes"][0]["issues"]["pageInfo"] = json!({"hasNextPage": true});
    let (got, _) = fetch(
        vec![(200, fixture("team_states.json")), reply(&paged)],
        Some("ENG"),
    );
    assert!(matches!(got, Err(Error::TooManyPages)));
    paged["data"]["cycles"]["nodes"][0]["issues"]["pageInfo"] = json!({"hasNextPage": false});
    assert_eq!(sprint_from(&paged).issues.len(), 25);
}

#[test]
fn the_fields_of_real_issue_nodes_fill_the_rest() {
    let real = json_of("viewer_issues.json");
    let mut cycle = json_of("active_cycle.json");
    *cycle_nodes(&mut cycle) = real["data"]["viewer"]["assignedIssues"]["nodes"]
        .as_array()
        .unwrap()
        .clone();
    let sprint = sprint_from(&cycle);
    let one = issue(&sprint, "ENG-1");
    assert_eq!(one.child_count, 13);
    assert!(one.url.starts_with("https://linear.app/"));
    assert_eq!(one.has_description, Some(true));
    assert_eq!(one.completed_at, None);
    let backlog = issue(&sprint, "ENG-18");
    assert_eq!(backlog.parent_identifier.as_deref(), Some("ENG-19"));
    assert_eq!(backlog.state_type, StateKind::Backlog);
    assert_eq!((backlog.estimate, backlog.child_count), (None, 4));
    assert_eq!(issue(&sprint, "ENG-24").state_type, StateKind::Canceled);
    assert_eq!(issue(&sprint, "ENG-32").has_description, Some(false));
}

#[test]
fn a_fetched_description_says_whether_there_is_one() {
    let captured = json_of("viewer_issues.json");
    let nodes = captured["data"]["viewer"]["assignedIssues"]["nodes"]
        .as_array()
        .unwrap();
    let read = |identifier: &str, drop_description: bool| {
        let mut raw = nodes
            .iter()
            .find(|n| n["identifier"] == identifier)
            .unwrap()
            .clone();
        if drop_description {
            raw.as_object_mut().unwrap().remove("description");
        }
        let node: IssueNode = serde_json::from_value(raw).unwrap();
        issue_of(node).unwrap()
    };
    let one = read("ENG-1", false);
    assert_eq!(one.has_description, Some(true));
    assert!(one.description.unwrap().starts_with("## Background"));
    assert_eq!(one.project.as_deref(), Some("Project A"));
    let blank = read("ENG-32", false);
    assert_eq!(
        (blank.has_description, blank.description),
        (Some(false), None)
    );
    assert_eq!(read("ENG-1", true).has_description, None);
    assert!(CYCLE_FIELDS.contains("description"));
    assert!(CYCLE_FIELDS.contains("nin: [\"canceled\", \"duplicate\"]"));
}

#[test]
fn a_null_description_is_fetched_and_empty() {
    let mut cycle = json_of("active_cycle.json");
    node(&mut cycle, "ENG-39")["description"] = Value::Null;
    let sprint = sprint_from(&cycle);
    assert_eq!(issue(&sprint, "ENG-39").has_description, Some(false));
    assert_eq!(sprint.team_name, "Engineering");
}

#[test]
fn the_detail_of_the_captured_issue_has_its_comments_oldest_first() {
    let server = serve(vec![(200, fixture("issue.json"))]);
    let detail = fetch_detail(&client(&server.endpoint), "ENG-1").unwrap();
    let seen = server.finish();
    assert_eq!(body(&seen[0])["variables"], json!({"id": "ENG-1"}));
    assert!(detail.description.unwrap().starts_with("## Background"));
    assert_eq!(detail.creator, None);
    assert_eq!(detail.comments.len(), 2);
    assert!(detail.comments[0].created_at < detail.comments[1].created_at);
    assert_eq!(detail.comments[0].author, "Ada Lovelace");
    assert_eq!(detail.comments[0].parent_id, None);
    assert!(!detail.more);
}

#[test]
fn a_display_name_wins_and_a_reply_keeps_its_parent() {
    let mut v = json_of("issue.json");
    let c = &mut v["data"]["issue"]["comments"];
    c["nodes"][0]["user"]["displayName"] = json!("A. Example");
    c["nodes"][0]["parent"] = json!({"id": "c0"});
    c["pageInfo"] = json!({"hasNextPage": true});
    v["data"]["issue"]["creator"] = json!({"name": "acme", "displayName": " "});
    let server = serve(vec![reply(&v)]);
    let detail = fetch_detail(&client(&server.endpoint), "ENG-1").unwrap();
    server.finish();
    let newest = detail.comments.last().unwrap();
    assert_eq!(newest.author, "A. Example");
    assert_eq!(newest.parent_id.as_deref(), Some("c0"));
    assert_eq!(detail.creator.as_deref(), Some("acme"));
    assert!(detail.more);
}

#[test]
fn team_labels_drop_groups_and_other_teams_and_sort_by_name() {
    let label = |id: &str, name: &str, group: bool, team: Option<&str>| Label {
        id: id.into(),
        name: name.into(),
        color: None,
        is_group: group,
        team: team.map(Into::into),
    };
    let all = [
        label("1", "beta", false, None),
        label("2", "Alpha", false, Some("t1")),
        label("3", "group", true, None),
        label("4", "other", false, Some("t2")),
    ];
    let names: Vec<String> = team_labels(&all, "t1")
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert_eq!(names, ["Alpha", "beta"]);
}

#[test]
fn label_colours_groups_and_teams_are_read() {
    let mut v = json_of("labels.json");
    let n = &mut v["data"]["issueLabels"]["nodes"];
    n[0]["color"] = json!("#5e6ad2");
    n[0]["isGroup"] = json!(true);
    n[1]["team"] = json!({"id": "t1"});
    n[2]["team"] = Value::Null;
    let server = serve(vec![reply(&v)]);
    let labels = fetch_labels(&client(&server.endpoint)).unwrap();
    server.finish();
    assert_eq!(labels[0].color.as_deref(), Some("#5e6ad2"));
    assert!(labels[0].is_group && !labels[1].is_group);
    assert_eq!(labels[1].team.as_deref(), Some("t1"));
    assert_eq!(labels[2].team, None);
}

#[test]
fn the_newest_comment_is_kept() {
    let mut cycle = json_of("active_cycle.json");
    node(&mut cycle, "ENG-39")["comments"] = json!({"nodes": [
        {"createdAt": "2026-10-14T10:00:00.000Z"},
        {"createdAt": "2026-10-15T10:00:00.000Z"},
        {"createdAt": "2026-10-13T10:00:00.000Z"},
    ]});
    let sprint = sprint_from(&cycle);
    assert_eq!(
        issue(&sprint, "ENG-39").last_comment_at,
        parse_instant("2026-10-15T10:00:00.000Z")
    );
}

#[test]
fn odd_estimates_become_none() {
    let mut cycle = json_of("active_cycle.json");
    node(&mut cycle, "ENG-39")["estimate"] = json!(2.5);
    node(&mut cycle, "ENG-40")["estimate"] = json!(5_000_000_000_u64);
    node(&mut cycle, "ENG-41")["estimate"] = json!(-1);
    node(&mut cycle, "ENG-42")["estimate"] = Value::Null;
    let sprint = sprint_from(&cycle);
    for id in ["ENG-39", "ENG-40", "ENG-41", "ENG-42"] {
        assert_eq!(issue(&sprint, id).estimate, None, "{id}");
    }
}

#[test]
fn a_bad_date_or_instant_is_a_decode_error() {
    for (field, value) in [
        ("dueDate", "16/10"),
        ("completedAt", "yesterday"),
        ("updatedAt", ""),
    ] {
        let mut cycle = json_of("active_cycle.json");
        node(&mut cycle, "ENG-39")[field] = json!(value);
        let (got, _) = fetch(
            vec![(200, fixture("team_states.json")), reply(&cycle)],
            Some("ENG"),
        );
        match got {
            Err(Error::Client(client::Error::Decode(m))) => assert!(m.contains(field), "{m}"),
            other => panic!("{field}: {other:?}"),
        }
    }
    let mut cycle = json_of("active_cycle.json");
    cycle["data"]["cycles"]["nodes"][0]["startsAt"] = json!("soon");
    let (got, _) = fetch(
        vec![(200, fixture("team_states.json")), reply(&cycle)],
        Some("ENG"),
    );
    assert!(matches!(got, Err(Error::Client(client::Error::Decode(_)))));
}

#[test]
fn a_rejected_key_is_an_error_without_the_key() {
    let (got, seen) = fetch(vec![(401, fixture("unauthorized.json"))], Some("ENG"));
    let text = got.unwrap_err().to_string();
    assert_eq!(text, "linear rejected the api key");
    assert!(!text.contains("lin_api_test"));
    assert_eq!(seen.len(), 1);
}

#[test]
fn state_types_map_onto_the_rule_kinds() {
    let table = [
        (StateType::Triage, StateKind::Triage),
        (StateType::Backlog, StateKind::Backlog),
        (StateType::Unstarted, StateKind::Unstarted),
        (StateType::Unknown, StateKind::Unstarted),
        (StateType::Started, StateKind::Started),
        (StateType::Completed, StateKind::Completed),
        (StateType::Canceled, StateKind::Canceled),
        (StateType::Duplicate, StateKind::Canceled),
    ];
    for (wire, want) in table {
        assert_eq!(state_kind(wire), want, "{wire:?}");
    }
}

#[test]
fn the_team_states_keep_their_order_and_kind() {
    let got = states();
    assert_eq!(got.len(), 10);
    let done = got.iter().find(|s| s.name == "Done").unwrap();
    assert_eq!(done.kind, StateKind::Completed);
    let duplicate = got.iter().find(|s| s.name == "Duplicate").unwrap();
    assert_eq!(duplicate.kind, StateKind::Canceled);
    assert!((done.position - 3.0).abs() < f64::EPSILON);
}

#[test]
fn field_parses_or_names_the_field() {
    assert_eq!(field("5", "n", |t| t.parse::<u8>().ok()).unwrap(), 5);
    let err = field("x", "count", |t| t.parse::<u8>().ok()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "linear reply not understood: bad count in the reply"
    );
}

#[test]
fn the_labels_are_read_from_the_capture() {
    let server = serve(vec![(200, fixture("labels.json"))]);
    let labels = fetch_labels(&client(&server.endpoint)).unwrap();
    let seen = server.finish();
    assert_eq!(labels.len(), 50);
    assert_eq!(labels[0].name, "Label 12");
    assert_eq!(labels[0].id, "6ae18593-1ca5-4d38-b513-d33bafb8632f");
    assert!(
        body(&seen[0])["query"]
            .as_str()
            .unwrap()
            .contains("issueLabels")
    );
}

#[test]
fn more_labels_than_a_page_are_refused() {
    let mut v = json_of("labels.json");
    v["data"]["issueLabels"]["pageInfo"] = json!({"hasNextPage": true});
    let server = serve(vec![reply(&v)]);
    let got = fetch_labels(&client(&server.endpoint));
    server.finish();
    assert!(matches!(got, Err(Error::TooManyPages)));
}

#[test]
fn the_update_payload_and_the_create_payload_share_a_shape() {
    let v = json_of("update_state.json");
    let payload: IssuePayload = serde_json::from_value(v["data"]["issueUpdate"].clone()).unwrap();
    assert!(payload.success);
    let issue = payload.issue.unwrap();
    assert_eq!(issue.identifier, "ENG-1");
    assert_eq!(issue.url, "");
}

#[test]
fn the_create_input_carries_every_field_of_the_item() {
    let mut one = item("a", "  Rotate keys ");
    one.estimate = 3;
    let input = create_input(["t", "c", "s"], &one, Some("p-uuid"), &["l1".to_owned()]);
    assert_eq!(
        input,
        json!({
            "teamId": "t", "cycleId": "c", "stateId": "s",
            "title": "Rotate keys", "description": "Why", "estimate": 3,
            "dueDate": "2026-10-12", "parentId": "p-uuid", "labelIds": ["l1"],
        })
    );
}

#[test]
fn the_create_input_leaves_out_what_is_empty() {
    let mut one = item("a", "T");
    one.due = None;
    let input = create_input(["t", "c", "s"], &one, None, &[]);
    for absent in ["dueDate", "parentId", "labelIds"] {
        assert!(input.get(absent).is_none(), "{absent}");
    }
    let (query, vars) = create_request(&input);
    assert!(query.contains("issueCreate(input: $input)"));
    assert!(query.contains("issue { id identifier url }"));
    assert_eq!(vars, json!({"input": input}));
}

#[test]
fn a_plan_is_created_in_order_past_a_skip_and_a_failure() {
    let mut child = item("c", "Child task");
    child.parent_identifier = Some("ENG-1".into());
    child.label_ids.clear();
    let items = [
        item("a", "First"),
        item("b", " First "),
        child,
        item("d", "Fails"),
        item("e", "Last"),
    ];
    let parents = [Parent {
        identifier: "ENG-1".into(),
        label_ids: vec!["p1".into()],
        child_titles: vec![],
    }];
    let server = serve(vec![
        created("ENG-70"),
        (200, fixture("issue.json")),
        created("ENG-71"),
        (200, fixture("error_not_found.json")),
        created("ENG-72"),
    ]);
    let got = create_plan(&client(&server.endpoint), "t", "c", "s", &items, &parents);
    let seen = server.finish();
    assert_eq!(got.len(), 5);
    assert_eq!(got[0].identifier.as_deref(), Some("ENG-70"));
    assert_eq!(
        got[0].url.as_deref(),
        Some("https://linear.app/acme/issue/ENG-70/task")
    );
    assert!(got[1].skipped && got[1].identifier.is_none() && got[1].error.is_none());
    assert_eq!(got[2].identifier.as_deref(), Some("ENG-71"));
    assert!(!got[3].skipped && got[3].identifier.is_none());
    assert_eq!(
        got[3].error.as_deref(),
        Some("linear graphql error: Entity not found: Issue")
    );
    assert_eq!(got[4].identifier.as_deref(), Some("ENG-72"));
    assert_eq!(
        got.iter().map(|c| c.index).collect::<Vec<_>>(),
        [0, 1, 2, 3, 4]
    );
    assert_eq!(seen.len(), 5);
    let first = body(&seen[0]);
    assert_eq!(first["variables"]["input"]["title"], "First");
    assert_eq!(first["variables"]["input"]["labelIds"], json!(["l1"]));
    assert!(first["variables"]["input"].get("parentId").is_none());
    assert_eq!(body(&seen[1])["variables"], json!({"id": "ENG-1"}));
    let third = body(&seen[2]);
    assert_eq!(
        third["variables"]["input"]["parentId"],
        "c9200a85-38f2-44ac-9ac3-14829334e8e5"
    );
    assert_eq!(third["variables"]["input"]["labelIds"], json!(["p1"]));
}

#[test]
fn a_parent_is_looked_up_once() {
    let mut a = item("a", "One");
    a.parent_identifier = Some("ENG-1".into());
    let mut b = item("b", "Two");
    b.parent_identifier = Some("ENG-1".into());
    let server = serve(vec![
        (200, fixture("issue.json")),
        created("ENG-70"),
        created("ENG-71"),
    ]);
    let got = create_plan(&client(&server.endpoint), "t", "c", "s", &[a, b], &[]);
    assert_eq!(server.finish().len(), 3);
    assert!(got.iter().all(|c| c.error.is_none()));
}

#[test]
fn a_refused_create_is_reported_on_its_row() {
    let refused = reply(&json!({"data": {"issueCreate": {"success": false, "issue": null}}}));
    let hollow = reply(&json!({"data": {"issueCreate": {"success": true, "issue": null}}}));
    let server = serve(vec![refused, hollow]);
    let items = [item("a", "One"), item("b", "Two")];
    let got = create_plan(&client(&server.endpoint), "t", "c", "s", &items, &[]);
    server.finish();
    for row in &got {
        assert_eq!(row.error.as_deref(), Some("linear refused the change"));
        assert!(row.identifier.is_none() && !row.skipped);
    }
}

#[test]
fn a_failed_parent_lookup_fails_only_its_items() {
    let mut a = item("a", "One");
    a.parent_identifier = Some("ENG-9".into());
    let server = serve(vec![
        (200, fixture("error_not_found.json")),
        created("ENG-70"),
    ]);
    let items = [a, item("b", "Two")];
    let got = create_plan(&client(&server.endpoint), "t", "c", "s", &items, &[]);
    server.finish();
    assert!(got[0].error.is_some());
    assert_eq!(got[1].identifier.as_deref(), Some("ENG-70"));
}

#[test]
fn an_empty_plan_sends_nothing() {
    assert!(create_plan(&closed_client(), "t", "c", "s", &[], &[]).is_empty());
}

#[test]
fn a_created_row_without_a_url_has_none() {
    let bare = reply(&json!({"data": {"issueCreate": {"success": true,
        "issue": {"id": "x", "identifier": "ENG-80"}}}}));
    let server = serve(vec![bare]);
    let got = create_plan(
        &client(&server.endpoint),
        "t",
        "c",
        "s",
        &[item("a", "One")],
        &[],
    );
    server.finish();
    assert_eq!(got[0].identifier.as_deref(), Some("ENG-80"));
    assert_eq!(got[0].url, None);
}

#[test]
fn closing_an_unstarted_issue_goes_through_started() {
    let replies = vec![updated(true), commented(true), updated(true)];
    let (got, seen) = close(
        replies,
        StateKind::Unstarted,
        "Rotated and verified",
        &states(),
    );
    got.unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(state_of(&seen[0]), "1423d4b7-8cbf-465f-94b5-5dd956adcbc6");
    let comment = body(&seen[1]);
    assert!(comment["query"].as_str().unwrap().contains("commentCreate"));
    assert_eq!(comment["variables"]["body"], "Rotated and verified");
    assert_eq!(state_of(&seen[2]), "ac324a27-5216-42e1-b5ec-c17aeee3e039");
    let target = issue_sample();
    for request in [&seen[0], &seen[1], &seen[2]] {
        assert_eq!(
            body(request)["variables"]
                .get("id")
                .or(body(request)["variables"].get("issueId"))
                .unwrap(),
            &json!(target.id)
        );
    }
}

#[test]
fn a_started_issue_goes_straight_to_the_comment() {
    let (got, seen) = close(
        vec![commented(true), updated(true)],
        StateKind::Started,
        "Done it",
        &states(),
    );
    got.unwrap();
    assert_eq!(seen.len(), 2);
    assert!(
        body(&seen[0])["query"]
            .as_str()
            .unwrap()
            .contains("commentCreate")
    );
    assert_eq!(state_of(&seen[1]), "ac324a27-5216-42e1-b5ec-c17aeee3e039");
}

#[test]
fn a_team_without_a_started_state_is_closed_directly() {
    let states = without(StateKind::Started);
    let (got, seen) = close(
        vec![commented(true), updated(true)],
        StateKind::Unstarted,
        "Done it",
        &states,
    );
    got.unwrap();
    assert_eq!(seen.len(), 2);
}

#[test]
fn a_closed_issue_is_refused_before_any_request() {
    for kind in [StateKind::Completed, StateKind::Canceled] {
        let server = serve(vec![]);
        let mut target = issue_sample();
        target.state_type = kind;
        let got = close_issue(&client(&server.endpoint), &target, "text", &states());
        assert!(matches!(got, Err(Error::NotOpen)), "{kind:?}");
        assert!(server.finish().is_empty());
    }
}

#[test]
fn an_empty_comment_is_refused_before_any_request() {
    for text in ["", "  \n\t"] {
        let target = issue_sample();
        let got = close_issue(&closed_client(), &target, text, &states());
        assert!(matches!(got, Err(Error::EmptyComment)), "{text:?}");
    }
}

#[test]
fn a_team_without_a_done_state_is_refused_before_any_request() {
    let target = issue_sample();
    let got = close_issue(
        &closed_client(),
        &target,
        "text",
        &without(StateKind::Completed),
    );
    assert!(matches!(got, Err(Error::NoDoneState)));
    let got = close_issue(&closed_client(), &target, "text", &[]);
    assert!(matches!(got, Err(Error::NoDoneState)));
}

#[test]
fn a_refusal_stops_the_close_at_that_step() {
    let cases = [
        (vec![updated(false)], StateKind::Unstarted, 1),
        (
            vec![updated(true), commented(false)],
            StateKind::Unstarted,
            2,
        ),
        (vec![commented(true), updated(false)], StateKind::Started, 2),
        (vec![commented(false)], StateKind::Started, 1),
    ];
    for (replies, kind, sent) in cases {
        let (got, seen) = close(replies, kind, "text", &states());
        assert!(matches!(got, Err(Error::Rejected)), "{kind:?} {sent}");
        assert_eq!(seen.len(), sent);
    }
}

#[test]
fn a_failed_request_is_a_client_error() {
    let (got, _) = close(
        vec![(200, fixture("error_not_found.json"))],
        StateKind::Started,
        "text",
        &states(),
    );
    assert!(matches!(got, Err(Error::Client(client::Error::Graphql(_)))));
}

fn read_cycle(fixture_name: &str, which: Which) -> (Result<Sprint>, Vec<String>) {
    let server = serve(vec![
        (200, fixture("team_states.json")),
        (200, fixture(fixture_name)),
    ]);
    let got = fetch_cycle(&client(&server.endpoint), Some("ENG"), which);
    (got, server.finish())
}

#[test]
fn the_current_cycle_holds_only_the_viewers_issues_with_their_links() {
    let (got, seen) = read_cycle("cycle_current.json", Which::Active);
    let sprint = got.unwrap();
    let cycle = sprint.cycle.clone().unwrap();
    assert_eq!((cycle.number, cycle.name.as_str()), (76, "2026 | Week 42"));
    assert_eq!(sprint.issues.len(), 18);
    assert!(sprint.issues.iter().all(|i| i.url.starts_with("https://")));
    let with_parent = sprint
        .issues
        .iter()
        .filter(|i| i.parent_identifier.is_some());
    assert_eq!(with_parent.count(), 10);
    assert_eq!(issue(&sprint, "ENG-3").child_count, 13);
    let query = body(&seen[1])["query"].as_str().unwrap().to_owned();
    assert!(query.contains("assignee: { isMe: { eq: true } }"));
    assert!(query.contains("isActive"));
}

#[test]
fn a_cycle_is_asked_for_by_number() {
    let (got, seen) = read_cycle("cycle_previous.json", Which::Number(75));
    let sprint = got.unwrap();
    let cycle = sprint.cycle.clone().unwrap();
    assert_eq!((cycle.number, cycle.name.as_str()), (75, "2026 | Week 41"));
    assert_eq!(sprint.issues.len(), 22);
    let ask = body(&seen[1]);
    assert!(
        ask["query"]
            .as_str()
            .unwrap()
            .contains("number: { eq: $number }")
    );
    assert!(!ask["query"].as_str().unwrap().contains("isActive"));
    assert_eq!(
        ask["variables"],
        json!({"team": sprint.team_id, "number": 75})
    );
}

#[test]
fn the_next_cycle_may_be_empty_and_a_missing_one_has_no_cycle() {
    let (next, _) = read_cycle("cycle_next.json", Which::Number(77));
    let next = next.unwrap();
    assert_eq!(next.cycle.as_ref().map(|c| c.number), Some(77));
    assert!(next.issues.is_empty());
    let (gone, _) = read_cycle("cycle_absent.json", Which::Number(9999));
    let gone = gone.unwrap();
    assert!(gone.cycle.is_none() && gone.issues.is_empty());
    assert_eq!(gone.states.len(), 10);
}

#[test]
fn the_adjacent_cycles_follow_each_other_in_the_captures() {
    let number = |name: &str| {
        let sprint = read_cycle(name, Which::Active).0.unwrap();
        let cycle = sprint.cycle.unwrap();
        (cycle.number, cycle.starts_at)
    };
    let (prev, prev_start) = number("cycle_previous.json");
    let (now, now_start) = number("cycle_current.json");
    let (next, next_start) = number("cycle_next.json");
    assert_eq!([prev + 1, now + 1], [now, next]);
    assert!(prev_start < now_start && now_start < next_start);
}

#[test]
fn another_page_of_a_numbered_cycle_is_refused() {
    let mut paged = json_of("cycle_previous.json");
    paged["data"]["cycles"]["nodes"][0]["issues"]["pageInfo"] = json!({"hasNextPage": true});
    let server = serve(vec![(200, fixture("team_states.json")), reply(&paged)]);
    let got = fetch_cycle(&client(&server.endpoint), Some("ENG"), Which::Number(75));
    server.finish();
    assert!(matches!(got, Err(Error::TooManyPages)));
}

fn teams_of(reply: (u16, Vec<u8>)) -> (Result<Vec<Team>>, Vec<String>) {
    let server = serve(vec![reply]);
    let got = fetch_viewer_teams(&client(&server.endpoint));
    (got, server.finish())
}

#[test]
fn the_viewers_teams_are_read_from_the_capture() {
    let (got, seen) = teams_of((200, fixture("viewer_teams.json")));
    let teams = got.unwrap();
    assert_eq!(
        teams,
        [Team {
            key: "ENG".into(),
            name: "Acme Engineering".into()
        }]
    );
    let ask = body(&seen[0]);
    assert!(ask["query"].as_str().unwrap().contains("viewer"));
    assert!(ask["query"].as_str().unwrap().contains("teams(first: 50)"));
    assert_eq!(ask["variables"], json!({}));
}

#[test]
fn several_teams_keep_linears_order() {
    let mut two = json_of("viewer_teams.json");
    let nodes = two["data"]["viewer"]["teams"]["nodes"]
        .as_array_mut()
        .unwrap();
    let mut second = nodes[0].clone();
    second["key"] = json!("OPS");
    second["name"] = json!("Acme Operations");
    nodes.push(second);
    let keys: Vec<String> = teams_of(reply(&two))
        .0
        .unwrap()
        .into_iter()
        .map(|t| t.key)
        .collect();
    assert_eq!(keys, ["ENG", "OPS"]);
}

#[test]
fn the_team_list_reports_a_rejected_key_without_it() {
    let (got, _) = teams_of((401, fixture("unauthorized.json")));
    let err = got.unwrap_err();
    assert!(matches!(err, Error::Client(client::Error::Unauthorized)));
    assert!(!err.to_string().contains("lin_api_test"));
}

#[test]
fn a_rate_limited_read_is_retried_without_a_real_wait() {
    let server = serve(vec![(429, b"{}".to_vec()), (200, fixture("labels.json"))]);
    let labels = fetch_labels(&client(&server.endpoint)).unwrap();
    assert_eq!(labels.len(), 50);
    assert_eq!(server.finish().len(), 2);
}
