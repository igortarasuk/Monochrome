use mono_core::settings::Setting;
use time::macros::datetime;

use super::*;
use crate::testing::put;
use crate::views::board::jobs::tests::{db, fixture, serve, set};
use crate::views::calendar::model::draft::{Draft, Edit};
use crate::views::calendar::model::tests::{NOW, sample_doc};
use mono_agents::linear::connect::NO_KEY;
use time::macros::date;

fn linked(endpoint: &str) -> (tempfile::TempDir, tempfile::TempDir, std::path::PathBuf) {
    let keys = tempfile::tempdir().unwrap();
    let (d, db) = db();
    let key = keys.path().join("key");
    put(&key, "lin_api_test\n");
    set(&db, Setting::LinearEndpoint, endpoint);
    set(&db, Setting::LinearKeyFile, key.to_str().unwrap());
    set(&db, Setting::LinearTeam, "ENG");
    (d, keys, db)
}

#[test]
fn without_a_token_or_key_file_every_job_asks_for_one() {
    let (_d, db) = db();
    let doc = sample_doc();
    assert_eq!(
        fetch(Some(&db), &LocalZone::utc(), NOW, Which::Active).unwrap_err(),
        NO_KEY
    );
    assert_eq!(
        mutate(Some(&db), "id-1", &Op::Due { due: None })
            .unwrap_err()
            .error,
        NO_KEY
    );
    assert_eq!(detail(Some(&db), "id-1").unwrap_err(), NO_KEY);
    assert_eq!(create(Some(&db), &doc, "s", &[]).unwrap_err(), NO_KEY);
}

