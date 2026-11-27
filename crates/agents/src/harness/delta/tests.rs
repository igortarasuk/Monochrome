use std::io::Cursor;
use std::sync::{Arc, Mutex};

use mono_core::store::Store;
use mono_core::store::events::{Event, after};
use time::macros::datetime;

use super::*;
use crate::harness::claude::{events_of, marked_message};
use crate::harness::{SessionEvent, pump, transcript::Recorder};

const MEMORY_FIX: &str = include_str!("../../../../../tests/fixtures/claude/memory-fix.jsonl");
const SUBAGENTS: &str = include_str!("../../../../../tests/fixtures/claude/subagents.jsonl");
const SUBAGENTS_SAID: &str =
    include_str!("../../../../../tests/fixtures/claude/subagents-stdin.jsonl");
const TWO_TURNS: &str = include_str!("../../../../../tests/fixtures/claude/two-turns.jsonl");

struct Locked(Arc<Mutex<Store>>);

impl StoreAccess for Locked {
    fn with(&self, f: &mut dyn FnMut(&Store)) -> bool {
        f(&self.0.lock().unwrap());
        true
    }
}

struct Run {
    store: Arc<Mutex<Store>>,
    rec: Recorder,
    dir: tempfile::TempDir,
}

fn session(home: &str) -> Run {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let at = datetime!(2026-11-14 09:00 UTC);
    let rec = Recorder::begin(&store, dir.path(), None, "claude", "m", at).unwrap();
    let store = Arc::new(Mutex::new(store));
    let log = EventLog::new(Arc::new(Locked(store.clone())), Home::new(home));
    Run {
        store,
        rec: rec.with_events(log),
        dir,
    }
}

fn said(text: &str) -> String {
    let v: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    v["message"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn turn(r: &Run, message: &str, out: &str) {
    r.rec.append(&marked_message(message, &[])).unwrap();
    let mut emit = |_: SessionEvent| true;
    pump(
        Cursor::new(out.to_owned()),
        Some(&r.rec),
        &mut events_of,
        &mut emit,
    );
}

fn logged(r: &Run) -> Vec<Event> {
    r.rec.flush_events();
    after(r.store.lock().unwrap().conn(), r.rec.id(), None).unwrap()
}

fn by_id<'a>(all: &'a [Event], id: Option<&RecordId>) -> Option<&'a Event> {
    id.and_then(|id| all.iter().find(|e| &e.id == id))
}

fn holds_call(e: &Event, call: &str) -> bool {
    shape(&e.body).calls.iter().any(|c| c == call)
}

#[test]
fn every_line_but_partials_becomes_one_masked_event_in_order() {
    let r = session("/home/acme");
    turn(&r, "fix the memory dir", MEMORY_FIX);
    let all = logged(&r);
    let jsonl = std::fs::read_to_string(r.rec.path()).unwrap();
    let kept: Vec<&str> = jsonl
        .lines()
        .filter(|l| shape(l).kind != "stream_event")
        .collect();
    assert_eq!(all.len(), kept.len());
    for (e, line) in all.iter().zip(&kept) {
        assert_eq!(e.body, Home::new("/home/acme").mask(line));
        assert!(!e.body.contains("/home/acme/"), "{}", e.body);
    }
    assert!(
        MEMORY_FIX.contains("/home/acme/"),
        "the fixture holds home paths"
    );
    assert!(all.windows(2).all(|w| w[0].id.clock < w[1].id.clock));
    assert!(all.iter().all(|e| e.session == r.rec.id()));
    let kinds: Vec<&str> = all.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds[..2], [MESSAGE, "system/init"]);
    assert_eq!(kinds.last(), Some(&"result/success"));
    assert_eq!(kinds.iter().filter(|k| **k == TOOL_RESULT).count(), 7);
}

