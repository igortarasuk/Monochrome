use crate::wiring::Trust;
use std::sync::Arc;

use iced::Task;
use mono_agents::audit::AuditStore;
use mono_agents::audit::sources::{Context, SessionAudit};
use mono_agents::harness::claude::Turns;

use super::*;
use crate::pool::Pool;
use crate::testing::{drain, simulator};
use crate::views::audit::model::Msg as M;
use crate::views::audit::shape::Section;

const CAPTURED: &str = include_str!("../../../../../../tests/fixtures/claude/subagents.jsonl");

fn step(from: f64, to: f64) -> Step {
    Step {
        event: 1,
        depth: 0,
        lane: Lane::Tool,
        name: "Bash".into(),
        from,
        to,
        tokens: None,
        hits: 0,
        failed: false,
        open: false,
    }
}

fn settle(v: &mut AuditView, task: Task<Msg>) {
    let mut queue = drain(task);
    while let Some(m) = queue.pop() {
        let (t, _) = v.update(m);
        queue.extend(drain(t));
    }
}

fn captured_page() -> (AuditView, tokio::runtime::Runtime, tempfile::TempDir) {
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
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::audited(Some(store)),
        None,
        mono_core::zone::LocalZone::utc(),
    );
    (v, rt, dir)
}

#[test]
fn spans_read_in_seconds_minutes_and_hours() {
    let cases = [
        (0.0, "0.0s"),
        (3.54, "3.5s"),
        (42.4, "42s"),
        (130.0, "2m 10s"),
        (3725.0, "1h 2m"),
    ];
    for (secs, want) in cases {
        assert_eq!(span_label(secs), want, "{secs}");
    }
}

#[test]
fn tokens_read_whole_then_in_thousands_and_millions() {
    let cases = [
        (950, "950"),
        (1_000, "1K"),
        (12_665, "12.7K"),
        (182_000, "182K"),
        (1_400_000, "1.4M"),
    ];
    for (n, want) in cases {
        assert_eq!(tokens_label(n), want, "{n}");
    }
}

#[test]
fn the_totals_name_the_session_and_leave_out_zero_hits_and_errors() {
    let mut t = Totals {
        seconds: 192.0,
        tokens: 182_000,
        model_calls: 1,
        tool_calls: 23,
        hits: 0,
        errors: 0,
    };
    assert_eq!(
        totals_line("s-1", &t),
        "Session s-1 · 3m 12s · 182K tokens · 1 model call · 23 tool calls"
    );
    t.hits = 5;
    t.errors = 1;
    assert!(totals_line("s-1", &t).ends_with("· 5 masked · 1 error"));
}

#[test]
fn a_step_label_says_running_tokens_masks_and_failure() {
    let mut s = step(1.0, 4.5);
    assert_eq!(step_label(&s), "3.5s");
    s.tokens = Some(1200);
    s.hits = 2;
    s.failed = true;
    assert_eq!(step_label(&s), "3.5s · 1.2K tok · 2 masked · failed");
    s.open = true;
    assert!(step_label(&s).starts_with("running"));
}

#[test]
fn a_bar_sits_at_its_time_and_never_leaves_the_lane() {
    assert_eq!(bar(&step(0.0, 5.0), 10.0, 200.0), (0.0, 100.0));
    assert_eq!(bar(&step(5.0, 5.0), 10.0, 200.0), (100.0, BAR_MIN));
    let (left, width) = bar(&step(9.99, 10.0), 10.0, 200.0);
    assert!(left + width <= 200.0 + 1e-3);
    assert_eq!(bar(&step(0.0, 0.0), 0.0, 200.0), (0.0, BAR_MIN));
    assert_eq!(bar(&step(0.0, 1.0), 1.0, 0.0), (0.0, 0.0));
}

#[test]
fn the_timeline_reads_the_latest_session_and_a_press_opens_the_step() {
    let (mut v, _rt, _dir) = captured_page();
    let (t, _) = v.apply(M::Opened);
    settle(&mut v, t);
    let (t, _) = v.apply(M::Section(Section::Timeline));
    settle(&mut v, t);
    let Some(Ok((session, trace))) = v.model.trace() else {
        panic!("no trace: {:?}", v.model.trace());
    };
    assert_eq!(session, "s-1");
    let bash = trace.steps.iter().find(|s| s.name == "Bash").unwrap().event;
    let mut ui = simulator(v.view(Look::DEFAULT));
    assert!(ui.find("Timeline").is_ok());
    assert!(ui.find("Agent").is_ok());
    assert!(ui.find(totals_line("s-1", &trace.totals).as_str()).is_ok());
    drop(ui);
    let (t, _) = v.apply(M::Press(bash));
    settle(&mut v, t);
    assert_eq!(v.model.selected().map(|s| s.id), Some(bash));
}

#[test]
fn an_empty_archive_says_there_is_no_session_yet() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let mut v = AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::audited(Some(store)),
        None,
        mono_core::zone::LocalZone::utc(),
    );
    let (t, _) = v.apply(M::Section(Section::Timeline));
    settle(&mut v, t);
    assert_eq!(
        v.model.trace(),
        Some(&Err("no session in the archive yet".to_owned()))
    );
}
