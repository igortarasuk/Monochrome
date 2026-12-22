use std::time::Duration;

use super::super::agent::Cmd;
use super::super::grid::Exit;
use super::super::term::Note;
use super::about::ABOUT_MAX;
use super::approval::{ARM, CARD_CHARS, CARD_LINES, DENY_MESSAGE, SUGGEST_CHARS, suggestion_text};
use super::*;
use crate::kit::activity::Mark;
use crate::views::session::agent::Out;
use crate::views::session::grid::{Cells, GridSnap};
use crate::views::session::term::TermHandle;
use crate::views::session::transcript::{Gate, Laid};
use mono_agents::harness::{Permission, PermissionAsk};
use std::time::Instant;

fn model() -> SessionModel {
    SessionModel::new("acme", "zsh")
}

fn frame(exited: Option<Exit>) -> Arc<GridSnap> {
    Arc::new(GridSnap {
        cols: 4,
        rows: 2,
        exited,
        ..GridSnap::default()
    })
}

fn running() -> (
    SessionModel,
    TabId,
    tokio::sync::mpsc::UnboundedReceiver<Cmd>,
) {
    let mut m = model();
    let Effect::StartAgent { id, resolve } = m.start_agent("claude", true) else {
        panic!("an agent start");
    };
    assert!(resolve);
    let (link, rx) = AgentLink::new();
    let header = Header {
        task: Some("ENG-1 Fix".into()),
        workstream: Some("feat".into()),
        started: Some(Instant::now()),
        ..Header::default()
    };
    assert_eq!(m.agent_ready(id, link, header, None), Some(1));
    (m, id, rx)
}

fn event(e: SessionEvent) -> Out {
    Out::Event(e)
}

#[test]
fn a_new_shell_is_titled_active_focused_and_started() {
    let mut m = model();
    let Effect::StartShell(id) = m.new_shell() else {
        panic!("a shell start");
    };
    let t = m.active_tab().unwrap();
    assert_eq!(t.title, "acme — zsh");
    assert_eq!(m.focus, Focus::Terminal(id));
    assert_eq!(m.focused_shell(), None, "nothing drawn yet");
    m.frame(id, frame(None));
    assert_eq!(m.focused_shell(), Some(id));
    m.rename("widget");
    m.new_shell();
    assert_eq!(m.active_tab().unwrap().title, "widget — zsh");
}

#[test]
fn a_ready_shell_takes_keys_and_sizes_once_each() {
    let mut m = model();
    m.new_shell();
    let id = m.active.unwrap();
    let (h, rx) = TermHandle::probe();
    assert!(m.shell_ready(id, Arc::new(h)));
    m.key(id, b"ls\r".to_vec());
    let c = Cells { cols: 9, rows: 3 };
    m.resize(id, c);
    m.resize(id, c);
    let got: Vec<Note> = rx.try_iter().collect();
    assert_eq!(got, [Note::Input(b"ls\r".to_vec()), Note::Resize(c)]);
    assert!(!m.shell_ready(99, Arc::new(TermHandle::probe().0)));
    m.key(99, vec![1]);
    m.resize(99, c);
}

#[test]
fn a_shell_without_a_handle_keeps_no_size() {
    let mut m = model();
    m.new_shell();
    let id = m.active.unwrap();
    m.resize(id, Cells { cols: 9, rows: 3 });
    let Kind::Shell(s) = &m.tab(id).unwrap().kind else {
        panic!()
    };
    assert_eq!(s.size, None);
}

#[test]
fn a_failed_shell_says_why_and_stays() {
    let mut m = model();
    m.new_shell();
    let id = m.active.unwrap();
    m.shell_failed(id, "no shell".into());
    assert!(m.frames_ended(id).is_empty());
    let Kind::Shell(s) = &m.tab(id).unwrap().kind else {
        panic!()
    };
    assert_eq!(s.error.as_deref(), Some("no shell"));
}

#[test]
fn frames_draw_and_an_exited_shell_closes_its_tab() {
    let mut m = model();
    m.new_shell();
    let id = m.active.unwrap();
    let (h, rx) = TermHandle::probe();
    m.shell_ready(id, Arc::new(h));
    assert!(m.frame(id, frame(None)).is_empty());
    assert!(m.tab(id).is_some());
    assert!(m.frame(77, frame(None)).is_empty());
    m.frame(id, frame(Some(Exit(Some(0)))));
    assert!(m.tab(id).is_none());
    assert_eq!(m.active, None);
    assert!(rx.try_iter().any(|n| n == Note::Shutdown), "killed");
    m.new_shell();
    let id = m.active.unwrap();
    m.frames_ended(id);
    assert!(m.tabs.is_empty());
}

#[test]
fn close_picks_a_neighbour() {
    let mut m = model();
    m.new_shell();
    m.new_shell();
    m.new_shell();
    let ids: Vec<TabId> = m.tabs.iter().map(|t| t.id).collect();
    m.select(ids[1]);
    m.close(ids[1]);
    assert_eq!(m.active, Some(ids[2]));
    m.close(ids[2]);
    assert_eq!(m.active, Some(ids[0]));
    assert!(m.close(12345).is_empty());
    m.zoom();
    assert!(m.zoomed);
    m.close(ids[0]);
    assert!(!m.zoomed, "nothing left to zoom");
    m.select(4242);
    assert_eq!(m.active, None);
}

#[test]
fn split_shows_a_second_tab_or_opens_one() {
    let mut m = model();
    let fx = m.split(Axis::Row);
    assert!(matches!(fx[..], [Effect::StartShell(_)]));
    let first = m.active.unwrap();
    let fx = m.split(Axis::Column);
    assert!(matches!(fx[..], [Effect::StartShell(_)]));
    let (axis, second) = m.split.unwrap();
    assert_eq!((axis, m.active), (Axis::Column, Some(first)));
    assert!(m.shown(first) && m.shown(second));
    m.unsplit();
    assert!(m.split.is_none());
    m.split(Axis::Row);
    assert_eq!(m.split, Some((Axis::Row, second)), "no new shell");
    m.select(second);
    assert_eq!(m.split, Some((Axis::Row, second)), "the split stays");
    assert_eq!(m.active, Some(first));
    assert!(m.second);
    m.select(first);
    assert!(!m.second && m.split.is_some());
    m.close(first);
    assert!(m.split.is_none());
    m.new_shell();
    m.split(Axis::Row);
    let (_, other) = m.split.unwrap();
    m.close(m.active.unwrap());
    assert_eq!(m.active, Some(other), "the split's other tab stays");
}

#[test]
fn a_tab_picked_in_a_split_fills_the_selected_pane() {
    let mut m = model();
    m.new_shell();
    m.new_shell();
    m.new_shell();
    let ids: Vec<TabId> = m.tabs.iter().map(|t| t.id).collect();
    m.select(ids[0]);
    m.split(Axis::Row);
    assert_eq!(m.split, Some((Axis::Row, ids[1])));
    m.select(ids[2]);
    assert_eq!(m.active, Some(ids[2]), "the first pane takes it");
    assert_eq!(m.split, Some((Axis::Row, ids[1])));
    m.set_focus(Focus::Terminal(ids[1]));
    assert!(m.second, "focus moves the selection to the second pane");
    m.select(ids[0]);
    assert_eq!(
        m.split,
        Some((Axis::Row, ids[0])),
        "the second pane takes it"
    );
    assert_eq!(m.active, Some(ids[2]));
}

#[test]
fn zoom_needs_a_tab_and_toggles() {
    let mut m = model();
    m.zoom();
    assert!(!m.zoomed);
    m.new_shell();
    m.zoom();
    assert!(m.zoomed);
    m.zoom();
    assert!(!m.zoomed);
}

#[test]
fn focus_counts_only_a_shown_shell() {
    let mut m = model();
    m.new_shell();
    let a = m.active.unwrap();
    m.frame(a, frame(None));
    m.new_shell();
    m.set_focus(Focus::Terminal(a));
    assert_eq!(m.focused_shell(), None, "not on the page");
    m.set_focus(Focus::Terminal(4242));
    assert_eq!(m.focused_shell(), None, "no such tab");
    m.set_focus(Focus::Composer);
    assert_eq!(m.focused_shell(), None);
    m.close(m.active.unwrap());
    m.set_focus(Focus::Terminal(a));
    m.close(a);
    assert_eq!(m.focus, Focus::None);
}

#[test]
fn copy_skips_an_empty_selection() {
    assert!(SessionModel::copy(String::new()).is_empty());
    assert!(matches!(&SessionModel::copy("x".into())[..], [Effect::Copy(t)] if t == "x"));
}

#[test]
fn the_header_takes_the_model_cost_and_times_from_events() {
    let (mut m, id, _rx) = running();
    let t0 = Instant::now();
    let started = SessionEvent::Started {
        model: "from-the-harness".into(),
        mode: String::new(),
        session: "s".into(),
        commands: Vec::new(),
    };
    let fx = m.agent_out(id, 1, 1, t0, event(started));
    assert!(matches!(&fx[..], [Effect::Layout(j)] if j.rev == 1 && j.id == id));
    m.agent_out(id, 1, 2, t0, event(SessionEvent::Cost { usd: 0.5 }));
    let a = m.agent(id).unwrap();
    assert_eq!(a.header.model.as_deref(), Some("from-the-harness"));
    assert_eq!(a.header.cost, Some(0.5));
    assert_eq!(a.header.task.as_deref(), Some("ENG-1 Fix"));
    assert_eq!(a.header.last, Some(t0));
    assert_eq!(a.state, RunState::Running);
    assert!(m.resolving());
}

#[test]
fn late_or_repeated_items_are_dropped() {
    let (mut m, id, _rx) = running();
    let now = Instant::now();
    let text = |t: &str| event(SessionEvent::Text { text: t.into() });
    assert!(!m.agent_out(id, 1, 5, now, text("a")).is_empty());
    assert!(m.agent_out(id, 1, 5, now, text("again")).is_empty());
    assert!(m.agent_out(id, 1, 3, now, text("old")).is_empty());
    assert!(m.agent_out(999, 1, 6, now, text("nobody")).is_empty());
    m.stop(id);
    assert_eq!(m.agent(id).unwrap().state, RunState::Stopped);
    assert!(m.agent_out(id, 1, 7, now, text("after stop")).is_empty());
    assert_eq!(m.agent(id).unwrap().transcript.len(), 1);
    m.close(id);
    assert!(m.agent_out(id, 1, 8, now, text("after close")).is_empty());
}