#[test]
fn a_fetch_reads_team_cycle_and_labels_into_one_snapshot() {
    let (endpoint, server) = serve(vec![
        (200, fixture("team_states.json")),
        (200, fixture("cycle_current.json")),
        (200, fixture("labels.json")),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let now = datetime!(2026-10-16 08:00 UTC);
    let doc = fetch(Some(&db), &LocalZone::utc(), now, Which::Active).unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(seen[0].contains("lin_api_test"));
    assert!(doc.cycle.is_some() && !doc.labels.is_empty() && !doc.issues.is_empty());
    assert_eq!(doc.settings.target, 40);
    assert_eq!(doc.now, now);
}

#[test]
fn a_failed_fetch_is_one_line() {
    let (endpoint, server) = serve(vec![(401, fixture("unauthorized.json"))]);
    let (_d, _k, db) = linked(&endpoint);
    let err = fetch(Some(&db), &LocalZone::utc(), NOW, Which::Active).unwrap_err();
    server.join().unwrap();
    assert!(err.contains("rejected the api key"), "{err}");
}

#[test]
fn a_plan_is_sent_per_item_and_reported_per_row() {
    let made = r#"{"data":{"issueCreate":{"success":true,"issue":{"id":"u1","identifier":"ENG-20","url":"https://example.com/ENG-20"}}}}"#;
    let (endpoint, server) = serve(vec![
        (200, made.into()),
        (
            200,
            r#"{"data":{"issueCreate":{"success":false,"issue":null}}}"#.into(),
        ),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let doc = sample_doc();
    let mut draft = Draft::default();
    for title in ["One", "Two"] {
        let k = draft.add(Some(time::macros::date!(2026 - 10 - 15)));
        for e in [Edit::Title(title.into()), Edit::Description("d".into())] {
            draft.edit(&k, e);
        }
    }
    let items = draft.effective();
    let rows = create(Some(&db), &doc, "s-todo", &items).unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].contains("s-todo") && seen[0].contains("c1") && seen[0].contains("t1"));
    assert_eq!(rows[0].identifier.as_deref(), Some("ENG-20"));
    assert_eq!(rows[0].key, items[0].key);
    assert_eq!(rows[1].error.as_deref(), Some("linear refused the change"));
    assert_eq!(rows[1].title, "Two");
}

#[test]
fn a_plan_without_a_sprint_is_refused_before_any_request() {
    let (_d, _k, db) = linked("http://127.0.0.1:9/graphql");
    let mut doc = sample_doc();
    doc.cycle = None;
    assert_eq!(
        create(Some(&db), &doc, "s", &[]).unwrap_err(),
        "the team has no running sprint"
    );
}

#[test]
fn the_stored_token_is_sent_and_wins_over_the_key_file() {
    let (endpoint, server) = serve(vec![
        (200, fixture("team_states.json")),
        (200, fixture("cycle_current.json")),
        (200, fixture("labels.json")),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let s = Settings::open_at(&db).unwrap();
    s.set_secret(Setting::LinearToken, "lin_api_token").unwrap();
    fetch(Some(&db), &LocalZone::utc(), NOW, Which::Active).unwrap();
    let seen = server.join().unwrap();
    assert!(seen[0].contains("lin_api_token"), "{}", seen[0]);
    assert!(!seen[0].contains("lin_api_test"));
}

#[test]
fn a_token_alone_is_enough_without_a_key_file() {
    let (endpoint, server) = serve(vec![
        (200, fixture("team_states.json")),
        (200, fixture("cycle_current.json")),
        (200, fixture("labels.json")),
    ]);
    let (_d, db) = db();
    set(&db, Setting::LinearEndpoint, &endpoint);
    set(&db, Setting::LinearTeam, "ENG");
    let s = Settings::open_at(&db).unwrap();
    s.set_secret(Setting::LinearToken, "lin_api_token").unwrap();
    assert!(fetch(Some(&db), &LocalZone::utc(), NOW, Which::Active).is_ok());
    server.join().unwrap();
    s.clear_secret(Setting::LinearToken).unwrap();
    assert_eq!(
        fetch(Some(&db), &LocalZone::utc(), NOW, Which::Active).unwrap_err(),
        NO_KEY,
        "cleared: back to the key file, which is not set"
    );
}

#[test]
fn stepping_reads_the_neighbours_from_the_captured_replies() {
    let now = datetime!(2026-10-16 08:00 UTC);
    for (n, reply, issues) in [(75, "cycle_previous.json", 22), (77, "cycle_next.json", 0)] {
        let (endpoint, server) = serve(vec![
            (200, fixture("team_states.json")),
            (200, fixture(reply)),
            (200, fixture("labels.json")),
        ]);
        let (_d, _k, db) = linked(&endpoint);
        let doc = fetch(Some(&db), &LocalZone::utc(), now, Which::Number(n)).unwrap();
        let seen = server.join().unwrap();
        assert!(seen[1].contains(&format!("\"number\":{n}")), "{}", seen[1]);
        assert_eq!(doc.cycle.as_ref().unwrap().number, n);
        assert_eq!(doc.issues.len(), issues);
    }
}

#[test]
fn a_cycle_that_does_not_exist_is_an_empty_snapshot() {
    let (endpoint, server) = serve(vec![
        (200, fixture("team_states.json")),
        (200, fixture("cycle_absent.json")),
        (200, fixture("labels.json")),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let doc = fetch(Some(&db), &LocalZone::utc(), NOW, Which::Number(999)).unwrap();
    server.join().unwrap();
    assert!(doc.cycle.is_none() && doc.issues.is_empty());
}

#[test]
fn the_week_target_is_saved_as_the_setting_and_checked() {
    let (_d, db) = db();
    assert!(save_target(Some(&db), 32).is_ok());
    let s = Settings::open_at(&db).unwrap();
    assert_eq!(LinearSettings::load(&s).unwrap().week_target_hours, 32);
    assert!(save_target(Some(&db), 0).is_err());
    assert!(save_target(Some(&db), 81).is_err());
}

#[test]
fn a_fetch_whose_labels_are_refused_is_one_line() {
    let (endpoint, server) = serve(vec![
        (200, fixture("team_states.json")),
        (200, fixture("cycle_current.json")),
        (401, fixture("unauthorized.json")),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let err = fetch(Some(&db), &LocalZone::utc(), NOW, Which::Active).unwrap_err();
    server.join().unwrap();
    assert!(err.contains("rejected the api key"), "{err}");
}

#[test]
fn a_week_target_the_store_refuses_says_why() {
    let (_d, db) = db();
    save_target(Some(&db), 30).unwrap();
    let store = mono_core::store::Store::open(&db).unwrap();
    store.conn().execute_batch("DROP TABLE setting").unwrap();
    drop(store);
    assert!(save_target(Some(&db), 32).is_err());
}

#[test]
fn a_week_target_that_cannot_be_stored_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let (d, db) = db();
    let blocked = d.path().join("file");
    put(&blocked, "x");
    let err = save_target(Some(&blocked.join("settings.db")), 32).unwrap_err();
    assert!(err.contains("create"), "{err}");
    save_target(Some(&db), 30).unwrap();
    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o444)).unwrap();
    assert!(save_target(Some(&db), 32).is_err());
    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn a_missing_data_directory_never_says_token() {
    let doc = sample_doc();
    let errors = [
        fetch(None, &LocalZone::utc(), NOW, Which::Active).unwrap_err(),
        mutate(None, "id-1", &Op::Due { due: None })
            .unwrap_err()
            .error,
        detail(None, "id-1").unwrap_err(),
        load_hours(None, &[], None).unwrap_err(),
        write_time(None, ("id-1", "ENG-1"), &TimeOp::Plan(None), 0).unwrap_err(),
        create(None, &doc, "s", &[]).unwrap_err(),
        save_target(None, 32).unwrap_err(),
    ];
    for e in errors {
        assert!(e.starts_with("no data directory"), "{e}");
        assert!(!e.contains("token"), "{e}");
    }
}

fn sent(request: &str) -> &str {
    request.split_once("\r\n\r\n").unwrap().1
}

const COMMENTED: &str = r#"{"data":{"commentCreate":{"success":true,"comment":{"id":"c1"}}}}"#;

#[test]
fn every_op_sends_its_mutations_in_order() {
    let (endpoint, server) = serve(vec![
        (200, fixture("update_state.json")),
        (200, fixture("update_due_date.json")),
        (200, fixture("update_labels_add.json")),
        (200, fixture("update_due_date_restore.json")),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let take = Op::TakeInWork {
        started: "s-prog".into(),
        due: Some(date!(2026 - 10 - 23)),
    };
    mutate(Some(&db), "i-1", &take).unwrap();
    let labels = Op::Labels {
        ids: vec!["l1".into(), "l2".into()],
    };
    mutate(Some(&db), "i-1", &labels).unwrap();
    mutate(Some(&db), "i-1", &Op::Due { due: None }).unwrap();
    let seen = server.join().unwrap();
    assert!(
        sent(&seen[0]).contains(r#""stateId":"s-prog""#),
        "{}",
        seen[0]
    );
    assert!(sent(&seen[1]).contains(r#""dueDate":"2026-10-23""#));
    assert!(sent(&seen[2]).contains(r#""labelIds":["l1","l2"]"#));
    assert!(sent(&seen[3]).contains(r#""dueDate":null"#));
}

#[test]
fn closing_starts_comments_then_finishes_and_stops_at_a_failure() {
    let (endpoint, server) = serve(vec![
        (200, fixture("update_state.json")),
        (200, COMMENTED.into()),
        (200, fixture("update_state.json")),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let close = Op::Close {
        started: Some("s-prog".into()),
        done: "s-done".into(),
        comment: "shipped".into(),
        from: 0,
    };
    mutate(Some(&db), "i-1", &close).unwrap();
    let seen = server.join().unwrap();
    assert!(sent(&seen[0]).contains(r#""stateId":"s-prog""#));
    assert!(sent(&seen[1]).contains(r#""body":"shipped""#));
    assert!(sent(&seen[2]).contains(r#""stateId":"s-done""#));
    let refused = r#"{"data":{"commentCreate":{"success":false,"comment":null}}}"#;
    let (endpoint, server) = serve(vec![(200, refused.into())]);
    let (_d, _k, db) = linked(&endpoint);
    let started_already = Op::Close {
        started: None,
        done: "s-done".into(),
        comment: "shipped".into(),
        from: 0,
    };
    let err = mutate(Some(&db), "i-1", &started_already).unwrap_err();
    assert_eq!(server.join().unwrap().len(), 1);
    assert_eq!(
        err,
        Failed {
            done: 1,
            error: "linear refused the change".into()
        },
        "the start was skipped and counts as done"
    );
}

#[test]
fn a_resumed_close_skips_the_steps_already_done() {
    let (endpoint, server) = serve(vec![(200, fixture("update_state.json"))]);
    let (_d, _k, db) = linked(&endpoint);
    let resume = Op::Close {
        started: Some("s-prog".into()),
        done: "s-done".into(),
        comment: "shipped".into(),
        from: 2,
    };
    mutate(Some(&db), "i-1", &resume).unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen.len(), 1, "only the last step is sent");
    assert!(sent(&seen[0]).contains(r#""stateId":"s-done""#));
    let failed = r#"{"data":{"issueUpdate":{"success":false,"issue":null}}}"#;
    let (endpoint, server) = serve(vec![
        (200, fixture("update_state.json")),
        (200, failed.into()),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let take = Op::TakeInWork {
        started: "s-prog".into(),
        due: Some(date!(2026 - 10 - 23)),
    };
    let err = mutate(Some(&db), "i-1", &take).unwrap_err();
    server.join().unwrap();
    assert_eq!(err.done, 1);
    assert_eq!(
        take.failure(&err),
        "linear refused the change (already done: moved to In Progress)"
    );
}

#[test]
fn a_state_a_comment_and_a_reply_are_one_request_each() {
    let (endpoint, server) = serve(vec![
        (200, fixture("update_state.json")),
        (200, COMMENTED.into()),
    ]);
    let (_d, _k, db) = linked(&endpoint);
    let state = Op::State {
        state_id: "s-prog".into(),
    };
    mutate(Some(&db), "i-1", &state).unwrap();
    let reply = Op::Comment {
        body: "yes".into(),
        parent: Some("c0".into()),
    };
    mutate(Some(&db), "i-1", &reply).unwrap();
    let seen = server.join().unwrap();
    assert!(sent(&seen[1]).contains(r#""parentId":"c0""#));
    let none = Op::Labels { ids: Vec::new() };
    let (_d2, _k2, db2) = linked("http://127.0.0.1:9/graphql");
    assert_eq!(
        mutate(Some(&db2), "i-1", &none).unwrap_err().error,
        "Keep at least one label"
    );
}

#[test]
fn the_detail_reads_the_captured_issue_and_parses_its_body() {
    let (endpoint, server) = serve(vec![(200, fixture("issue.json"))]);
    let (_d, _k, db) = linked(&endpoint);
    let got = detail(Some(&db), "ENG-1").unwrap();
    server.join().unwrap();
    assert_eq!(got.detail.comments.len(), 2);
    assert!(!got.markdown.as_ref().unwrap().blocks.is_empty());
}

#[test]
fn time_is_written_and_read_back_from_the_store() {
    let (_d, db) = db();
    let one = ("id-1", "ENG-1");
    write_time(Some(&db), one, &TimeOp::Plan(Some(3.5)), 1).unwrap();
    let log = TimeOp::Log {
        day: date!(2026 - 10 - 13),
        hours: 1.5,
        note: "fix".into(),
    };
    write_time(Some(&db), one, &log, 2).unwrap();
    write_time(Some(&db), ("id-2", "ENG-2"), &log, 3).unwrap();
    let ids = ["id-1".to_owned()];
    let week = Some((date!(2026 - 10 - 12), date!(2026 - 10 - 16)));
    let h = load_hours(Some(&db), &ids, week).unwrap();
    assert!((h.plans["id-1"] - 3.5).abs() < 1e-9);
    assert_eq!(h.entries.len(), 1);
    assert!((h.spent_by_day[&date!(2026 - 10 - 13)] - 3.0).abs() < 1e-9);
    let entry = h.entries[0].id;
    write_time(Some(&db), one, &TimeOp::Delete(entry), 4).unwrap();
    write_time(Some(&db), one, &TimeOp::Plan(None), 5).unwrap();
    let h = load_hours(Some(&db), &ids, None).unwrap();
    assert!(h.plans.is_empty() && h.entries.is_empty() && h.spent_by_day.is_empty());
}

#[test]
fn a_broken_store_is_an_error_for_hours_and_time() {
    let (_d, db) = db();
    load_hours(Some(&db), &[], None).unwrap();
    let store = mono_core::store::Store::open(&db).unwrap();
    store
        .conn()
        .execute_batch("DROP TABLE planning_plans; DROP TABLE planning_time_entries")
        .unwrap();
    drop(store);
    let week = Some((date!(2026 - 10 - 12), date!(2026 - 10 - 16)));
    assert!(load_hours(Some(&db), &["i".to_owned()], week).is_err());
    assert!(load_hours(Some(&db), &["i".to_owned()], None).is_err());
    assert!(write_time(Some(&db), ("i", "ENG-1"), &TimeOp::Plan(None), 0).is_err());
}

#[test]
fn milliseconds_count_from_the_epoch() {
    assert_eq!(millis(datetime!(1970-01-01 00:00:01 UTC)), 1000);
}

#[test]
fn a_detail_the_server_refuses_is_one_line() {
    let (endpoint, server) = serve(vec![(401, fixture("unauthorized.json"))]);
    let (_d, _k, db) = linked(&endpoint);
    let err = detail(Some(&db), "ENG-1").unwrap_err();
    server.join().unwrap();
    assert!(err.contains("rejected the api key"), "{err}");
}
