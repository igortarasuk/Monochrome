use super::*;
use crate::linear::client::Secret;
use crate::linear::testserver::{fixture, serve};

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

fn viewer_json() -> Value {
    serde_json::from_slice(&fixture("viewer_issues.json")).unwrap()
}

fn window_json() -> Value {
    let mut v: Value = serde_json::from_slice(&fixture("viewer_issues_window.json")).unwrap();
    v["data"]["viewer"]["assignedIssues"]["pageInfo"] =
        json!({"hasNextPage": false, "endCursor": null});
    v
}

fn node<'a>(v: &'a mut Value, identifier: &str) -> &'a mut Value {
    v["data"]["viewer"]["assignedIssues"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["identifier"] == identifier)
        .unwrap()
}

fn reply(v: &Value) -> (u16, Vec<u8>) {
    (200, serde_json::to_vec(v).unwrap())
}

fn pull_with(store: &Store, v: &Value) -> PullReport {
    let server = serve(vec![reply(v)]);
    let report = pull(store, &client(&server.endpoint)).unwrap();
    server.finish();
    report
}

fn by_identifier(store: &Store, identifier: &str) -> Task {
    tasks::list(store.conn())
        .unwrap()
        .into_iter()
        .find(|t| identifier_of(t) == Some(identifier))
        .unwrap()
}

fn set_state(v: &mut Value, identifier: &str, name: &str, kind: &str) {
    node(v, identifier)["state"] = json!({"id": "s", "name": name, "type": kind});
}

fn body_of(request: &str) -> Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

fn linear_task(stage: Stage) -> Task {
    Task {
        id: TaskId::new(),
        parent: None,
        source: TaskSource::Linear {
            identifier: "ENG-1".into(),
            url: "https://example.com/ENG-1".into(),
        },
        title: "t".into(),
        purpose: String::new(),
        stage,
        tags: vec![],
        blocked_by: vec![],
    }
}

fn local_task(title: &str) -> Task {
    Task {
        source: TaskSource::Local,
        title: title.into(),
        ..linear_task(Stage::Todo)
    }
}