#[test]
fn done_ends_a_turn_and_a_send_starts_the_next() {
    let (mut m, id, mut rx) = running();
    let now = Instant::now();
    let done = SessionEvent::Done {
        success: true,
        text: "ok".into(),
    };
    let fx = m.agent_out(id, 1, 1, now, event(done));
    assert_eq!(m.agent(id).unwrap().state, RunState::Done(true));
    assert!(m.send(id, "   ", Vec::new()).is_none());
    let fx2 = m.send(id, " next step ", Vec::new()).unwrap();
    assert!(fx2.is_empty(), "a layout is in flight");
    let Effect::Layout(j) = &fx[0] else { panic!() };
    assert_eq!(
        m.laid(id, j.rev, Arc::default()).len(),
        1,
        "then the newest"
    );
    assert_eq!(
        rx.try_recv().unwrap(),
        Cmd::Send("next step".into(), Vec::new())
    );
    assert_eq!(m.agent(id).unwrap().state, RunState::Running);
    assert!(m.agent_out(id, 1, 2, now, Out::Sent(Ok(()))).is_empty());
    let fx = m.agent_out(id, 1, 3, now, Out::Sent(Err("BrokenPipe".into())));
    assert!(fx.is_empty(), "the job of the send is still in flight");
    assert_eq!(m.agent(id).unwrap().transcript.len(), 3);
    assert!(m.send(4242, "x", Vec::new()).is_none());
}

#[test]
fn ended_finishes_the_row_once_and_stop_kills() {
    let (mut m, id, mut rx) = running();
    let dir = tempfile::tempdir().unwrap();
    let store = mono_core::store::Store::open(&dir.path().join("db")).unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "fake",
        "",
        time::OffsetDateTime::UNIX_EPOCH,
    )
    .unwrap();
    m.agent_mut(id).unwrap().wire.recorder = Some(rec);
    m.agent_mut(id).unwrap().header.model = Some("m1".into());
    let fx = m.agent_out(id, 1, 1, Instant::now(), Out::Ended);
    assert!(matches!(&fx[..], [Effect::Finish { model: Some(x), .. }] if x == "m1"));
    assert_eq!(m.agent(id).unwrap().state, RunState::Done(false));
    assert!(m.stop(id).is_empty(), "finished once");
    assert!(rx.try_recv().is_err(), "no link left to kill");
    let (mut m, id, mut rx) = running();
    m.stop(id);
    assert_eq!(rx.try_recv().unwrap(), Cmd::Kill);
    assert!(m.send(id, "x", Vec::new()).is_none());
}

#[test]
fn a_late_start_for_a_closed_or_stopped_tab_is_refused() {
    let mut m = model();
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!()
    };
    assert_eq!(m.focus, Focus::Composer);
    assert!(!m.resolving());
    m.stop(id);
    assert!(
        m.agent_ready(id, AgentLink::new().0, Header::default(), None)
            .is_none()
    );
    m.close(id);
    assert!(
        m.agent_ready(id, AgentLink::new().0, Header::default(), None)
            .is_none()
    );
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!()
    };
    m.agent_failed(id, "no claude".into());
    assert_eq!(
        m.agent(id).unwrap().state,
        RunState::Failed("no claude".into())
    );
    m.agent_failed(id, "again".into());
    assert_eq!(
        m.agent(id).unwrap().state,
        RunState::Failed("no claude".into())
    );
}

#[test]
fn layouts_apply_only_when_newer_and_folds_and_width_relayout() {
    let (mut m, id, _rx) = running();
    let now = Instant::now();
    let thinking = SessionEvent::Thinking { text: "x".into() };
    let fx = m.agent_out(id, 1, 1, now, event(thinking));
    assert!(matches!(&fx[..], [Effect::Layout(j)] if j.rev == 1));
    let text = |t: &str| event(SessionEvent::Text { text: t.into() });
    assert!(
        m.agent_out(id, 1, 2, now, text("a")).is_empty(),
        "one in flight"
    );
    assert!(
        m.agent_out(id, 1, 3, now, text("b")).is_empty(),
        "one in flight"
    );
    let laid = Arc::new(Laid {
        rows: vec![transcript::Row::Gap],
        ..Laid::default()
    });
    let fx = m.laid(id, 1, laid.clone());
    assert!(matches!(&fx[..], [Effect::Layout(j)] if j.rev == 3 && j.entries.len() == 3));
    assert_eq!(m.agent(id).unwrap().page.laid.rows.len(), 1, "rev 1 drawn");
    assert!(m.laid(id, 1, Arc::default()).is_empty(), "a stale answer");
    assert_eq!(m.agent(id).unwrap().page.laid.rows.len(), 1, "not drawn");
    assert!(m.laid(id, 3, Arc::default()).is_empty(), "newest drawn");
    assert!(m.agent(id).unwrap().page.laid.rows.is_empty());
    assert!(m.laid(77, 9, laid).is_empty());
    let fx = m.toggle(id, 0);
    assert!(matches!(&fx[..], [Effect::Layout(j)] if j.open.shut_thoughts.contains(&0)));
    assert!(m.toggle(id, 9).is_empty());
    assert!(m.cols(id, transcript::DEFAULT_COLS).is_empty());
    assert!(m.cols(id, 0).is_empty());
    let Effect::Layout(j) = &fx[0] else { panic!() };
    let _ = m.laid(id, j.rev, Arc::default());
    let fx = m.cols(id, 40);
    assert!(matches!(&fx[..], [Effect::Layout(j)] if j.cols == 40));
    assert!(m.cols(77, 40).is_empty());
}

const ASK: &str = include_str!("../../../../../../tests/fixtures/claude/permission-ask.jsonl");
const ASK_IN: &str =
    include_str!("../../../../../../tests/fixtures/claude/permission-ask-stdin.jsonl");

fn asked() -> SessionEvent {
    ASK.lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| e.kind() == mono_agents::harness::EventKind::PermissionAsked)
        .unwrap()
}

fn cmds(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Cmd>) -> Vec<Cmd> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

fn ask_line(m: &SessionModel, id: TabId) -> Option<transcript::AskState> {
    m.agent(id)
        .unwrap()
        .transcript
        .input()
        .0
        .iter()
        .find_map(|e| match &**e {
            transcript::Entry::Ask { state, .. } => Some(*state),
            _ => None,
        })
}

fn later() -> Instant {
    Instant::now() + ARM * 2
}

fn asked_with(f: impl FnOnce(&mut PermissionAsk)) -> SessionEvent {
    let SessionEvent::PermissionAsked(mut a) = asked() else {
        unreachable!()
    };
    f(&mut a);
    SessionEvent::PermissionAsked(a)
}

fn decided(fx: &[Effect]) -> Vec<(bool, bool)> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Decided {
                allowed, delivered, ..
            } => Some((*allowed, *delivered)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_ask_raises_one_card_and_holds_the_composer() {
    let (mut m, id, _rx) = running();
    assert!(m.agent(id).unwrap().asks.approval.is_empty());
    assert!(m.agent(id).unwrap().sendable());
    m.agent_out(id, 1, 1, Instant::now(), event(asked()));
    m.agent_out(id, 1, 2, Instant::now(), event(asked()));
    let a = m.agent(id).unwrap();
    assert_eq!(a.asks.approval.len(), 1, "the same ask twice is one card");
    let card = a.asks.approval.front().unwrap();
    assert_eq!((card.run, card.request_id.as_str()), (1, "id_0012"));
    assert_eq!(card.title(), "Bash asks for permission");
    assert_eq!(card.input, "touch marker.txt");
    assert_eq!(
        card.description,
        "Create marker.txt in the working directory"
    );
    assert!(
        !a.sendable() && a.asks.asking(),
        "Send waits for the answer"
    );
    assert_eq!(ask_line(&m, id), Some(transcript::AskState::Waiting));
    assert!(m.send(id, "more", Vec::new()).is_none());
}

#[test]
fn allow_is_archived_once_the_harness_has_it() {
    let (mut m, id, mut rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), event(asked()));
    let fx = m.permit(id, 1, "id_0012", true, later());
    assert_eq!(decided(&fx), [], "nothing archived before delivery");
    assert_eq!(
        cmds(&mut rx),
        [Cmd::Answer("id_0012".into(), Permission::Allow)]
    );
    assert_eq!(ask_line(&m, id), Some(transcript::AskState::Waiting));
    assert!(!m.agent(id).unwrap().sendable(), "still on its way");
    let fx = m.agent_out(id, 1, 2, Instant::now(), Out::Answered(Ok(())));
    assert_eq!(decided(&fx), [(true, true)]);
    let summary = fx.iter().any(|e| {
        matches!(e,
        Effect::Decided { tool, summary, .. } if tool == "Bash" && summary == "touch marker.txt")
    });
    assert!(summary, "{fx:?}");
    assert!(m.agent(id).unwrap().sendable(), "the composer is back");
    assert_eq!(ask_line(&m, id), Some(transcript::AskState::Allowed));
    assert!(
        m.permit(id, 1, "id_0012", false, later()).is_empty(),
        "a second press is nothing"
    );
    assert!(cmds(&mut rx).is_empty());
}

#[test]
fn an_answer_that_never_arrived_is_archived_as_such() {
    let (mut m, id, _rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), event(asked()));
    m.permit(id, 1, "id_0012", true, later());
    let fx = m.agent_out(
        id,
        1,
        2,
        Instant::now(),
        Out::Answered(Err("BrokenPipe".into())),
    );
    assert_eq!(decided(&fx), [(true, false)]);
    assert_eq!(ask_line(&m, id), Some(transcript::AskState::Unanswered));
    let said =
        m.agent(id).unwrap().transcript.input().0.iter().any(
            |e| matches!(&**e, transcript::Entry::Error(t) if t == "answer not sent: BrokenPipe"),
        );
    assert!(said);
    let (mut m, id, _rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), event(asked()));
    m.permit(id, 1, "id_0012", false, later());
    let fx = m.agent_out(id, 1, 2, Instant::now(), Out::Ended);
    assert_eq!(decided(&fx), [(false, false)], "the run ended first");
}

#[test]
fn deny_sends_the_fixed_message() {
    let (mut m, id, mut rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), event(asked()));
    m.permit(id, 1, "id_0012", false, later());
    let deny = Permission::Deny {
        message: DENY_MESSAGE.into(),
    };
    assert_eq!(cmds(&mut rx), [Cmd::Answer("id_0012".into(), deny)]);
    let fx = m.agent_out(id, 1, 2, Instant::now(), Out::Answered(Ok(())));
    assert_eq!(decided(&fx), [(false, true)]);
    assert_eq!(ask_line(&m, id), Some(transcript::AskState::Denied));
}

#[test]
fn a_press_before_the_card_is_armed_is_dropped() {
    let (mut m, id, mut rx) = running();
    let at = Instant::now();
    m.agent_out(id, 1, 1, at, event(asked()));
    let second = asked_with(|a| a.request_id = "id_0013".into());
    m.agent_out(id, 1, 2, at, event(second));
    assert!(m.permit(id, 1, "id_0012", true, at).is_empty(), "too soon");
    assert!(cmds(&mut rx).is_empty());
    let first = at + ARM;
    m.permit(id, 1, "id_0012", true, first);
    assert_eq!(cmds(&mut rx).len(), 1);
    let front = m.agent(id).unwrap().asks.approval.front().unwrap();
    assert_eq!(front.request_id, "id_0013");
    assert!(
        m.permit(id, 1, "id_0013", true, first).is_empty(),
        "the next card waits its own arming"
    );
    assert!(cmds(&mut rx).is_empty());
    m.permit(id, 1, "id_0013", true, first + ARM);
    assert_eq!(cmds(&mut rx).len(), 1);
}