#[test]
fn causes_link_results_to_calls_answers_to_what_came_before_and_the_end_to_the_message() {
    let r = session("/home/acme");
    turn(&r, "fix the memory dir", MEMORY_FIX);
    let all = logged(&r);
    let message = &all[0];
    assert_eq!(message.parent, None);
    for e in all.iter().filter(|e| e.kind == TOOL_RESULT) {
        let call = &shape(&e.body).results[0];
        let parent = by_id(&all, e.parent.as_ref()).unwrap();
        assert!(holds_call(parent, call), "{call}");
        assert_eq!(parent.kind, "assistant");
    }
    for e in all.iter().filter(|e| e.kind == "assistant") {
        let parent = by_id(&all, e.parent.as_ref()).unwrap();
        assert!(
            parent.kind == MESSAGE || parent.kind == TOOL_RESULT,
            "{}",
            parent.kind
        );
        assert!(parent.id.clock < e.id.clock);
        assert!(
            e.request_id
                .as_deref()
                .is_some_and(|q| q.starts_with("req_"))
        );
    }
    let end = all.last().unwrap();
    assert_eq!(end.parent.as_ref(), Some(&message.id));
    let first_answer = all.iter().find(|e| e.kind == "assistant").unwrap();
    assert_eq!(first_answer.parent.as_ref(), Some(&message.id));
}

#[test]
fn a_subagents_lines_hang_under_the_task_call_that_started_it() {
    let r = session("/home/acme");
    turn(&r, &said(SUBAGENTS_SAID), SUBAGENTS);
    let all = logged(&r);
    let under: Vec<&Event> = all
        .iter()
        .filter(|e| shape(&e.body).under.is_some())
        .collect();
    assert!(under.len() >= 6, "{}", under.len());
    for e in under {
        let s = shape(&e.body);
        let parent = by_id(&all, e.parent.as_ref()).unwrap();
        let want = s
            .results
            .first()
            .unwrap_or_else(|| s.under.as_ref().unwrap());
        assert!(holds_call(parent, want), "{} -> {want}", e.kind);
    }
    let end = all.last().unwrap();
    assert_eq!(end.kind, "result/success");
    assert_eq!(end.parent.as_ref(), Some(&all[0].id));
    assert_eq!(all[0].kind, MESSAGE);
}

#[test]
fn a_second_turn_ends_on_its_own_message() {
    let r = session("/home/acme");
    let mut turns = TWO_TURNS.split_inclusive('\n');
    let first: String = turns.by_ref().take(6).collect();
    let second: String = turns.collect();
    turn(&r, "one", &first);
    turn(&r, "two", &second);
    let all = logged(&r);
    let messages: Vec<&Event> = all.iter().filter(|e| e.kind == MESSAGE).collect();
    let ends: Vec<&Event> = all.iter().filter(|e| e.kind == "result/success").collect();
    assert_eq!((messages.len(), ends.len()), (2, 2));
    assert_eq!(ends[0].parent.as_ref(), Some(&messages[0].id));
    assert_eq!(ends[1].parent.as_ref(), Some(&messages[1].id));
}

