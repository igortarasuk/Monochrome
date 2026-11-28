use time::macros::datetime;

use super::*;
use crate::domain::Session;
use crate::redact::Redacted;

const MEMORY_FIX: &str = include_str!("../../../../../../tests/fixtures/claude/memory-fix.jsonl");
const AT: OffsetDateTime = datetime!(2026-11-14 10:00 UTC);

#[test]
fn a_line_that_is_no_json_is_a_raw_event() {
    assert_eq!(shape("plain words").kind, "raw");
    assert_eq!(
        shape("{\"type\":\"rate_limit_event\"}").kind,
        "rate_limit_event"
    );
}

#[test]
fn a_logged_session_is_back_filled_once_from_its_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let id = SessionId::new();
    let path = sessions::transcript_path(dir.path(), id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, MEMORY_FIX).unwrap();
    let row = Session {
        id,
        workstream: None,
        harness: "claude".into(),
        model: "m".into(),
        started_at: AT,
        ended_at: None,
        transcript_path: path,
    };
    sessions::insert(store.conn(), &row).unwrap();
    let home = Home::new("/home/acme");
    let first = MEMORY_FIX.lines().next().unwrap();
    log_line(
        &store,
        &mut Causes::default(),
        &home,
        (id, 0),
        &Redacted::archive(first),
        AT,
    )
    .unwrap();
    let kept: Vec<&str> = MEMORY_FIX
        .lines()
        .filter(|l| !UNLOGGED.contains(&shape(l).kind.as_str()))
        .collect();
    let filled = backfill(&store, &home, AT).unwrap();
    let all = after(store.conn(), id, None).unwrap();
    assert_eq!(all.len(), kept.len());
    assert_eq!(filled.events, kept.len() - 1);
    assert_eq!(filled.sessions, 1);
    for (e, line) in all.iter().zip(&kept) {
        assert_eq!(e.body, home.mask(line));
    }
    for e in all.iter().filter(|e| e.kind == TOOL_RESULT) {
        let call = &shape(&e.body).results[0];
        let parent = all.iter().find(|p| Some(&p.id) == e.parent.as_ref());
        assert!(parent.is_some_and(|p| shape(&p.body).calls.contains(call)));
    }
    assert_eq!(backfill(&store, &home, AT).unwrap(), Backfilled::default());
    store.conn().execute("DELETE FROM event_tail", []).unwrap();
    assert_eq!(
        backfill(&store, &home, AT).unwrap().events,
        0,
        "a line is logged once"
    );
}