#[test]
fn an_answer_of_another_run_or_ask_or_an_ended_run_is_dropped() {
    let (mut m, id, mut rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), event(asked()));
    assert!(
        m.permit(id, 2, "id_0012", true, later()).is_empty(),
        "another run"
    );
    assert!(
        m.permit(id, 1, "id_9999", true, later()).is_empty(),
        "another ask"
    );
    assert!(
        m.permit(99, 1, "id_0012", true, later()).is_empty(),
        "no such tab"
    );
    assert!(cmds(&mut rx).is_empty());
    m.agent_out(id, 1, 2, Instant::now(), Out::Ended);
    let a = m.agent(id).unwrap();
    assert!(a.asks.approval.is_empty(), "an ended run asks nothing");
    assert_eq!(ask_line(&m, id), Some(transcript::AskState::Unanswered));
    assert!(m.permit(id, 1, "id_0012", true, later()).is_empty());
    assert!(cmds(&mut rx).is_empty());
}

#[test]
fn a_stop_drops_the_ask_and_an_old_runs_ask_never_lands() {
    let (mut m, id, _rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), event(asked()));
    m.stop(id);
    assert!(m.agent(id).unwrap().asks.approval.is_empty());
    assert_eq!(ask_line(&m, id), Some(transcript::AskState::Unanswered));
    let late = m.agent_out(id, 0, 9, Instant::now(), event(asked()));
    assert!(late.is_empty() && m.agent(id).unwrap().asks.approval.is_empty());
}

#[test]
fn a_stored_session_replays_its_ask_with_the_answer_written() {
    let mut events: Vec<Replayed> = vec![Replayed::Event(asked())];
    let answer = mono_agents::harness::claude::parse_line(ASK_IN.lines().nth(1).unwrap()).unwrap();
    events.push(Replayed::Event(answer));
    let mut m = model();
    m.open_stored("t".into(), SessionId::new(), events, Origin::default());
    let id = m.active.unwrap();
    assert!(
        m.agent(id).unwrap().asks.approval.is_empty(),
        "no live card"
    );
    assert_eq!(ask_line(&m, id), Some(transcript::AskState::Allowed));
    let mut unanswered = model();
    let only = vec![Replayed::Event(asked())];
    unanswered.open_stored("t".into(), SessionId::new(), only, Origin::default());
    let id = unanswered.active.unwrap();
    assert_eq!(
        ask_line(&unanswered, id),
        Some(transcript::AskState::Unanswered)
    );
}

#[test]
fn a_bash_card_shows_every_input_key_but_the_description() {
    let SessionEvent::PermissionAsked(a) = asked_with(|a| {
        a.input["dangerouslyDisableSandbox"] = true.into();
        a.input["run_in_background"] = true.into();
        a.input["timeout"] = 5000.into();
    }) else {
        unreachable!()
    };
    let card = ApprovalCard::of(1, &a);
    let lines: Vec<&str> = card.input.lines().collect();
    assert_eq!(lines[0], "touch marker.txt", "the command first");
    for want in [
        "dangerouslyDisableSandbox: true",
        "run_in_background: true",
        "timeout: 5000",
    ] {
        assert!(lines.contains(&want), "{want} in {lines:?}");
    }
    assert!(
        !card.input.contains("Create marker.txt"),
        "the description has its own line"
    );
}

#[test]
fn a_long_input_is_capped_in_lines_and_characters() {
    let SessionEvent::PermissionAsked(mut a) = asked() else {
        unreachable!()
    };
    let lines: Vec<String> = (0..CARD_LINES + 5).map(|i| format!("echo {i}")).collect();
    a.input["command"] = lines.join("\n").into();
    let card = ApprovalCard::of(3, &a);
    assert!(card.cut);
    assert!(card.input.lines().count() <= CARD_LINES + 1);
    assert!(card.input.contains("more lines"), "{}", card.input);
    a.input = serde_json::json!({"file_path": "/w/a.rs", "content": "x".repeat(20_000)});
    let card = ApprovalCard::of(3, &a);
    assert!(card.cut && card.input.starts_with("file_path: /w/a.rs"));
    assert!(
        card.input.chars().count() <= CARD_CHARS + 40,
        "{}",
        card.input.len()
    );
    assert!(card.input.contains("more characters"));
    assert_eq!(card.summary, "/w/a.rs");
    let short = ApprovalCard::of(3, &the_ask());
    assert!(!short.cut);
}

#[test]
fn each_captured_suggestion_reads_as_one_muted_line() {
    let a = the_ask();
    let list = a.suggestions.as_array().unwrap();
    let want = [
        "suggests: allow Bash(touch marker.txt)",
        "suggests: add directory /home/acme/project",
        "suggests: mode acceptEdits",
    ];
    assert_eq!(list.len(), want.len());
    for (s, w) in list.iter().zip(want) {
        assert_eq!(suggestion_text(s).as_deref(), Some(w), "{s}");
    }
    let card = ApprovalCard::of(1, &a);
    let shown: Vec<(&str, Tone)> = card
        .details
        .iter()
        .map(|d| (d.text.as_str(), d.tone))
        .collect();
    assert_eq!(shown, want.map(|w| (w, Tone::Muted)));
}

#[test]
fn a_suggestion_of_an_unknown_kind_or_shape_is_skipped() {
    let skipped = [
        serde_json::json!({"type": "grantEverything", "mode": "x"}),
        serde_json::json!({"type": "setMode"}),
        serde_json::json!({"type": "addDirectories", "directories": []}),
        serde_json::json!({"type": "addRules", "rules": [], "behavior": "allow"}),
        serde_json::json!({"type": "addRules", "rules": [{"toolName": "Bash"}], "behavior": "maybe"}),
        serde_json::json!("addRules"),
        serde_json::Value::Null,
    ];
    for s in &skipped {
        assert_eq!(suggestion_text(s), None, "{s}");
    }
    let a = asked_with(|a| a.suggestions = serde_json::json!({"not": "a list"}));
    let SessionEvent::PermissionAsked(a) = a else {
        unreachable!()
    };
    assert!(ApprovalCard::of(1, &a).details.is_empty());
}

#[test]
fn a_long_suggestion_is_cut_with_an_ellipsis() {
    let long = serde_json::json!({
        "type": "addRules",
        "rules": [{"toolName": "Bash", "ruleContent": "echo ".repeat(2000)}],
        "behavior": "allow",
    });
    let line = suggestion_text(&long).unwrap();
    assert_eq!(line.chars().count(), SUGGEST_CHARS + 1);
    assert!(line.starts_with("suggests: allow Bash(echo echo") && line.ends_with('…'));
    let SessionEvent::PermissionAsked(a) =
        asked_with(|a| a.suggestions = serde_json::json!([long]))
    else {
        unreachable!()
    };
    let card = ApprovalCard::of(1, &a);
    assert_eq!(card.details.len(), 1);
    assert_eq!(card.details[0].text, line);
    let exact = "x".repeat(SUGGEST_CHARS - "suggests: mode ".len());
    let fits = serde_json::json!({"type": "setMode", "mode": exact});
    let text = suggestion_text(&fits).unwrap();
    assert_eq!(text.chars().count(), SUGGEST_CHARS);
    assert!(!text.ends_with('…'), "a line at the cap is whole");
}

#[test]
fn a_rule_without_content_names_the_tool_and_hidden_characters_show() {
    let rule = serde_json::json!({
        "type": "addRules",
        "rules": [{"toolName": "Read"}, {"toolName": "Bash", "ruleContent": "ls\u{1b}[0m"}],
        "behavior": "deny",
    });
    assert_eq!(
        suggestion_text(&rule).as_deref(),
        Some("suggests: deny Read, Bash(ls\\u{1b}[0m)")
    );
}

fn the_ask() -> PermissionAsk {
    let SessionEvent::PermissionAsked(a) = asked() else {
        unreachable!()
    };
    *a
}

#[test]
fn a_tool_whose_name_differs_shows_both() {
    let SessionEvent::PermissionAsked(a) = asked_with(|a| {
        a.tool_name = "mcp__acme__deploy".into();
        a.display_name = "deploy".into();
    }) else {
        unreachable!()
    };
    let card = ApprovalCard::of(1, &a);
    assert_eq!(
        card.title(),
        "deploy (mcp__acme__deploy) asks for permission"
    );
}

const BYPASS_REFUSED: &str =
    include_str!("../../../../../../tests/fixtures/claude/permission-bypass-refused.jsonl");

#[test]
fn a_refused_bypass_puts_the_chip_back() {
    let (mut m, id, mut rx) = running();
    m.choose(id, Knob::Mode, Some("plan".into()));
    m.choose(id, Knob::Mode, Some("bypassPermissions".into()));
    assert_eq!(cmds(&mut rx).len(), 2);
    let refused = BYPASS_REFUSED
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| e.kind() == mono_agents::harness::EventKind::Error)
        .unwrap();
    let fx = m.agent_out(id, 1, 1, Instant::now(), event(refused));
    assert_eq!(
        m.agent(id).unwrap().knobs.choice.mode.as_deref(),
        Some("plan")
    );
    let stored = fx.iter().any(|e| {
        matches!(e, Effect::Record { picks, .. }
        if picks.mode.as_deref() == Some("plan"))
    });
    assert!(
        stored || m.agent(id).unwrap().wire.recorder.is_none(),
        "{fx:?}"
    );
    assert_eq!(
        m.spawning(id).mode.as_deref(),
        Some("plan"),
        "a continue runs in plan"
    );
    assert!(cmds(&mut rx).is_empty(), "nothing is asked again");
}

#[test]
fn elapsed_reads_as_words() {
    let t = Instant::now();
    let at = |s| t + Duration::from_secs(s);
    assert_eq!(elapsed(t, at(42)), "42s");
    assert_eq!(elapsed(t, at(184)), "3m 04s");
    assert_eq!(elapsed(t, at(3720)), "1h 02m");
    assert_eq!(elapsed(at(5), t), "0s");
}