#[test]
fn a_closed_store_loses_events_but_never_the_transcript() {
    struct Shut;
    impl StoreAccess for Shut {
        fn with(&self, _: &mut dyn FnMut(&Store)) -> bool {
            false
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let at = datetime!(2026-11-14 09:00 UTC);
    let rec = Recorder::begin(&store, dir.path(), None, "claude", "m", at)
        .unwrap()
        .with_events(EventLog::new(Arc::new(Shut), Home::default()));
    rec.append(&marked_message("hi", &[])).unwrap();
    rec.append("{\"type\":\"result\",\"subtype\":\"success\"}")
        .unwrap();
    rec.flush_events();
    assert_eq!(
        std::fs::read_to_string(rec.path()).unwrap().lines().count(),
        2
    );
    assert!(after(store.conn(), rec.id(), None).unwrap().is_empty());
}

#[test]
fn a_line_that_is_no_json_is_a_raw_event() {
    assert_eq!(shape("plain words").kind, "raw");
    assert_eq!(
        shape("{\"type\":\"rate_limit_event\"}").kind,
        "rate_limit_event"
    );
}

fn pumped(rec: &Recorder, message: &str, out: &str) {
    rec.append(&marked_message(message, &[])).unwrap();
    let mut emit = |_: SessionEvent| true;
    pump(
        Cursor::new(out.to_owned()),
        Some(rec),
        &mut events_of,
        &mut emit,
    );
}

fn kept_lines(jsonl: &str) -> Vec<&str> {
    jsonl
        .lines()
        .filter(|l| !UNLOGGED.contains(&shape(l).kind.as_str()))
        .collect()
}

#[test]
fn lines_the_writer_never_logged_are_back_filled_once_from_the_transcript() {
    let r = session("/home/acme");
    pumped(&r.rec, "fix the memory dir", MEMORY_FIX);
    r.rec.flush_events();
    let first = logged(&r).len();
    let at = datetime!(2026-11-14 10:00 UTC);
    let unlogged = {
        let store = r.store.lock().unwrap();
        Recorder::reopen(&store, r.dir.path(), r.rec.id()).unwrap()
    };
    r.rec.append_conversation("id_0003").unwrap();
    pumped(&unlogged, "and the subagents", SUBAGENTS);
    assert_eq!(logged(&r).len(), first, "the second turn went unlogged");
    let filled = backfill(&r.store.lock().unwrap(), &Home::new("/home/acme"), at).unwrap();
    let all = logged(&r);
    let jsonl = std::fs::read_to_string(r.rec.path()).unwrap();
    let kept = kept_lines(&jsonl);
    assert_eq!(all.len(), kept.len());
    assert_eq!(filled.events, all.len() - first);
    assert_eq!(filled.sessions, 1);
    for (e, line) in all.iter().zip(&kept) {
        assert_eq!(e.body, Home::new("/home/acme").mask(line));
    }
    let messages: Vec<&Event> = all.iter().filter(|e| e.kind == MESSAGE).collect();
    assert_eq!(messages.len(), 2);
    assert_eq!(all.last().unwrap().parent.as_ref(), Some(&messages[1].id));
    for e in all.iter().filter(|e| e.kind == TOOL_RESULT) {
        let call = &shape(&e.body).results[0];
        assert!(holds_call(by_id(&all, e.parent.as_ref()).unwrap(), call));
    }
    let store = r.store.lock().unwrap();
    assert_eq!(
        backfill(&store, &Home::default(), at).unwrap(),
        Backfilled::default()
    );
    store.conn().execute("DELETE FROM event_tail", []).unwrap();
    let again = backfill(&store, &Home::default(), at).unwrap();
    assert_eq!(again.events, 0, "a line is logged once");
    drop(store);
    assert_eq!(logged(&r).len(), kept.len());
}

#[test]
fn a_writer_dropped_without_waiting_still_writes_everything_before_exit() {
    let r = session("/home/acme");
    let Run { store, rec, dir } = r;
    pumped(&rec, "fix the memory dir", MEMORY_FIX);
    let id = rec.id();
    let path = rec.path().to_owned();
    drop(rec);
    let _keep = dir;
    assert_eq!(drain_all(Duration::from_secs(10)), 0);
    let all = after(store.lock().unwrap().conn(), id, None).unwrap();
    let jsonl = std::fs::read_to_string(path).unwrap();
    assert_eq!(all.len(), kept_lines(&jsonl).len());
}

#[test]
fn a_live_writer_is_flushed_by_the_exit_drain() {
    let r = session("/home/acme");
    pumped(&r.rec, "fix the memory dir", MEMORY_FIX);
    assert_eq!(drain_all(Duration::from_secs(10)), 0);
    let all = after(r.store.lock().unwrap().conn(), r.rec.id(), None).unwrap();
    let jsonl = std::fs::read_to_string(r.rec.path()).unwrap();
    assert_eq!(all.len(), kept_lines(&jsonl).len());
}
