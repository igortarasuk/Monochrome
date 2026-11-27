use std::sync::Arc;

use mono_agents::audit::AuditStore;
use mono_agents::audit::sources::{Context, SessionAudit};
use mono_agents::harness::claude::Turns;

use super::*;

const CAPTURED: &str = include_str!("../../../../../../tests/fixtures/claude/subagents.jsonl");

fn captured_trace() -> Trace {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    let ctx = Context {
        session: Some("s-1".into()),
        ..Context::default()
    };
    let mut audit = SessionAudit::new(store.clone(), ctx);
    let mut turns = Turns::default();
    for e in CAPTURED.lines().filter_map(|l| turns.events(l)).flatten() {
        audit.record(&e);
    }
    store.flush().unwrap();
    build(&store.trace("s-1").unwrap())
}

fn row(id: i64, ms: i64, kind: &str, subject: &str, outcome: &str) -> TraceRow {
    let at = OffsetDateTime::UNIX_EPOCH + time::Duration::milliseconds(ms);
    TraceRow {
        id,
        at: at.format(&Rfc3339).unwrap(),
        kind: kind.into(),
        actor: "agent".into(),
        subject: subject.into(),
        outcome: outcome.into(),
        parent: None,
        tool_use_id: None,
        hits: None,
        model: None,
        tokens: None,
        asked_by: None,
    }
}

#[test]
fn a_subagents_calls_sit_under_its_card_right_after_it() {
    let t = captured_trace();
    let shape: Vec<(usize, Lane, &str)> = t
        .steps
        .iter()
        .map(|s| (s.depth, s.lane, s.name.as_str()))
        .collect();
    let agents = shape.iter().filter(|s| s.1 == Lane::Agent).count();
    assert_eq!(agents, 2, "{shape:?}");
    let bash: Vec<&(usize, Lane, &str)> = shape.iter().filter(|s| s.2 == "Bash").collect();
    assert_eq!(bash.len(), 3, "{shape:?}");
    assert!(bash.iter().all(|s| s.0 == 1), "{shape:?}");
    for (ix, s) in shape.iter().enumerate() {
        if s.0 == 1 {
            let owner = shape[..ix].iter().rposition(|p| p.0 == 0).unwrap();
            assert_eq!(shape[owner].1, Lane::Agent, "{shape:?}");
        }
    }
    assert_eq!(t.totals.tool_calls, 5);
    assert_eq!(t.totals.model_calls, 0);
    assert!(
        t.steps.iter().all(|s| !s.open && !s.failed),
        "{:?}",
        t.steps
    );
}

#[test]
fn a_model_call_spans_request_to_answer_and_carries_its_tokens() {
    let mut answer = row(2, 3500, "response", "200 msg_1", "status:200");
    answer.parent = Some(1);
    answer.model = Some("claude-fable-5-1".into());
    answer.tokens = Some(1200);
    answer.hits = Some(2);
    let mut call = row(3, 4000, "tool_call", "Bash", "allowed");
    call.asked_by = Some(2);
    let mut result = row(4, 5000, "tool_result", "toolu_1", "error");
    result.parent = Some(3);
    let late = row(5, 9000, "request", "POST /v1/messages", "allowed");
    let t = build(&[
        row(1, 0, "request", "POST /v1/messages", "allowed"),
        answer,
        call,
        result,
        late,
    ]);
    let model = &t.steps[0];
    assert_eq!((model.lane, model.name.as_str()), (Lane::Model, "Fable"));
    assert_eq!((model.from, model.to), (0.0, 3.5));
    assert_eq!(
        (model.tokens, model.hits, model.open),
        (Some(1200), 2, false)
    );
    let bash = &t.steps[1];
    assert!(bash.failed);
    assert_eq!((bash.from, bash.to), (4.0, 5.0));
    let open = &t.steps[2];
    assert!(open.open && (open.from, open.to) == (9.0, 9.0));
    assert_eq!(
        t.totals,
        Totals {
            seconds: 9.0,
            tokens: 1200,
            model_calls: 2,
            tool_calls: 1,
            hits: 2,
            errors: 1,
        }
    );
}

#[test]
fn a_failed_answer_is_an_error_and_a_model_without_answer_is_named_plainly() {
    let mut answer = row(2, 100, "response", "no response", "error");
    answer.parent = Some(1);
    let t = build(&[row(1, 0, "request", "POST /v1/messages", "allowed"), answer]);
    assert!(t.steps[0].failed);
    assert_eq!(t.steps[0].name, "Model");
}

#[test]
fn nothing_read_is_an_empty_trace() {
    assert_eq!(build(&[]), Trace::default());
    let text = row(1, 0, "text", "text", "allowed");
    assert!(build(&[text]).steps.is_empty());
}

#[test]
fn a_model_name_is_its_family() {
    assert_eq!(short_model("claude-fable-5-1"), "Fable");
    assert_eq!(short_model("claude-opus-5-5"), "Opus");
    assert_eq!(short_model("gpt"), "Gpt");
    assert_eq!(short_model(""), "Model");
}