#[test]
fn closing_an_agent_tab_retires_its_worktree_once() {
    let (mut m, id, _rx) = running();
    let w = OwnWorktree {
        repo: mono_core::domain::RepoId::new(),
        session: SessionId::new(),
        path: "/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into(),
        project: "/srv/acme/widget".into(),
        default_branch: "main".into(),
        branch: None,
    };
    m.set_worktree(id, w.clone());
    assert!(m.live_sessions().is_empty(), "no stored row in this model");
    let done = event(SessionEvent::Done {
        success: true,
        text: String::new(),
    });
    let _ = m.agent_out(id, 1, 1, Instant::now(), done);
    let fx = m.close(id);
    let retired: Vec<&OwnWorktree> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::Retire(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(retired, [&w], "exactly one");
    let again = m.close(id);
    assert!(
        !again.iter().any(|e| matches!(e, Effect::Retire(_))),
        "none twice"
    );
}

fn started(session: &str) -> Out {
    event(SessionEvent::Started {
        model: "m1".into(),
        mode: String::new(),
        session: session.into(),
        commands: Vec::new(),
    })
}

#[test]
fn a_second_opinion_is_a_fork_tab_of_the_same_conversation_and_model() {
    let (mut m, id, _rx) = running();
    assert!(m.second_opinion(id).is_err(), "no conversation named yet");
    let now = Instant::now();
    m.agent_out(
        id,
        1,
        1,
        now,
        started("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e51"),
    );
    m.agent_out(
        id,
        1,
        2,
        now,
        event(SessionEvent::Text {
            text: "plan A".into(),
        }),
    );
    m.agent_out(id, 1, 3, now, Out::Ended);
    let (fork, _) = m.second_opinion(id).unwrap();
    assert_ne!(fork, id);
    assert_eq!(m.tab(fork).unwrap().title, SECOND_OPINION);
    let (a, b) = (m.agent(id).unwrap(), m.agent(fork).unwrap());
    assert!(b.origin.fork && !a.origin.fork);
    assert_eq!(b.origin.resume_id, a.origin.resume_id);
    assert_eq!(
        b.origin.spawn_model,
        a.origin
            .spawn_model
            .clone()
            .or_else(|| a.header.model.clone())
    );
    assert_eq!(b.knobs.choice, a.knobs.choice);
    assert_eq!(b.transcript.len(), a.transcript.len());
    assert_eq!(b.session, None, "its row comes with its first run");
    let fx = m
        .send(fork, "what would you do instead?", Vec::new())
        .unwrap();
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Continue { id: t, .. } if *t == fork)),
        "{fx:?}"
    );
}

#[test]
fn an_ended_session_with_a_named_conversation_continues_on_send() {
    let (mut m, id, _rx) = running();
    let now = Instant::now();
    m.agent_out(
        id,
        1,
        1,
        now,
        started("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e51"),
    );
    m.agent_out(id, 1, 2, now, event(SessionEvent::Cost { usd: 0.5 }));
    m.agent_out(id, 1, 3, now, Out::Ended);
    let a = m.agent(id).unwrap();
    assert_eq!(a.state, RunState::Done(false));
    assert!(a.sendable() && a.resumable(), "an ended session continues");
    let fx = m.send(id, "  and now the tests  ", Vec::new()).unwrap();
    assert!(
        fx.iter().any(
            |e| matches!(e, Effect::Continue { id: t, text, .. } if *t == id && text == "and now the tests")
        ),
        "{fx:?}"
    );
    let a = m.agent(id).unwrap();
    assert_eq!(a.state, RunState::Starting);
    assert!(!a.sendable(), "one continue at a time");
    assert!(m.send(id, "twice", Vec::new()).is_none());
    let header = Header {
        started: Some(now),
        last: Some(now),
        ..Header::default()
    };
    assert_eq!(m.agent_ready(id, AgentLink::new().0, header, None), Some(2));
    let a = m.agent(id).unwrap();
    assert_eq!(a.header.task.as_deref(), Some("ENG-1 Fix"), "kept");
    assert_eq!(
        (a.header.cost, a.header.prior_cost),
        (None, 0.5),
        "folded into the total"
    );
    assert!(
        m.agent_out(id, 1, 9, now, Out::Ended).is_empty(),
        "the old run's late item is dropped"
    );
    assert_eq!(m.agent(id).unwrap().state, RunState::Running);
    m.agent_out(
        id,
        2,
        1,
        now,
        started("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e52"),
    );
    assert_eq!(
        m.agent(id).unwrap().origin.resume_id.as_deref(),
        Some("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e52")
    );
}

#[test]
fn an_ended_session_without_a_named_conversation_takes_no_message() {
    let (mut m, id, _rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), started(" "));
    m.agent_out(id, 1, 2, Instant::now(), Out::Ended);
    let a = m.agent(id).unwrap();
    assert_eq!(a.origin.resume_id, None);
    assert!(!a.sendable() && !a.resumable());
    assert!(m.send(id, "hello", Vec::new()).is_none());
    let (mut m, id, _rx) = running();
    m.agent_out(
        id,
        1,
        1,
        Instant::now(),
        started("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e51"),
    );
    m.stop(id);
    assert!(
        m.agent(id).unwrap().resumable(),
        "a stopped one continues too"
    );
    m.agent_failed(id, "late".into());
    assert_eq!(m.agent(id).unwrap().state, RunState::Stopped);
}

#[test]
fn a_stored_session_continues_only_when_its_transcript_names_the_conversation() {
    let mut m = model();
    let profile = Profile {
        name: "work".into(),
        config_dir: std::path::PathBuf::from("/srv/cfg"),
        git: None,
    };
    let origin = Origin {
        cwd: Some("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into()),
        gone: None,
        profile: Some(profile.clone()),
    };
    let replayed = vec![
        Replayed::Sent("hi".into()),
        Replayed::Event(SessionEvent::Started {
            model: "m1".into(),
            mode: String::new(),
            session: "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e51".into(),
            commands: Vec::new(),
        }),
    ];
    m.open_stored("t".into(), SessionId::new(), replayed, origin.clone());
    let id = m.active.unwrap();
    let a = m.agent(id).unwrap();
    assert_eq!(
        a.origin.resume_id.as_deref(),
        Some("6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e51")
    );
    assert_eq!(a.origin.cwd, origin.cwd);
    assert_eq!(
        (
            a.origin.profile.as_deref(),
            a.origin.launch_profile.as_ref()
        ),
        (Some("work"), Some(&profile))
    );
    assert!(a.sendable());
    let fx = m.send(id, "go on", Vec::new()).unwrap();
    assert!(fx.iter().any(|e| matches!(e, Effect::Continue { .. })));
    m.open_stored("u".into(), SessionId::new(), Vec::new(), Origin::default());
    let other = m.active.unwrap();
    assert!(!m.agent(other).unwrap().sendable(), "nothing to continue");
    assert!(m.send(other, "x", Vec::new()).is_none());
}

fn named() -> Vec<Replayed> {
    vec![Replayed::Event(SessionEvent::Started {
        model: "m".into(),
        mode: "default".into(),
        session: "6f1c2d3e-4a5b-4c6d-8e7f-0a1b2c3d4e5f".into(),
        commands: Vec::new(),
    })]
}

#[test]
fn a_session_of_a_removed_worktree_is_read_only_and_one_of_a_kept_worktree_continues() {
    let mut m = model();
    let root = std::path::Path::new("/srv/acme/widget");
    let wt = std::path::PathBuf::from("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    let gone = Origin {
        gone: Some(wt.clone()),
        ..Origin::default()
    };
    m.open_stored("t".into(), SessionId::new(), named(), gone);
    let id = m.active.unwrap();
    let a = m.agent(id).unwrap();
    assert_eq!(
        a.origin.gone.as_deref(),
        Some(wt.as_path()),
        "carried from the row"
    );
    assert!(a.origin.resume_id.is_some(), "it has a conversation");
    assert!(!a.resumable() && !a.sendable(), "no composer");
    assert_eq!(
        a.origin.resume_cwd(root),
        Err("Worktree deleted. Session is read-only."),
        "never the root"
    );
    assert_eq!(a.state, RunState::Done(false), "looks ended");
    assert!(m.send(id, "go on", Vec::new()).is_none());
    assert_eq!(
        m.second_opinion(id).unwrap_err(),
        "Worktree deleted. Session is read-only."
    );
    m.open_stored("u".into(), SessionId::new(), named(), Origin::default());
    let a = m.agent(m.active.unwrap()).unwrap();
    assert!(a.resumable(), "a root session continues");
    assert_eq!(
        a.origin.resume_cwd(root),
        Ok(root.to_owned()),
        "ran at the root"
    );
    let kept = Origin {
        cwd: Some(wt.clone()),
        ..Origin::default()
    };
    m.open_stored("w".into(), SessionId::new(), named(), kept);
    let a = m.agent(m.active.unwrap()).unwrap();
    assert_eq!(a.origin.resume_cwd(root), Ok(wt), "its kept worktree");
}

#[test]
fn a_choice_reaches_a_live_run_at_once_and_a_starting_one_once_it_runs() {
    let (mut m, id, mut rx) = running();
    m.choose(id, Knob::Mode, Some("plan".into()));
    assert_eq!(
        rx.try_recv().unwrap(),
        Cmd::Control(mono_agents::harness::Change::Mode("plan".into()))
    );
    m.choose(id, Knob::Mode, Some("plan".into()));
    assert!(rx.try_recv().is_err(), "nothing changed, nothing asked");
    m.choose(id, Knob::Effort, None);
    assert!(rx.try_recv().is_err(), "a default effort waits for a start");
    let mut m = model();
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!("an agent start");
    };
    let launch = Choice {
        model: Some("opus".into()),
        ..Choice::default()
    };
    m.set_choice(id, launch.clone());
    assert_eq!(m.spawning(id), launch, "the start asks for it");
    m.choose(id, Knob::Effort, Some("high".into()));
    assert_eq!(
        m.agent(id).unwrap().knobs.choice.effort.as_deref(),
        Some("high")
    );
    let (link, mut rx) = AgentLink::new();
    assert_eq!(m.agent_ready(id, link, Header::default(), None), Some(1));
    assert_eq!(
        rx.try_recv().unwrap(),
        Cmd::Control(mono_agents::harness::Change::Effort("high".into())),
        "changed while it started"
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(m.spawning(999), Choice::default());
}

#[test]
fn a_change_that_could_not_be_written_says_so() {
    let (mut m, id, _rx) = running();
    let now = Instant::now();
    assert!(m.agent_out(id, 1, 1, now, Out::Asked(Ok(()))).is_empty());
    m.agent_out(id, 1, 2, now, Out::Asked(Err("BrokenPipe".into())));
    let (entries, _) = m.agent(id).unwrap().transcript.input();
    let said = entries
        .iter()
        .any(|e| format!("{e:?}").contains("change not sent: BrokenPipe"));
    assert!(said, "{entries:?}");
}

#[test]
fn a_mid_session_pick_survives_without_a_finish() {
    use mono_agents::harness::Picks;
    use mono_agents::harness::transcript::replay;
    let mut m = model();
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!("an agent start");
    };
    let dir = tempfile::tempdir().unwrap();
    let store = mono_core::store::Store::open(&dir.path().join("db")).unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "fake",
        "",
        time::OffsetDateTime::UNIX_EPOCH,
    )
    .unwrap();
    let start = Picks {
        model: Some("opus".into()),
        ..Picks::default()
    };
    rec.append_picks(&start).unwrap();
    m.set_choice(
        id,
        Choice {
            model: Some("opus".into()),
            ..Choice::default()
        },
    );
    m.spawning(id);
    let (link, _rx) = AgentLink::new();
    m.agent_ready(id, link, Header::default(), Some(rec.clone()));
    m.choose(id, Knob::Mode, Some("plan".into()));
    let now = Instant::now();
    let fx = m.agent_out(id, 1, 1, now, Out::Asked(Ok(())));
    let Some(Effect::Record { recorder, picks }) = fx.into_iter().next() else {
        panic!("a record effect");
    };
    recorder.append_picks(&picks).unwrap();
    let got = replay(dir.path(), rec.path(), 1 << 20).unwrap();
    let last = got.iter().rev().find_map(|r| match r {
        Replayed::Picks(p) => Some(p.clone()),
        _ => None,
    });
    let want = Picks {
        mode: Some("plan".into()),
        ..start
    };
    assert_eq!(last, Some(want), "a crash here must replay the pick");
}