#[test]
fn the_pull_asks_for_open_and_recently_closed_issues() {
    let store = Store::open_in_memory().unwrap();
    let server = serve(vec![reply(&viewer_json())]);
    pull(&store, &client(&server.endpoint)).unwrap();
    let query = body_of(&server.finish()[0])["query"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(query.contains(r#"filter: { or: [ { state: { type: { nin: ["completed","canceled"] } } }, { completedAt: { gt: "-P2W" } }, { canceledAt: { gt: "-P2W" } } ] }"#), "{query}");
}

#[test]
fn a_pull_inserts_issues_links_parents_and_tags_the_canceled() {
    let store = Store::open_in_memory().unwrap();
    let report = pull_with(&store, &viewer_json());
    assert_eq!(
        report,
        PullReport {
            inserted: 6,
            updated: 0,
            canceled: 3,
            unchanged: 0
        }
    );
    assert_eq!(tasks::list(store.conn()).unwrap().len(), 9);
    let child = by_identifier(&store, "ENG-18");
    let parent = by_identifier(&store, "ENG-19");
    assert_eq!(
        child.parent,
        Some(parent.id),
        "parent listed after the child"
    );
    assert_eq!(parent.parent, None, "ENG-29 is not in the store");
    let dup = by_identifier(&store, "ENG-24");
    assert_eq!(dup.parent, None);
    assert!(dup.tags.contains(&"canceled".to_owned()));
    assert_eq!(by_identifier(&store, "ENG-1").stage, Stage::Doing);
}

#[test]
fn completed_children_arrive_as_merged_under_their_parent() {
    let store = Store::open_in_memory().unwrap();
    let report = pull_with(&store, &window_json());
    assert_eq!(report.inserted, 20);
    let parent = by_identifier(&store, "ENG-1");
    assert_eq!(parent.stage, Stage::Doing);
    for identifier in ["ENG-2", "ENG-9", "ENG-12"] {
        let child = by_identifier(&store, identifier);
        assert_eq!(
            (child.stage, child.parent),
            (Stage::Merged, Some(parent.id))
        );
    }
    let loose = by_identifier(&store, "ENG-33");
    assert_eq!((loose.stage, loose.parent), (Stage::Merged, None));
}

#[test]
fn a_second_pull_changes_nothing() {
    let store = Store::open_in_memory().unwrap();
    pull_with(&store, &viewer_json());
    let before = tasks::list(store.conn()).unwrap();
    let report = pull_with(&store, &viewer_json());
    assert_eq!(
        report,
        PullReport {
            inserted: 0,
            updated: 0,
            canceled: 0,
            unchanged: 9
        }
    );
    assert_eq!(tasks::list(store.conn()).unwrap(), before);
}

#[test]
fn a_title_with_a_hash_or_a_key_is_stored_once_and_unchanged_on_the_next_pull() {
    let tx = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
    let key = "ghp_FAKEfakeFAKEfake0123456789abcdefABCD";
    let store = Store::open_in_memory().unwrap();
    let mut v = viewer_json();
    node(&mut v, "ENG-15")["title"] = json!(format!("Investigate tx {tx}"));
    node(&mut v, "ENG-24")["title"] = json!(format!("Rotate {key} after the leak"));
    pull_with(&store, &v);
    assert_eq!(
        by_identifier(&store, "ENG-15").title,
        format!("Investigate tx {tx}")
    );
    let rotated = by_identifier(&store, "ENG-24").title;
    assert!(
        rotated.starts_with("Rotate ") && !rotated.contains(key),
        "{rotated}"
    );
    let before = tasks::list(store.conn()).unwrap();
    assert_eq!(
        pull_with(&store, &v),
        PullReport {
            inserted: 0,
            updated: 0,
            canceled: 0,
            unchanged: 9
        }
    );
    assert_eq!(tasks::list(store.conn()).unwrap(), before);
}

#[test]
fn a_higher_local_stage_survives_and_local_fields_are_kept() {
    let store = Store::open_in_memory().unwrap();
    pull_with(&store, &viewer_json());
    let mut task = by_identifier(&store, "ENG-16");
    let blocker = by_identifier(&store, "ENG-15").id;
    task.stage = Stage::Review;
    task.purpose = "mine".into();
    task.blocked_by = vec![blocker];
    tasks::update(store.conn(), &task).unwrap();
    let mut v = viewer_json();
    node(&mut v, "ENG-16")["title"] = json!("Renamed upstream");
    let report = pull_with(&store, &v);
    assert_eq!(
        report,
        PullReport {
            inserted: 0,
            updated: 1,
            canceled: 0,
            unchanged: 8
        }
    );
    let got = by_identifier(&store, "ENG-16");
    assert_eq!(got.title, "Renamed upstream");
    assert_eq!((got.stage, got.purpose.as_str()), (Stage::Review, "mine"));
    assert_eq!(got.blocked_by, [blocker]);
}

#[test]
fn a_newly_canceled_issue_is_tagged_and_its_children_become_roots() {
    let store = Store::open_in_memory().unwrap();
    pull_with(&store, &viewer_json());
    let local = Task {
        parent: Some(by_identifier(&store, "ENG-19").id),
        ..local_task("local child")
    };
    tasks::insert(store.conn(), &local).unwrap();
    let mut v = viewer_json();
    set_state(&mut v, "ENG-19", "Canceled", "canceled");
    let report = pull_with(&store, &v);
    assert_eq!(
        report,
        PullReport {
            inserted: 0,
            updated: 1,
            canceled: 1,
            unchanged: 7
        }
    );
    let gone = by_identifier(&store, "ENG-19");
    assert!(gone.tags.contains(&"canceled".to_owned()));
    assert_eq!(by_identifier(&store, "ENG-18").parent, None);
    assert_eq!(
        tasks::get(store.conn(), local.id).unwrap().unwrap().parent,
        None
    );
    set_state(&mut v, "ENG-19", "Backlog", "backlog");
    pull_with(&store, &v);
    assert!(
        !by_identifier(&store, "ENG-19")
            .tags
            .contains(&"canceled".to_owned())
    );
}

#[test]
fn swapped_parents_reparent_without_a_cycle() {
    let store = Store::open_in_memory().unwrap();
    pull_with(&store, &window_json());
    let (one, two) = (
        by_identifier(&store, "ENG-1").id,
        by_identifier(&store, "ENG-2").id,
    );
    assert_eq!(by_identifier(&store, "ENG-2").parent, Some(one));
    let mut v = window_json();
    node(&mut v, "ENG-1")["parent"] = json!({"id": "x", "identifier": "ENG-2"});
    node(&mut v, "ENG-2")["parent"] = Value::Null;
    pull_with(&store, &v);
    assert_eq!(by_identifier(&store, "ENG-1").parent, Some(two));
    assert_eq!(by_identifier(&store, "ENG-2").parent, None);
}

#[test]
fn a_local_parent_is_kept_but_a_linear_parent_follows_linear() {
    let store = Store::open_in_memory().unwrap();
    pull_with(&store, &window_json());
    let local = local_task("mine");
    tasks::insert(store.conn(), &local).unwrap();
    let mut a = by_identifier(&store, "ENG-15");
    a.parent = Some(local.id);
    tasks::update(store.conn(), &a).unwrap();
    let mut b = by_identifier(&store, "ENG-16");
    b.parent = Some(by_identifier(&store, "ENG-1").id);
    tasks::update(store.conn(), &b).unwrap();
    pull_with(&store, &window_json());
    assert_eq!(by_identifier(&store, "ENG-15").parent, Some(local.id));
    assert_eq!(by_identifier(&store, "ENG-16").parent, None);
}

#[test]
fn a_parent_in_the_store_but_not_in_this_pull_is_still_linked() {
    let store = Store::open_in_memory().unwrap();
    pull_with(&store, &viewer_json());
    let mut v = viewer_json();
    let only = node(&mut v, "ENG-18").clone();
    v["data"]["viewer"]["assignedIssues"]["nodes"] = json!([only]);
    let report = pull_with(&store, &v);
    assert_eq!(
        report,
        PullReport {
            unchanged: 1,
            ..PullReport::default()
        }
    );
    assert_eq!(
        by_identifier(&store, "ENG-18").parent,
        Some(by_identifier(&store, "ENG-19").id)
    );
}

#[test]
fn local_tags_stay_and_a_removed_label_goes_on_the_next_pull() {
    let store = Store::open_in_memory().unwrap();
    pull_with(&store, &viewer_json());
    let mut task = by_identifier(&store, "ENG-15");
    assert_eq!(task.tags, ["General", "Monitoring"]);
    task.tags.push("mine".into());
    tasks::update(store.conn(), &task).unwrap();
    let mut v = viewer_json();
    node(&mut v, "ENG-15")["labels"]["nodes"] =
        json!([{"id": "l", "name": "General"}, {"id": "n", "name": "New"}]);
    pull_with(&store, &v);
    assert_eq!(
        by_identifier(&store, "ENG-15").tags,
        ["General", "mine", "New"]
    );
    let recorded = issue_labels::read(store.conn(), "ENG-15").unwrap();
    assert_eq!(recorded.as_deref(), Some(r#"["General","New"]"#));
}

#[test]
fn unreadable_recorded_labels_count_as_none() {
    let store = Store::open_in_memory().unwrap();
    assert!(previous_labels(&store, "ENG-1").unwrap().is_empty());
    issue_labels::write(store.conn(), "ENG-1", "42").unwrap();
    assert!(previous_labels(&store, "ENG-1").unwrap().is_empty());
}

#[test]
fn pages_are_followed_until_the_last_and_deduplicated() {
    let store = Store::open_in_memory().unwrap();
    let mut first = viewer_json();
    first["data"]["viewer"]["assignedIssues"]["pageInfo"] =
        json!({"hasNextPage": true, "endCursor": "cur-1"});
    let server = serve(vec![reply(&first), reply(&viewer_json())]);
    let report = pull(&store, &client(&server.endpoint)).unwrap();
    let seen = server.finish();
    assert_eq!(report.inserted + report.canceled, 9);
    assert_eq!(body_of(&seen[0])["variables"]["after"], Value::Null);
    assert_eq!(body_of(&seen[1])["variables"]["after"], "cur-1");
}

#[test]
fn more_pages_than_the_cap_is_an_error_and_writes_nothing() {
    let mut more = viewer_json();
    more["data"]["viewer"]["assignedIssues"]["pageInfo"] =
        json!({"hasNextPage": true, "endCursor": "cur"});
    let server = serve(vec![reply(&more), reply(&more)]);
    let err = fetch_issues(&client(&server.endpoint), 2).unwrap_err();
    assert!(matches!(err, Error::TooManyPages));
    assert_eq!(server.finish().len(), 2);
    let none = serve(vec![]);
    assert!(matches!(
        fetch_issues(&client(&none.endpoint), 0),
        Err(Error::TooManyPages)
    ));
    none.finish();
}

#[test]
fn a_next_page_without_a_cursor_is_an_error() {
    let store = Store::open_in_memory().unwrap();
    let mut v = viewer_json();
    v["data"]["viewer"]["assignedIssues"]["pageInfo"] =
        json!({"hasNextPage": true, "endCursor": null});
    let server = serve(vec![reply(&v)]);
    let err = pull(&store, &client(&server.endpoint)).unwrap_err();
    assert!(matches!(err, Error::BadCursor));
    assert!(tasks::list(store.conn()).unwrap().is_empty());
    server.finish();
}

#[test]
fn a_failed_fetch_leaves_the_store_untouched() {
    let store = Store::open_in_memory().unwrap();
    let server = serve(vec![(401, fixture("unauthorized.json"))]);
    let err = pull(&store, &client(&server.endpoint)).unwrap_err();
    assert!(matches!(err, Error::Client(client::Error::Unauthorized)));
    assert!(tasks::list(store.conn()).unwrap().is_empty());
    server.finish();
}

fn states() -> Vec<WorkflowState> {
    let v: Value = serde_json::from_slice(&fixture("issue_team_states.json")).unwrap();
    let data: StatesData = serde_json::from_value(v["data"].clone()).unwrap();
    data.issue.team.states.nodes
}

fn state_id(name: &str) -> String {
    states().into_iter().find(|s| s.name == name).unwrap().id
}

#[test]
fn each_stage_picks_its_workflow_state_from_the_team() {
    let states = states();
    let pick = |stage| pick_state(&states, stage).map(|s| s.name.as_str());
    assert_eq!(pick(Stage::Todo), Some("Todo"));
    assert_eq!(pick(Stage::Doing), Some("In Progress"));
    assert_eq!(
        pick(Stage::Review),
        Some("In Progress"),
        "no review state: Doing"
    );
    for stage in [Stage::Merged, Stage::Deployed, Stage::Verified] {
        assert_eq!(pick(stage), Some("Done"));
    }
}

#[test]
fn a_review_named_state_is_chosen_for_review_and_not_for_doing() {
    let mut states = states();
    states.push(WorkflowState {
        id: "review-id".into(),
        name: "Code Review".into(),
        kind: StateType::Started,
        position: 0.5,
    });
    assert_eq!(pick_state(&states, Stage::Review).unwrap().id, "review-id");
    assert_eq!(
        pick_state(&states, Stage::Doing).unwrap().name,
        "In Progress"
    );
}

#[test]
fn the_mutation_bodies_carry_ids_as_variables() {
    let (query, vars) = update_state_request("issue-uuid", &state_id("Done"));
    assert!(
        query.starts_with("mutation")
            && query.contains("issueUpdate(id: $id, input: { stateId: $stateId })")
    );
    assert_eq!(
        vars,
        json!({"id": "issue-uuid", "stateId": "ac324a27-5216-42e1-b5ec-c17aeee3e039"})
    );
    let (query, vars) = comment_request("issue-uuid", "hello \"x\"");
    assert!(query.contains("commentCreate(input: { issueId: $issueId, body: $body })"));
    assert_eq!(
        vars,
        json!({"issueId": "issue-uuid", "body": "hello \"x\""})
    );
}

#[test]
fn push_stage_sends_one_lookup_and_one_mutation_per_stage() {
    for (stage, state) in [
        (Stage::Todo, "Todo"),
        (Stage::Doing, "In Progress"),
        (Stage::Review, "In Progress"),
        (Stage::Merged, "Done"),
        (Stage::Deployed, "Done"),
        (Stage::Verified, "Done"),
    ] {
        let server = serve(vec![
            (200, fixture("issue_team_states.json")),
            (200, fixture("update_state.json")),
        ]);
        push_stage(&client(&server.endpoint), &linear_task(Stage::Todo), stage).unwrap();
        let seen = server.finish();
        assert_eq!(body_of(&seen[0])["variables"], json!({"id": "ENG-1"}));
        let sent = body_of(&seen[1]);
        assert_eq!(
            sent["variables"]["id"],
            "c9200a85-38f2-44ac-9ac3-14829334e8e5"
        );
        assert_eq!(sent["variables"]["stateId"], state_id(state), "{stage:?}");
    }
}

#[test]
fn push_stage_refuses_a_local_task_before_any_request() {
    let local = Task {
        stage: Stage::Doing,
        ..local_task("x")
    };
    let err = push_stage(&closed_client(), &local, Stage::Doing).unwrap_err();
    assert!(matches!(err, Error::NotLinear));
    assert!(matches!(
        push_comment(&closed_client(), &local, "x"),
        Err(Error::NotLinear)
    ));
}

#[test]
fn a_team_without_the_state_is_an_error_and_a_refusal_is_rejected() {
    let mut v: Value = serde_json::from_slice(&fixture("issue_team_states.json")).unwrap();
    v["data"]["issue"]["team"]["states"]["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|s| s["type"] != "completed");
    let server = serve(vec![reply(&v)]);
    let err = push_stage(
        &client(&server.endpoint),
        &linear_task(Stage::Doing),
        Stage::Merged,
    )
    .unwrap_err();
    assert!(matches!(err, Error::NoState(Stage::Merged)));
    server.finish();

    let refused = br#"{"data":{"issueUpdate":{"success":false}}}"#.to_vec();
    let server = serve(vec![
        (200, fixture("issue_team_states.json")),
        (200, refused),
    ]);
    let err = push_stage(
        &client(&server.endpoint),
        &linear_task(Stage::Doing),
        Stage::Doing,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Rejected));
    server.finish();

    let server = serve(vec![(200, fixture("error_not_found.json"))]);
    let err = push_stage(
        &client(&server.endpoint),
        &linear_task(Stage::Doing),
        Stage::Doing,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Client(client::Error::Graphql(_))));
    server.finish();
}

#[test]
fn push_comment_sends_the_body_for_the_issue_uuid() {
    let ok = br#"{"data":{"commentCreate":{"success":true}}}"#.to_vec();
    let server = serve(vec![(200, fixture("issue.json")), (200, ok)]);
    push_comment(
        &client(&server.endpoint),
        &linear_task(Stage::Doing),
        "done on host 1",
    )
    .unwrap();
    let sent = body_of(&server.finish()[1]);
    assert_eq!(
        sent["variables"],
        json!({"issueId": "c9200a85-38f2-44ac-9ac3-14829334e8e5", "body": "done on host 1"})
    );

    let no = br#"{"data":{"commentCreate":{"success":false}}}"#.to_vec();
    let server = serve(vec![(200, fixture("issue.json")), (200, no)]);
    let err = push_comment(&client(&server.endpoint), &linear_task(Stage::Doing), "x").unwrap_err();
    assert!(matches!(err, Error::Rejected));
    server.finish();
}

#[test]
fn a_comment_is_not_posted_twice_after_a_server_error() {
    let server = serve(vec![
        (200, fixture("issue.json")),
        (502, b"bad gateway".to_vec()),
    ]);
    let err = push_comment(
        &client(&server.endpoint),
        &linear_task(Stage::Doing),
        "once",
    )
    .unwrap_err();
    assert!(
        matches!(err, Error::Client(client::Error::Http(502))),
        "{err:?}"
    );
    assert_eq!(server.finish().len(), 2);
}

#[test]
fn identity_helpers_tell_linear_tasks_and_canceled_ones_apart() {
    let t = linear_task(Stage::Todo);
    assert_eq!(identifier_of(&t), Some("ENG-1"));
    assert!(!is_canceled(&t));
    let c = Task {
        tags: vec!["canceled".into()],
        ..t
    };
    assert!(is_canceled(&c));
    let local = Task {
        tags: vec!["canceled".into()],
        ..local_task("x")
    };
    assert!(identifier_of(&local).is_none() && !is_canceled(&local));
}

#[test]
fn a_rate_limited_pull_is_retried_without_a_real_wait() {
    let store = Store::open_in_memory().unwrap();
    let server = serve(vec![(429, b"{}".to_vec()), reply(&viewer_json())]);
    let report = pull(&store, &client(&server.endpoint)).unwrap();
    assert_eq!(report.inserted + report.canceled, 9);
    assert_eq!(server.finish().len(), 2);
}

#[test]
fn a_title_masked_further_by_a_remask_stays_masked_on_the_next_pull() {
    use mono_core::redact::{Rules, builtin_rules};
    let value = "hunter2-acme-fake";
    let store = Store::open_in_memory().unwrap();
    let mut v = viewer_json();
    node(&mut v, "ENG-15")["title"] = json!(format!("Rotate {value} on node-7"));
    pull_with(&store, &v);
    let values = [("acme".to_owned(), zeroize::Zeroizing::new(value.to_owned()))];
    let rules = Rules::compile(&builtin_rules(), &values).unwrap();
    mono_core::store::remask::all(store.conn(), &rules).unwrap();
    let masked = by_identifier(&store, "ENG-15").title;
    assert!(!masked.contains(value), "{masked}");
    let report = pull_with(&store, &v);
    assert_eq!(report.updated, 0, "{report:?}");
    assert_eq!(by_identifier(&store, "ENG-15").title, masked);
    node(&mut v, "ENG-15")["title"] = json!(format!("Rotate {value} on node-8"));
    pull_with(&store, &v);
    assert!(by_identifier(&store, "ENG-15").title.ends_with("node-8"));
}

#[test]
fn only_runs_of_mask_stars_stand_for_masked_text() {
    for (stored, remote, want) in [
        ("Rotate ******** on x", "Rotate abc on x", true),
        (
            "Rotate **************** on x",
            "Rotate hunter2-acme-fake on x",
            true,
        ),
        ("Rotate ******** on x", "Rotate abc on y", false),
        ("Rotate ******** on x", "Rotate  on x", false),
        ("fix ** markdown", "fix ab markdown", false),
        ("same", "same", false),
    ] {
        assert_eq!(masks_further(stored, remote), want, "{stored} / {remote}");
    }
}
