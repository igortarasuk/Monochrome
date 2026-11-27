use mono_agents::harness::Usage;

use super::*;

fn usage(id: &str, request: &str, output: Option<u64>) -> SessionEvent {
    SessionEvent::Usage(Box::new(Usage {
        message_id: id.into(),
        request_id: Some(request.into()),
        model: None,
        input: 2,
        cache_read: 1000,
        cache_write: 500,
        output,
        at: None,
    }))
}

fn ended(t: &mut Transcript) {
    t.push(SessionEvent::Done {
        success: true,
        text: String::new(),
    });
}

fn seen(n: usize) -> Gate {
    Gate::Seen {
        masked: (0..n).map(|i| format!("token · ****{i}")).collect(),
        body: "user:\nDATABASE_URL=****".into(),
    }
}

#[test]
fn a_turns_requests_are_one_row_and_an_output_fills_in() {
    let mut t = Transcript::default();
    t.push(usage("m1", "req_1", None));
    t.push(usage("m1", "req_1", Some(485)));
    assert_eq!(t.len(), 1, "one entry per message id");
    assert!(
        laid(&t, 80).rows.is_empty(),
        "no turn row while the turn goes on"
    );
    ended(&mut t);
    let l = laid(&t, 80);
    assert_eq!(
        row_text(&l, 0),
        format!("▸ {}: 1 request · 1.5k ctx · cache 66%", gate::TURN)
    );
    t.push(usage("m2", "req_2", None));
    assert_eq!(t.pending_gates(), ["req_1", "req_2"]);
    let l = laid(&t, 80);
    assert_eq!(l.rows.len(), 1, "still one row");
    assert!(row_text(&l, 0).contains("2 requests"));
    assert!(t.toggle_run(0));
    let l = laid(&t, 80);
    assert_eq!(
        [row_text(&l, 1), row_text(&l, 2)],
        [
            "▸ #1 · 1.5k in · 1.0k cached · 485 out".to_owned(),
            "▸ #2 · 1.5k in · 1.0k cached".to_owned(),
        ]
    );
    assert_eq!(l.depth_of(1), 1, "listed under the turn row");
}

#[test]
fn a_subagents_usage_is_no_row() {
    let mut t = Transcript::default();
    t.push(SessionEvent::under(Some("a"), usage("m1", "req_1", None)));
    assert!(t.pending_gates().is_empty());
}

#[test]
fn opened_a_request_shows_its_masks_then_its_body() {
    let mut t = Transcript::default();
    t.push(usage("m1", "req_1", None));
    ended(&mut t);
    assert!(t.toggle_run(0) && t.toggle(0));
    assert!(texts(&laid(&t, 80)).contains(&gate::PENDING.to_owned()));
    assert!(t.set_gate("req_1", seen(1)));
    assert!(!t.set_gate("req_9", Gate::Missing), "no such request");
    let l = laid(&t, 80);
    let shown = texts(&l);
    assert_eq!(
        &shown[1..],
        ["masked: token · ****0", "user:", "DATABASE_URL=****"]
    );
    assert!(row_text(&l, 0).ends_with("· 1 masked"));
    assert!(row_text(&l, 1).ends_with("· 1 masked"));
    assert!(t.pending_gates().is_empty());
    assert!(t.set_gate("req_1", Gate::Missing));
    assert!(texts(&laid(&t, 80)).contains(&gate::MISSING.to_owned()));
}

#[test]
fn the_turn_row_under_the_answer_counts_the_masks_of_its_requests() {
    let mut t = Transcript::default();
    t.sent("go".into());
    t.push(usage("m1", "req_1", None));
    t.push(call("a", "Bash", r#"{"command":"cat .env"}"#));
    t.push(result("a", "x", false));
    t.push(usage("m2", "req_2", None));
    t.push(call("b", "Bash", r#"{"command":"ls"}"#));
    t.push(result("b", "y", false));
    t.push(usage("m3", "req_3", None));
    t.push(SessionEvent::Text { text: "ok".into() });
    t.set_gate("req_2", seen(2));
    t.sent("next".into());
    assert!(t.toggle_run(2));
    let l = laid(&t, 80);
    let all: Vec<String> = (0..l.rows.len()).map(|r| row_text(&l, r)).collect();
    let work = all.iter().position(|s| s.contains("Bash  ls  ✓")).unwrap();
    let answer = all.iter().position(|s| s == "ok").unwrap();
    let turn = all.iter().position(|s| s.contains(gate::TURN)).unwrap();
    let next = all.iter().position(|s| s == "next").unwrap();
    assert!(work < answer && answer < turn && turn < next, "{all:?}");
    assert!(all[turn].contains("3 requests") && all[turn].ends_with("· 2 masked"));
    assert!(!all[work].contains("masked"), "the turn row says it once");
}

#[test]
fn an_unread_request_says_why_in_red() {
    let mut t = Transcript::default();
    t.push(usage("m1", "req_1", None));
    ended(&mut t);
    t.set_gate("req_1", Gate::Unread("disk I/O error".into()));
    assert!(t.toggle_run(0) && t.toggle(0));
    let l = laid(&t, 80);
    let why = format!("{}: disk I/O error", gate::UNREAD);
    assert!(l.rows.iter().any(|r| matches!(
        r,
        Row::Line { text, tone: Tone::Error, .. } if *text == why
    )));
}