#[test]
fn a_masked_conversation_id_is_never_kept_so_the_session_cannot_resume() {
    let (mut m, id, _rx) = running();
    let now = Instant::now();
    let masked = "*".repeat(64);
    m.agent_out(id, 1, 1, now, started(&masked));
    m.agent_out(id, 1, 2, now, Out::Ended);
    let a = m.agent(id).unwrap();
    assert_eq!(a.origin.resume_id, None);
    assert!(!a.resumable() && !a.sendable());
    assert!(m.send(id, "continue", Vec::new()).is_none());
}

#[test]
fn a_continued_session_adds_each_runs_cost_into_its_total() {
    let mut h = Header::default();
    let started = || SessionEvent::Started {
        model: "m".into(),
        mode: String::new(),
        session: String::new(),
        commands: Vec::new(),
    };
    h.absorb(&started());
    h.absorb(&SessionEvent::Cost { usd: 0.5 });
    assert_eq!(h.session_cost(), None, "one run has no separate total");
    h.absorb(&started());
    assert_eq!((h.cost, h.prior_cost), (None, 0.5));
    h.absorb(&SessionEvent::Cost { usd: 0.25 });
    assert_eq!((h.cost, h.session_cost()), (Some(0.25), Some(0.75)));
    h.fold_run();
    assert_eq!((h.cost, h.prior_cost), (None, 0.75));
}

#[test]
fn a_stored_session_keeps_the_picks_it_was_stored_with() {
    let mut m = model();
    let picks = Replayed::Picks(mono_agents::harness::Picks {
        model: Some("opus".into()),
        mode: Some("plan".into()),
        effort: None,
    });
    m.open_stored("t".into(), SessionId::new(), vec![picks], Origin::default());
    let a = m.agent(m.active.unwrap()).unwrap();
    assert!(a.knobs.picked);
    assert_eq!(
        (
            a.knobs.choice.model.as_deref(),
            a.knobs.choice.mode.as_deref(),
            a.knobs.choice.effort.as_deref()
        ),
        (Some("opus"), Some("plan"), None)
    );
}

#[test]
fn a_stored_session_replays_its_subagents_inside_their_cards() {
    const CAPTURED: &str = include_str!("../../../../../../tests/fixtures/claude/subagents.jsonl");
    let dir = tempfile::tempdir().unwrap();
    let store = mono_core::store::Store::open(&dir.path().join("db")).unwrap();
    let epoch = time::OffsetDateTime::UNIX_EPOCH;
    let rec = Recorder::begin(&store, dir.path(), None, "fake", "", epoch).unwrap();
    for line in CAPTURED.lines() {
        rec.append(line).unwrap();
    }
    let path = rec.path().to_owned();
    let replayed = mono_agents::harness::transcript::replay(dir.path(), &path, 1 << 24).unwrap();
    let mut m = model();
    m.open_stored("t".into(), SessionId::new(), replayed, Origin::default());
    let id = m.active.unwrap();
    let (entries, open) = m.agent(id).unwrap().transcript.input();
    let laid = transcript::layout(&entries, &open, 100);
    let cards: Vec<&transcript::CardRow> = laid
        .rows
        .iter()
        .filter_map(|r| match r {
            transcript::Row::Card(c) => Some(&**c),
            _ => None,
        })
        .collect();
    let titles: Vec<&str> = cards.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Run echo a1 and a2", "Run echo b1"]);
    assert!(cards.iter().all(|c| !c.open), "replayed done: folded");
    let flat = laid
        .rows
        .iter()
        .any(|r| matches!(r, transcript::Row::Fold { label, .. } if label.starts_with("Bash")));
    assert!(!flat, "no child call in the main list");
}

#[test]
fn a_harness_card_has_muted_details_from_its_suggestions() {
    let SessionEvent::PermissionAsked(a) = ASK
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| e.kind() == mono_agents::harness::EventKind::PermissionAsked)
        .unwrap()
    else {
        unreachable!()
    };
    let c = ApprovalCard::of(1, &a);
    assert!(c.gate.is_none() && c.details.len() == 3);
    assert!(c.details.iter().all(|d| d.tone == Tone::Muted));
}

#[test]
fn hidden_characters_show_as_escapes_and_plain_text_stays() {
    assert_eq!(visible("plain é"), "plain é");
    assert_eq!(visible("a\nb\u{202e}c"), r"a\u{a}b\u{202e}c");
}

fn header_after_each_result() -> Vec<(f64, Option<f64>)> {
    let (mut m, id, _rx) = running();
    let mut turns = mono_agents::harness::claude::Turns::default();
    let mut seen = Vec::new();
    let events = TWO_TURNS.lines().filter_map(|l| turns.events(l)).flatten();
    for (seq, e) in (1..).zip(events) {
        let done = matches!(e, SessionEvent::Done { .. });
        m.agent_out(id, 1, seq, Instant::now(), event(e));
        if done {
            let h = &m.agent(id).unwrap().header;
            let run = h.cost.expect("the result's cost");
            seen.push((run, h.session_cost()));
        }
    }
    seen
}

#[test]
fn the_header_total_follows_the_cli_through_two_turns() {
    let results: Vec<serde_json::Value> = TWO_TURNS
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|v: &serde_json::Value| v["type"] == "result")
        .collect();
    assert_eq!(results.len(), 2, "the capture has two turns");
    let seen = header_after_each_result();
    assert_eq!(seen.len(), 2, "each result ends a turn");
    let total = results[1]["total_cost_usd"].as_f64().unwrap();
    let since = |i: usize| {
        let usage = &results[i]["model_usage_since_last_result"];
        usage.as_object().unwrap().values().next().unwrap()["costUSD"]
            .as_f64()
            .unwrap()
    };
    assert!((seen[0].0 - since(0)).abs() < 1e-12, "turn one's run cost");
    assert!((seen[1].0 - since(1)).abs() < 1e-12, "turn two's own share");
    assert_eq!(seen[0].1, None, "no total shown after turn one");
    let shown = seen[1].1.expect("a total after turn two");
    assert!((shown - total).abs() < 1e-12, "total after turn two");
}

const TWO_TURNS: &str = include_str!("../../../../../../tests/fixtures/claude/two-turns.jsonl");

const BACKGROUND: &str =
    include_str!("../../../../../../tests/fixtures/claude/subagents-background.jsonl");

#[test]
fn a_pick_before_the_init_lines_outranks_their_repeats() {
    use super::super::choice::{self, Source};
    let (mut m, id, mut rx) = running();
    assert!(m.agent(id).unwrap().knobs.unasked(Knob::Mode));
    m.choose(id, Knob::Mode, Some("plan".into()));
    assert_eq!(cmds(&mut rx).len(), 1, "asked of the live run");
    assert!(!m.agent(id).unwrap().knobs.unasked(Knob::Mode));
    let inits: Vec<SessionEvent> = BACKGROUND
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .filter(|e| matches!(e, SessionEvent::Started { .. }))
        .collect();
    assert_eq!(inits.len(), 3, "the capture repeats its init line");
    for (seq, e) in (1..).zip(inits) {
        m.agent_out(id, 1, seq, Instant::now(), event(e));
    }
    let a = m.agent(id).unwrap();
    let project = Choice::default();
    let mode = choice::shown(Knob::Mode, &a.knobs.choice, &a.knobs.reported, &project);
    assert_eq!(
        (mode.value.as_deref(), mode.source),
        (Some("plan"), Source::Session),
        "the pick, not the launch's report"
    );
    let model = choice::shown(Knob::Model, &a.knobs.choice, &a.knobs.reported, &project);
    assert_eq!(
        model.source,
        Source::Harness,
        "an unpicked knob shows the report"
    );
    assert!(m.agent(id).unwrap().knobs.unasked(Knob::Model));
}

#[test]
fn a_reopened_session_keeps_no_report_of_its_old_run() {
    let replayed = BACKGROUND
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .map(Replayed::Event)
        .collect();
    let mut m = model();
    m.open_stored("t".into(), SessionId::new(), replayed, Origin::default());
    let a = m.agent(m.active.unwrap()).unwrap();
    assert_eq!(a.knobs.reported, Choice::default());
    assert!(a.model_name().is_some(), "the header still names the model");
}

fn init_in(mode: &str) -> SessionEvent {
    let first = BACKGROUND
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| matches!(e, SessionEvent::Started { .. }));
    let Some(SessionEvent::Started {
        model,
        session,
        commands,
        ..
    }) = first
    else {
        panic!("the capture starts with an init line");
    };
    SessionEvent::Started {
        model,
        mode: mode.into(),
        session,
        commands,
    }
}

#[test]
fn a_refused_pick_shows_the_mode_the_cli_reports_unlike_pick_and_launch() {
    use super::super::choice::{self, Source};
    let (mut m, id, mut rx) = running();
    let plan = Choice {
        mode: Some("plan".into()),
        ..Choice::default()
    };
    m.set_choice(id, plan);
    m.spawning(id);
    m.agent_out(id, 1, 1, Instant::now(), event(init_in("plan")));
    m.choose(id, Knob::Mode, Some("acceptEdits".into()));
    assert_eq!(cmds(&mut rx).len(), 1, "asked of the live run");
    let shown = |m: &SessionModel| {
        let a = m.agent(id).unwrap();
        let s = choice::shown(
            Knob::Mode,
            &a.knobs.choice,
            &a.knobs.reported,
            &Choice::default(),
        );
        (s.value, s.source)
    };
    m.agent_out(id, 1, 2, Instant::now(), event(init_in("plan")));
    assert_eq!(
        shown(&m),
        (Some("acceptEdits".into()), Source::Session),
        "a repeat of the launch's report hides no pick"
    );
    m.agent_out(id, 1, 3, Instant::now(), event(init_in("default")));
    assert_eq!(
        shown(&m),
        (Some("manual".into()), Source::Harness),
        "the CLI refused: its own mode is the truth"
    );
}

#[test]
fn an_agent_runs_in_the_directory_it_was_started_in() {
    let mut m = SessionModel::new("acme", "zsh");
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!("an agent start")
    };
    let root = std::path::Path::new("/srv/acme/widget");
    assert!(!m.runs_in(root), "no place known yet");
    m.set_cwd(id, root.to_owned());
    assert!(m.runs_in(root));
    assert!(!m.runs_in(&root.join(".monochrome-worktrees/0a0b0c0d")));
}

#[test]
fn the_profile_of_a_live_agent_in_a_directory_is_known_and_own_has_a_name() {
    let mut m = SessionModel::new("acme", "zsh");
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!("an agent start")
    };
    let root = std::path::Path::new("/srv/acme/widget");
    assert_eq!(m.profile_in(root), None, "no place known yet");
    m.set_cwd(id, root.to_owned());
    assert_eq!(m.profile_in(root), None, "no profile, nothing named");
    m.set_profile(
        id,
        Some(mono_agents::harness::profiles::Profile {
            name: "Personal".into(),
            config_dir: std::path::PathBuf::from("/srv/cfg"),
            git: None,
        }),
    );
    assert_eq!(m.profile_in(root).as_deref(), Some("Personal"));
    assert_eq!(
        m.profile_in(&root.join(".monochrome-worktrees/0a0b0c0d")),
        None
    );
    let _ = m.warn(id, "careful".into());
    let (entries, _) = m.agent(id).unwrap().transcript.input();
    assert!(
        entries
            .iter()
            .any(|e| matches!(&**e, Entry::Warning(t) if t == "careful")),
        "the warning lands in the transcript"
    );
}

#[test]
fn a_message_is_described_by_its_first_plain_line() {
    assert_eq!(
        about_line("  fix   the\tREADME \nmore").as_deref(),
        Some("fix the README")
    );
    let opening = "## Git state\n- head: main\n\n[image/png]\nLook at this";
    assert_eq!(about_line(opening).as_deref(), Some("Look at this"));
    assert_eq!(about_line("## Checkout\n- x"), None);
    assert_eq!(
        about_line("#123 fix the login").as_deref(),
        Some("#123 fix the login")
    );
    let heading = "## Plan\nstep one";
    assert_eq!(
        about_line(heading).as_deref(),
        Some("## Plan"),
        "not a context block"
    );
    assert_eq!(about_line("   "), None);
    let long = "x".repeat(80);
    let cut = about_line(&long).unwrap();
    assert_eq!((cut.chars().count(), cut.ends_with('…')), (ABOUT_MAX, true));
    let sent = ["## Git state\n- x".to_owned(), "second".to_owned()];
    assert_eq!(describe(None, &sent).as_deref(), Some("second"));
    assert_eq!(
        describe(Some("ENG-1 Fix"), &sent).as_deref(),
        Some("ENG-1 Fix")
    );
    assert_eq!(describe(None, &[]), None);
}

#[test]
fn a_first_message_names_a_taskless_tab_and_its_worktree_branch_shows() {
    let mut m = model();
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!("an agent start");
    };
    let (link, _rx) = AgentLink::new();
    assert_eq!(m.agent_ready(id, link, Header::default(), None), Some(1));
    m.agent_mut(id).unwrap().origin.branch = Some("main".into());
    let live = |m: &SessionModel| m.live().into_iter().find(|l| l.tab == id).unwrap();
    assert_eq!(live(&m).branch.as_deref(), Some("main"), "the checkout");
    let mut w = OwnWorktree {
        repo: mono_core::domain::RepoId::new(),
        session: SessionId::new(),
        path: "/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into(),
        project: "/srv/acme/widget".into(),
        default_branch: "main".into(),
        branch: Some("mc/0a0b0c0d".into()),
    };
    m.set_worktree(id, w.clone());
    assert_eq!(live(&m).branch.as_deref(), Some("mc/0a0b0c0d"));
    assert_eq!(live(&m).about, None, "nothing sent yet");
    let done = |m: &mut SessionModel, seq| {
        let e = SessionEvent::Done {
            success: true,
            text: "ok".into(),
        };
        m.agent_out(id, 1, seq, Instant::now(), event(e));
    };
    done(&mut m, 1);
    m.send(id, "## Checkout\n- x\n\nWrite the README", Vec::new())
        .unwrap();
    assert_eq!(m.tab(id).unwrap().title, "Write the README");
    assert_eq!(live(&m).about.as_deref(), Some("Write the README"));
    done(&mut m, 2);
    m.send(id, "and the tests", Vec::new()).unwrap();
    assert_eq!(
        m.tab(id).unwrap().title,
        "Write the README",
        "only the first"
    );
    w.branch = None;
    m.set_worktree(id, w);
    assert_eq!(live(&m).branch.as_deref(), Some("detached"));
    let (mut m, id, _rx) = running();
    let e = SessionEvent::Done {
        success: true,
        text: "ok".into(),
    };
    m.agent_out(id, 1, 1, Instant::now(), event(e));
    m.send(id, "plain", Vec::new()).unwrap();
    assert_ne!(m.tab(id).unwrap().title, "plain", "a task keeps its title");
}

#[test]
fn a_stored_preamble_of_any_order_and_age_is_skipped_to_the_users_text() {
    let preambles = [
        "## Checkout\n- worktree: /srv/acme/.monochrome-worktrees/0a0b0c0d\n- branch: mc/0a0b0c0d\n- main checkout: /srv/acme (leave it alone)\n\nFix the login form",
        "[image/png]\n## Checkout\n- worktree: /srv/acme/w\n\n[image/png]\nFix the login form",
        "## Task\n**Add billing** (stage: doing)\nPurpose: ship it\n\n## Git state\n- head: on branch main\n- default branch: main\n\n## House rules\n- one\n\nFix the login form",
        "## Project memory\n- a fact\n\n## Skills (bodies on demand through `skill.get`)\nnone\n\nFix the login form",
        "## Mono: Laya\nChecks twice.\n\n## Memory\n- notes.md\n\n## Projects (git trees)\n- acme\n\nFix the login form",
        "## Git state\n- head: on branch main\n## Checkout\n- worktree: x\n\nFix the login form",
    ];
    for p in preambles {
        assert_eq!(about_line(p).as_deref(), Some("Fix the login form"), "{p}");
    }
    assert_eq!(about_line("## Checkout\n- worktree: x\n- branch: y"), None);
    assert_eq!(about_line("[image/png]"), None);
}

#[test]
fn an_ended_conversation_is_learned_from_before_its_worktree_retires() {
    let (mut m, id, _rx) = running();
    let dir = tempfile::tempdir().unwrap();
    let store = mono_core::store::Store::open(&dir.path().join("db")).unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "fake",
        "",
        time::OffsetDateTime::UNIX_EPOCH,
    )
    .unwrap();
    let session = rec.id();
    let w = OwnWorktree {
        repo: mono_core::domain::RepoId::new(),
        session,
        path: "/srv/acme/widget/.monochrome-worktrees/0a0b0c0d".into(),
        project: "/srv/acme/widget".into(),
        default_branch: "main".into(),
        branch: None,
    };
    let a = m.agent_mut(id).unwrap();
    a.wire.recorder = Some(rec);
    a.origin.resume_id = Some("sess_0001".into());
    a.origin.spawn_model = Some("m1".into());
    a.origin.cwd = Some(w.path.clone());
    m.set_worktree(id, w.clone());
    m.agent_mut(id).unwrap().learn_due = true;
    let _ = m.agent_out(
        id,
        1,
        1,
        Instant::now(),
        event(SessionEvent::Done {
            success: true,
            text: String::new(),
        }),
    );
    let fx = m.close(id);
    assert!(matches!(fx.first(), Some(Effect::Finish { .. })), "{fx:?}");
    let learn = fx.iter().find_map(|e| match e {
        Effect::Learn(l) => Some(l),
        _ => None,
    });
    assert_eq!(
        learn,
        Some(&Learn {
            tab: id,
            session,
            conversation: "sess_0001".into(),
            cwd: Some(w.path.clone()),
            model: Some("m1".into()),
            profile: None,
            then_retire: Some(w),
        })
    );
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::Retire(_))),
        "retired after the pass"
    );
}

#[test]
fn a_run_without_a_message_from_the_engineer_learns_nothing() {
    let (mut m, id, _rx) = running();
    let dir = tempfile::tempdir().unwrap();
    let store = mono_core::store::Store::open(&dir.path().join("db")).unwrap();
    let t0 = time::OffsetDateTime::UNIX_EPOCH;
    let a = m.agent_mut(id).unwrap();
    a.wire.recorder = Some(Recorder::begin(&store, dir.path(), None, "fake", "", t0).unwrap());
    a.origin.resume_id = Some("sess_0001".into());
    let _ = m.agent_out(
        id,
        1,
        1,
        Instant::now(),
        event(SessionEvent::Done {
            success: true,
            text: String::new(),
        }),
    );
    let fx = m.close(id);
    assert!(matches!(fx.first(), Some(Effect::Finish { .. })), "{fx:?}");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Learn(_))), "{fx:?}");
}

fn ask() -> ApprovalCard {
    ApprovalCard {
        question: false,
        run: 1,
        request_id: "id_1".into(),
        tool: "Run deploy?".into(),
        tool_name: "Run deploy?".into(),
        summary: String::new(),
        input: "deploy --prod".into(),
        cut: false,
        description: String::new(),
        front_since: None,
        details: Vec::new(),
        gate: None,
    }
}

#[test]
fn the_run_state_maps_to_the_avatar_state() {
    use crate::kit::avatar::State;
    let mut a = AgentTab::new(false);
    for (state, want) in [
        (RunState::Starting, State::Working),
        (RunState::Running, State::Working),
        (RunState::Done(true), State::Idle),
        (RunState::Done(false), State::Ended),
        (RunState::Stopped, State::Stopped),
        (RunState::Failed("boom".into()), State::Failed),
    ] {
        a.state = state.clone();
        assert_eq!(a.avatar_state(), want, "{state:?}");
    }
    a.state = RunState::Running;
    a.asks.approval.push_back(ask());
    assert_eq!(
        a.avatar_state(),
        State::Waiting,
        "a card waits for the engineer"
    );
    a.asks.questions.insert(
        "id_1".into(),
        QuestionAsk {
            questions: Vec::new(),
            given: Vec::new(),
        },
    );
    assert_eq!(
        a.avatar_state(),
        State::Question,
        "a question to answer waves with its own mark"
    );
    a.asks.questions.clear();
    a.state = RunState::Done(true);
    assert_eq!(
        a.avatar_state(),
        State::Idle,
        "an ask of a finished run is not a wait, and a seen turn does not sleep"
    );
    a.unseen = true;
    assert_eq!(a.avatar_state(), State::Done, "only an unseen one sleeps");
}

#[test]
fn the_sessions_list_carries_each_tabs_avatar_state_and_the_projects_face() {
    use crate::kit::avatar::{Animal, Face, State, auto_pick};
    let mut m = model();
    assert_eq!(
        m.face,
        Face {
            animal: auto_pick("acme"),
            plate: None
        },
        "until the project says"
    );
    m.face = Face {
        animal: Animal::Hedgehog,
        plate: Some(crate::theme::LANES[3]),
    };
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!("an agent start");
    };
    let live = m.live();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].tab, id);
    assert_eq!(live[0].face, m.face);
    assert_eq!(live[0].avatar, State::Working, "a fresh tab starts");
}

fn usage(id: &str, read: u64, output: Option<u64>) -> SessionEvent {
    SessionEvent::Usage(Box::new(mono_agents::harness::Usage {
        message_id: id.into(),
        request_id: None,
        model: None,
        input: 2,
        cache_read: read,
        cache_write: 10,
        output,
        at: None,
    }))
}

#[test]
fn the_header_keeps_each_request_and_fills_the_output_in() {
    let (mut m, id, _rx) = running();
    let t0 = Instant::now();
    m.agent_out(id, 1, 1, t0, event(usage("a", 100, None)));
    m.agent_out(id, 1, 2, t0, event(usage("b", 200, None)));
    m.agent_out(id, 1, 3, t0, event(usage("b", 0, Some(485))));
    let r = &m.agent(id).unwrap().header.requests;
    let got: Vec<(&str, u64, Option<u64>)> = r
        .iter()
        .map(|u| (u.message_id.as_str(), u.cache_read, u.output))
        .collect();
    assert_eq!(got, [("a", 100, None), ("b", 200, Some(485))]);
}

#[test]
fn the_status_bar_gauge_is_the_active_tabs_last_request() {
    let (mut m, id, _rx) = running();
    assert_eq!(m.gauge(), None, "no request yet");
    let t0 = Instant::now();
    m.agent_out(id, 1, 1, t0, event(usage("a", 100, None)));
    m.agent_out(id, 1, 2, t0, event(usage("b", 200, Some(9))));
    let g = m.gauge().unwrap();
    assert_eq!((g.read, g.write, g.fresh, g.out), (200, 10, 2, Some(9)));
    m.active = None;
    assert_eq!(m.gauge(), None, "no active tab");
}

fn request(id: &str, rq: &str) -> SessionEvent {
    SessionEvent::Usage(Box::new(mono_agents::harness::Usage {
        message_id: id.into(),
        request_id: Some(rq.into()),
        model: None,
        input: 2,
        cache_read: 1,
        cache_write: 1,
        output: None,
        at: None,
    }))
}

fn lookups(fx: &[Effect]) -> Vec<(Vec<String>, Lookup)> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Gateway {
                request_ids,
                lookup,
                ..
            } => Some((request_ids.clone(), *lookup)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_new_request_looks_up_the_ones_before_and_the_end_all() {
    let (mut m, id, _rx) = running();
    let t0 = Instant::now();
    assert!(
        lookups(&m.agent_out(id, 1, 1, t0, event(request("a", "req_a")))).is_empty(),
        "no session row: no lookup"
    );
    m.agent_mut(id).unwrap().session = Some(SessionId::new());
    assert_eq!(
        lookups(&m.agent_out(id, 1, 2, t0, event(request("b", "req_b")))),
        [(vec!["req_a".to_owned()], Lookup::Next)]
    );
    let done = SessionEvent::Done {
        success: true,
        text: String::new(),
    };
    assert_eq!(
        lookups(&m.agent_out(id, 1, 3, t0, event(done))),
        [(
            vec!["req_a".to_owned(), "req_b".to_owned()],
            Lookup::TurnEnd
        )]
    );
}

#[test]
fn a_found_request_is_seen_and_a_lost_one_missing_only_in_an_archive() {
    let (mut m, id, _rx) = running();
    let t0 = Instant::now();
    m.agent_out(id, 1, 1, t0, event(request("a", "req_a")));
    m.agent_out(id, 1, 2, t0, event(request("b", "req_b")));
    let seen = Gate::Seen {
        masked: vec![],
        body: "user:\nhi".into(),
    };
    let both = ["req_a".to_owned(), "req_b".to_owned()];
    let found = vec![("req_a".into(), Some(seen)), ("req_b".into(), None)];
    m.gated(id, &both, Ok(found), Lookup::Next);
    let pending = m.agent(id).unwrap().transcript.pending_gates();
    assert_eq!(pending, ["req_b"], "asked again later");
    let b = ["req_b".to_owned()];
    let lost = || Ok(vec![("req_b".into(), None)]);
    assert!(m.gated(id, &b, lost(), Lookup::Next).is_empty());
    m.gated(id, &b, lost(), Lookup::TurnEnd);
    assert_eq!(m.agent(id).unwrap().transcript.pending_gates(), ["req_b"]);
    m.gated(id, &b, lost(), Lookup::Archive);
    assert!(m.agent(id).unwrap().transcript.pending_gates().is_empty());
    assert!(m.gated(999, &[], Ok(vec![]), Lookup::Archive).is_empty());
}

#[test]
fn an_unreadable_archive_marks_its_requests_unread() {
    let (mut m, id, _rx) = running();
    let t0 = Instant::now();
    m.agent_out(id, 1, 1, t0, event(request("a", "req_a")));
    let a = ["req_a".to_owned()];
    m.gated(id, &a, Err("disk I/O error".into()), Lookup::Archive);
    let t = &m.agent(id).unwrap().transcript;
    assert_eq!(t.pending_gates(), ["req_a"], "a failed read is asked again");
    let (entries, _) = t.input();
    let gate = entries.iter().find_map(|e| match &**e {
        Entry::Request(r) => Some(r.gate.clone()),
        _ => None,
    });
    assert_eq!(gate, Some(Gate::Unread("disk I/O error".into())));
}

#[test]
fn a_question_cards_picks_toggle_and_its_text_is_kept() {
    let (mut m, id, _rx) = running();
    m.pick(id, "Red".into());
    m.pick(id, "Blue".into());
    m.pick(id, "Red".into());
    m.type_answer(id, "teal".into());
    let a = m.agent(id).unwrap();
    assert_eq!(a.asks.picks, ["Blue"]);
    assert_eq!(a.asks.typed, "teal");
    m.answer_card(id, 1, "nobody", "x", Instant::now());
    let a = m.agent(id).unwrap();
    assert!(
        a.asks.picks.is_empty() && a.asks.typed.is_empty(),
        "the card starts over"
    );
    m.pick(999, "x".into());
    m.type_answer(999, "x".into());
}

#[test]
fn a_stored_session_looks_its_requests_up_in_the_gateway() {
    use mono_agents::audit::{AuditStore, Entry as Row, Kind as Audit, Source};
    let session = SessionId::new();
    let replayed = vec![
        Replayed::Event(request("a", "req_a")),
        Replayed::Event(request("b", "req_b")),
        Replayed::Event(SessionEvent::Done {
            success: true,
            text: String::new(),
        }),
    ];
    let mut m = model();
    let fx = m.open_stored("t".into(), session, replayed, Origin::default());
    let id = m.active.unwrap();
    assert_eq!(
        lookups(&fx),
        [(
            vec!["req_a".to_owned(), "req_b".to_owned()],
            Lookup::Archive
        )]
    );
    let dir = tempfile::tempdir().unwrap();
    let store = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    let mut rq = Row::new(Audit::Request, "agent", "POST /v1/messages", "allowed")
        .with_source(Source::Proxy);
    rq.session = Some(session.0.to_string());
    let body = serde_json::json!({"messages": [{"role": "user", "content": "hi"}]});
    rq.payload = Some(
        serde_json::json!({"body": body.to_string(), "hits": [{"rule": "token", "excerpt": "****"}]})
            .to_string(),
    );
    let rq = store.append(rq).unwrap();
    let mut rs = Row::new(Audit::Response, "agent", "200", "status:200").with_source(Source::Proxy);
    rs.session = Some(session.0.to_string());
    rs.parent = Some(rq);
    rs.request_id = Some("req_a".into());
    store.append(rs).unwrap();
    store.flush().unwrap();
    let Some(Effect::Gateway {
        session: s,
        request_ids,
        lookup,
        ..
    }) = fx.iter().find(|e| matches!(e, Effect::Gateway { .. }))
    else {
        panic!("a lookup");
    };
    let found = transcript::gate::read(&store, s, request_ids);
    m.gated(id, request_ids, found, *lookup);
    let a = m.agent(id).unwrap();
    assert!(a.transcript.pending_gates().is_empty());
    let (entries, _) = a.transcript.input();
    let gates: Vec<&Gate> = entries
        .iter()
        .filter_map(|e| match &**e {
            Entry::Request(r) => Some(&r.gate),
            _ => None,
        })
        .collect();
    assert!(matches!(gates[0], Gate::Seen { masked, .. } if masked.len() == 1));
    assert_eq!(gates[1], &Gate::Missing);
}

#[test]
fn a_stored_session_reads_its_cache_and_the_reply_fills_the_tab() {
    let session = SessionId::new();
    let mut m = model();
    let fx = m.open_stored("t".into(), session, Vec::new(), Origin::default());
    let id = m.active.unwrap();
    let read: Vec<&str> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::Cache { id: t, session } if *t == id => Some(session.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(read, [session.0.to_string().as_str()]);
    assert!(m.active_cache().is_none());
    let state = mono_agents::audit::CacheState {
        ttl: None,
        last_response_at: time::OffsetDateTime::UNIX_EPOCH,
        expires_at: None,
        model: None,
        input: 1,
        cache_read: 0,
        cache_write: 0,
        rewrite_tokens: 1,
    };
    m.set_cache(id, Some(state.clone()));
    assert_eq!(m.active_cache(), Some(&state));
}

#[test]
fn a_finished_turn_reads_the_cache_of_its_session() {
    let (mut m, id, _rx) = running();
    let session = SessionId::new();
    m.agent_mut(id).unwrap().session = Some(session);
    let done = SessionEvent::Done {
        success: true,
        text: "ok".into(),
    };
    let fx = m.agent_out(id, 1, 1, Instant::now(), event(done));
    assert!(
        fx.iter().any(
            |e| matches!(e, Effect::Cache { id: t, session: s } if *t == id && *s == session.0.to_string())
        ),
        "{fx:?}"
    );
    let usage = m.agent_out(
        id,
        1,
        2,
        Instant::now(),
        event(SessionEvent::Thinking { text: "x".into() }),
    );
    assert!(
        !usage.iter().any(|e| matches!(e, Effect::Cache { .. })),
        "not on every event"
    );
}

#[test]
fn a_response_inside_a_long_turn_reads_the_cache_again() {
    let (mut m, id, _rx) = running();
    let session = SessionId::new();
    m.agent_mut(id).unwrap().session = Some(session);
    let fx = m.agent_out(id, 1, 1, Instant::now(), event(usage("msg_1", 100, None)));
    assert!(
        fx.iter().any(
            |e| matches!(e, Effect::Cache { id: t, session: s } if *t == id && *s == session.0.to_string())
        ),
        "a resumed session must not show the cache it had before the pause: {fx:?}"
    );
}

#[test]
fn a_lost_lease_says_so_refuses_writes_and_marks_the_tab_once() {
    let (mut m, id, _rx) = running();
    let session = SessionId::new();
    m.agent_mut(id).unwrap().session = Some(session);
    let why = "the session is live on device desktop-19c2 until 15:00";
    assert!(m.lose("someone-else", why).is_empty());
    let _ = m.lose(&session.0.to_string(), why);
    let a = m.agent(id).unwrap();
    assert_eq!(a.activity(), (Mark::Failed, LEASE_LOST.to_owned()), "AZ1");
    assert!(!a.sendable(), "the composer is read-only");
    assert_eq!(
        a.lost.as_deref(),
        Some(format!("read-only: {why}").as_str())
    );
    let refused = refused_line(why);
    assert_eq!(
        a.refused.as_deref(),
        Some(refused.as_str()),
        "AZ1 head line"
    );
    let (entries, _) = a.transcript.input();
    assert!(
        !entries
            .iter()
            .any(|e| matches!(&**e, Entry::Error(t) if *t == refused)),
        "drawn first, not appended to the end"
    );
    let again = m.lose(&session.0.to_string(), why);
    assert!(again.is_empty(), "once");
    assert!(m.title_of_session(&session.0.to_string()).is_some());
}

fn finish(m: &mut SessionModel, id: TabId, run: u64, seq: u64) {
    let done = SessionEvent::Done {
        success: true,
        text: "ok".into(),
    };
    m.agent_out(id, run, seq, Instant::now(), event(done));
}

fn hidden() -> (SessionModel, TabId, TabId) {
    use crate::kit::avatar::State;
    let (mut m, first, _rx) = running();
    let Effect::StartAgent { id: second, .. } = m.start_agent("claude", false) else {
        panic!("an agent start");
    };
    assert!(!m.shown(first) && m.shown(second));
    assert_eq!(m.agent(first).unwrap().avatar_state(), State::Working);
    (m, first, second)
}

#[test]
fn a_turn_that_finishes_on_a_hidden_tab_sleeps_until_the_tab_is_opened() {
    use crate::kit::avatar::State;
    let (mut m, first, _second) = hidden();
    finish(&mut m, first, 1, 1);
    let a = m.agent(first).unwrap();
    assert_eq!(a.state, RunState::Done(true));
    assert!(a.unseen);
    assert_eq!(a.avatar_state(), State::Done, "it sleeps");
    assert_eq!(m.live()[0].avatar, State::Done, "the list says so too");
    m.select(first);
    let a = m.agent(first).unwrap();
    assert!(!a.unseen, "opening the tab wakes it");
    assert_eq!(a.avatar_state(), State::Idle, "it sits, done is read");
    assert_eq!(a.state, RunState::Done(true), "the state is the same");
}

#[test]
fn the_tab_on_screen_never_falls_asleep() {
    use crate::kit::avatar::State;
    let (mut m, id, _rx) = running();
    assert!(m.shown(id));
    finish(&mut m, id, 1, 1);
    let a = m.agent(id).unwrap();
    assert!(!a.unseen);
    assert_eq!(a.avatar_state(), State::Idle);
}

#[test]
fn a_split_tab_counts_as_opened_and_so_does_a_tab_that_becomes_active_by_a_close() {
    use crate::kit::avatar::State;
    let (mut m, first, second) = hidden();
    finish(&mut m, first, 1, 1);
    assert!(m.agent(first).unwrap().unseen);
    m.split(Axis::Row);
    assert!(m.shown(first));
    assert!(!m.agent(first).unwrap().unseen, "a split shows it");
    let (mut m, first, second2) = hidden();
    finish(&mut m, first, 1, 1);
    assert_eq!(m.agent(first).unwrap().avatar_state(), State::Done);
    m.close(second2);
    assert_eq!(m.active, Some(first));
    assert!(
        !m.agent(first).unwrap().unseen,
        "closing the front one opens it"
    );
    let _ = second;
}

#[test]
fn a_failed_turn_and_a_new_turn_do_not_sleep() {
    use crate::kit::avatar::State;
    let (mut m, first, _second) = hidden();
    let failed = SessionEvent::Done {
        success: false,
        text: "no".into(),
    };
    m.agent_out(first, 1, 1, Instant::now(), event(failed));
    let a = m.agent(first).unwrap();
    assert!(!a.unseen);
    assert_eq!(a.avatar_state(), State::Ended, "ended and dimmed, not done");
    let (mut m, first, _second) = hidden();
    finish(&mut m, first, 1, 1);
    assert!(m.agent(first).unwrap().unseen);
    m.send(first, "next", Vec::new()).unwrap();
    assert_eq!(
        m.agent(first).unwrap().avatar_state(),
        State::Working,
        "a new turn types"
    );
}

#[test]
fn the_branch_outcome_updates_the_tabs_branch_and_the_agent_line() {
    use mono_agents::session_branch::Outcome;
    let (mut m, id, _rx) = running();
    m.agent_mut(id).unwrap().origin.branch = Some("feat".into());
    let (lead, fx) = m.branch_outcome(id, &Ok(Outcome::Keep));
    assert_eq!((lead, fx.is_empty()), (None, true));
    let (lead, _) = m.branch_outcome(id, &Ok(Outcome::Dirty));
    assert_eq!(lead, None, "a warning, no switch");
    assert_eq!(
        m.agent(id).unwrap().origin.work_branch().as_deref(),
        Some("feat")
    );
    let (lead, _) = m.branch_outcome(id, &Ok(Outcome::Switched("eng-2-next".into())));
    assert_eq!(lead.as_deref(), Some("now on branch eng-2-next"));
    assert_eq!(
        m.agent(id).unwrap().origin.work_branch().as_deref(),
        Some("eng-2-next"),
        "the label reads the one source"
    );
    let (lead, _) = m.branch_outcome(id, &Err("no remote".into()));
    assert_eq!(lead, None);
}

fn pass_row() -> crate::views::memory::model::PassRow {
    use mono_core::memory::Kind;
    crate::views::memory::model::PassRow {
        share: Vec::new(),
        id: 11,
        when: String::new(),
        added: vec![(Kind::Note, "fresh".into())],
        replaced: vec![(Kind::Decision, "old words".into(), "new words".into())],
        removed: vec![],
    }
}

#[test]
fn a_learned_pass_ends_the_transcript_and_undo_asks_for_it_once() {
    let (mut m, id, _rx) = running();
    assert!(m.learned(id, None).is_empty(), "no pass, no row");
    let _ = m.learned(id, Some(pass_row()));
    let a = m.agent(id).unwrap();
    let last = a.transcript.len() - 1;
    assert_eq!(a.transcript.pass_id(last), Some(11));
    let fx = m.undo_pass(id, last);
    assert!(matches!(fx.as_slice(), [Effect::UndoPass { pass: 11, .. }]));
    assert!(m.undo_pass(id, last + 1).is_empty(), "no such row");
    m.pass_undone(id, last, Ok("undone".into()));
    assert_eq!(m.agent(id).unwrap().transcript.pass_id(last), None, "done");
    assert!(m.undo_pass(id, last).is_empty(), "undone once");
}

#[test]
fn a_failed_undo_is_said_in_the_transcript() {
    let (mut m, id, _rx) = running();
    m.learned(id, Some(pass_row()));
    let last = m.agent(id).unwrap().transcript.len() - 1;
    m.pass_undone(id, last, Err("the pass was undone already".into()));
    let a = m.agent(id).unwrap();
    assert_eq!(a.transcript.pass_id(last), Some(11), "still offered");
    let (entries, _) = a.transcript.input();
    assert!(matches!(
        &**entries.last().unwrap(),
        transcript::Entry::Note(t) if t.ends_with("the pass was undone already")
    ));
}

#[test]
fn initials_are_the_first_letters_of_two_words() {
    assert_eq!(super::initials("Acme Dev"), "AD");
    assert_eq!(super::initials("acme  van dev"), "AV");
    assert_eq!(super::initials("alice"), "A");
    assert_eq!(super::initials(""), "");
}

#[test]
fn a_shell_wants_the_mouse_when_its_app_asks_and_capture_toggles() {
    let mut m = model();
    m.new_shell();
    let id = m.active.unwrap();
    let shell = |m: &SessionModel| match &m.tab(id).unwrap().kind {
        Kind::Shell(s) => (s.wants_mouse(), s.mouse_off),
        Kind::Agent(_) => unreachable!(),
    };
    assert_eq!(shell(&m), (false, false));
    let frame = GridSnap {
        mouse: Some(super::super::grid::MouseMode::default()),
        ..GridSnap::default()
    };
    m.frame(id, Arc::new(frame));
    assert_eq!(shell(&m), (true, false));
    m.toggle_mouse(id);
    assert_eq!(shell(&m), (true, true));
    m.toggle_mouse(4242);
}

#[test]
fn stopping_a_running_command_tells_the_agent_why_and_only_for_that_command() {
    let (mut m, id, mut rx) = running();
    let t0 = Instant::now();
    let call = SessionEvent::ToolCall {
        id: "toolu_01".into(),
        name: "Bash".into(),
        input: serde_json::json!({ "command": "ssh acme-01 'uptime'", "description": "Check uptime" }),
    };
    m.agent_out(id, 1, 1, t0, event(call));
    let entry = m.agent(id).unwrap().transcript.len() - 1;
    assert_eq!(
        m.running_command(id, entry),
        None,
        "no pid, nothing to stop"
    );
    m.set_pid(id, Some(4242));
    assert_eq!(
        m.running_command(id, entry),
        Some((4242, "ssh acme-01 'uptime'".to_owned()))
    );
    assert_eq!(m.running_command(id, entry + 1), None);
    m.tell_agent(id, &stopped_by_owner("ssh acme-01 'uptime'"));
    let sent = std::iter::from_fn(|| rx.try_recv().ok()).find_map(|c| match c {
        Cmd::Send(text, _) => Some(text),
        _ => None,
    });
    let sent = sent.expect("the agent is told");
    assert!(
        sent.contains("ssh acme-01 'uptime'") && sent.contains("find out why"),
        "{sent}"
    );
    let done = SessionEvent::ToolResult {
        id: "toolu_01".into(),
        content: "Exit code 144".into(),
        is_error: true,
    };
    m.agent_out(id, 1, 2, t0, event(done));
    assert_eq!(
        m.running_command(id, entry),
        None,
        "an ended command has no buttons"
    );
}

#[test]
fn closing_a_working_agent_hides_its_tab_and_keeps_it_running() {
    let (mut m, id, _rx) = running();
    m.new_shell();
    let shell = m.active.unwrap();
    m.select(id);
    let fx = m.close(id);
    assert!(fx.is_empty(), "nothing stops: {fx:?}");
    assert_eq!(m.active, Some(shell), "a visible tab takes its place");
    let a = m.agent(id).expect("the tab is kept");
    assert_eq!(a.state, RunState::Running);
    assert!(a.wire.link.is_some(), "the agent still runs");
    let live = m.live();
    assert!(
        live.iter().any(|t| t.tab == id && t.hidden),
        "listed as hidden"
    );
    m.select(id);
    assert_eq!(m.active, Some(id));
    assert!(!m.tab(id).unwrap().hidden, "opening it shows the tab again");
}

#[test]
fn closing_an_idle_agent_still_ends_it() {
    let (mut m, id, _rx) = running();
    let _ = m.agent_out(
        id,
        1,
        1,
        Instant::now(),
        event(SessionEvent::Done {
            success: true,
            text: String::new(),
        }),
    );
    let _ = m.close(id);
    assert!(m.tab(id).is_none(), "an idle agent closes as before");
}
