use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mono_core::store::Store;
use time::macros::datetime;

use super::claude::{events_of, parse_line};
use super::fake::FakeHarness;
use super::*;

const FIXTURE: &str = include_str!("../../../../tests/fixtures/claude/session.jsonl");

fn read_lines(input: &[u8], cap: usize) -> Vec<Line> {
    let mut r = Cursor::new(input.to_vec());
    let mut out = Vec::new();
    loop {
        let l = read_line(&mut r, cap).unwrap();
        if l == Line::Eof {
            return out;
        }
        out.push(l);
    }
}

fn text(s: &str) -> Line {
    Line::Text(s.into())
}

fn run(input: &str, rec: Option<&Recorder>) -> (Vec<SessionEvent>, Pumped) {
    let mut got = Vec::new();
    let mut emit = |e: SessionEvent| {
        got.push(e);
        true
    };
    let p = pump(
        Cursor::new(input.to_owned()),
        rec,
        &mut events_of,
        &mut emit,
    );
    (got, p)
}

#[test]
fn read_line_splits_on_newline_and_drops_carriage_return() {
    assert_eq!(
        read_lines(b"a\nb\r\n\nc", 100),
        [text("a"), text("b"), text(""), text("c")]
    );
    assert_eq!(read_lines(b"", 100), []);
    assert_eq!(read_lines(b"\n", 100), [text("")]);
}

#[test]
fn read_line_skips_the_rest_of_an_overlong_line() {
    assert_eq!(
        read_lines(b"abcdef\nok\n", 3),
        [Line::Overlong("abc".into()), text("ok")]
    );
    assert_eq!(read_lines(b"abc\n", 3), [text("abc")]);
    assert_eq!(read_lines(b"abcdef", 3), [Line::Overlong("abc".into())]);
}

#[test]
fn an_overlong_line_keeps_only_a_prefix_of_the_cap_or_less() {
    let long = "x".repeat(PREFIX_MAX * 3);
    let input = format!("{long}\nok\n");
    let got = read_lines(input.as_bytes(), PREFIX_MAX * 2);
    assert_eq!(got, [Line::Overlong("x".repeat(PREFIX_MAX)), text("ok")]);
}

#[test]
fn the_overlong_tap_sees_the_prefix_and_the_error_is_still_emitted() {
    let long = "x".repeat(LINE_MAX + 1);
    let input = format!("{{\"head\":1}}{long}\n");
    let seen = std::cell::RefCell::new(Vec::new());
    let tap = |p: &str| seen.borrow_mut().push(p.len());
    let mut got = Vec::new();
    let mut emit = |e: SessionEvent| {
        got.push(e);
        true
    };
    let masks = Masks {
        overlong: Some(&tap),
        ..Masks::default()
    };
    pump_masked(Cursor::new(input), None, &mut events_of, masks, &mut emit);
    assert_eq!(*seen.borrow(), [PREFIX_MAX]);
    assert!(matches!(&got[..], [SessionEvent::Error { message }] if message.contains("dropped")));
}

#[test]
fn read_line_handles_lines_split_across_reads() {
    let mut r = std::io::BufReader::with_capacity(2, Cursor::new(b"hello\nworld\n".to_vec()));
    assert_eq!(read_line(&mut r, 100).unwrap(), text("hello"));
    assert_eq!(read_line(&mut r, 100).unwrap(), text("world"));
    assert_eq!(read_line(&mut r, 100).unwrap(), Line::Eof);
    let mut r = std::io::BufReader::with_capacity(2, Cursor::new(b"abcdefgh\nz\n".to_vec()));
    assert_eq!(
        read_line(&mut r, 5).unwrap(),
        Line::Overlong("abcde".into())
    );
    assert_eq!(read_line(&mut r, 5).unwrap(), text("z"));
}

#[test]
fn lossy_replaces_bad_utf8_and_trailing_cr() {
    assert_eq!(lossy(b"a\xffb\r\r"), "a\u{fffd}b");
}

#[test]
fn raw_record_is_a_json_object() {
    let v: serde_json::Value = serde_json::from_str(&raw_record("a \"b\"")).unwrap();
    assert_eq!(
        (v["type"].as_str(), v["text"].as_str()),
        (Some("raw"), Some("a \"b\""))
    );
}

#[test]
fn pty_eof_is_errno_five() {
    assert!(is_pty_eof(&std::io::Error::from_raw_os_error(5)));
    assert!(!is_pty_eof(&std::io::Error::from(
        std::io::ErrorKind::Other
    )));
}

#[test]
fn pump_maps_the_whole_fixture_and_sees_done() {
    let (events, p) = run(FIXTURE, None);
    assert_eq!(
        p,
        Pumped {
            done: true,
            ended: Ended::Closed
        }
    );
    let want: Vec<SessionEvent> = FIXTURE
        .lines()
        .flat_map(|l| events_of(l).unwrap())
        .collect();
    assert_eq!(events, want);
}

#[test]
fn pump_passes_non_json_lines_on_as_text_and_skips_blank_ones() {
    let (events, p) = run("hello\n\n   \n{\"type\":\"nope\"}\n42\n", None);
    assert_eq!(
        events,
        [
            SessionEvent::Text {
                text: "hello".into()
            },
            SessionEvent::Text { text: "42".into() },
        ]
    );
    assert!(!p.done);
}

#[test]
fn pump_stops_when_nobody_listens() {
    let mut n = 0;
    let mut emit = |_: SessionEvent| {
        n += 1;
        n < 2
    };
    let p = pump(
        Cursor::new("a\nb\nc\n".to_owned()),
        None,
        &mut events_of,
        &mut emit,
    );
    assert_eq!(
        p,
        Pumped {
            done: false,
            ended: Ended::Dropped
        }
    );
    assert_eq!(n, 2);
}

struct Broken;

impl std::io::Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }
}

#[test]
fn pump_reports_a_read_failure_once_without_the_error_text() {
    let mut got = Vec::new();
    let mut emit = |e: SessionEvent| {
        got.push(e);
        true
    };
    let p = pump(
        std::io::BufReader::new(Broken),
        None,
        &mut events_of,
        &mut emit,
    );
    assert_eq!(p.ended, Ended::Failed);
    assert_eq!(got.len(), 1);
    let SessionEvent::Error { message } = &got[0] else {
        panic!("{got:?}")
    };
    assert!(message.contains("BrokenPipe"), "{message}");
}

struct Eio;

impl std::io::Read for Eio {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from_raw_os_error(5))
    }
}

#[test]
fn pump_treats_pty_eof_as_a_close() {
    let mut emit = |_: SessionEvent| true;
    let p = pump(
        std::io::BufReader::new(Eio),
        None,
        &mut events_of,
        &mut emit,
    );
    assert_eq!(
        p,
        Pumped {
            done: false,
            ended: Ended::Closed
        }
    );
}

#[test]
fn pump_records_every_line_and_reports_a_failing_transcript_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "h",
        "m",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    let (events, _) = run(
        "noise\n{\"type\":\"result\",\"result\":\"ok\"}\n",
        Some(&rec),
    );
    assert_eq!(events.len(), 2);
    assert_eq!(
        std::fs::read_to_string(rec.path()).unwrap().lines().count(),
        2
    );

    let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
    let Ok(full) = full else { return };
    let bad = rec.redirect(full);
    let (events, p) = run("a\nb\nc\n", Some(&bad));
    let errors = events
        .iter()
        .filter(|e| e.kind() == EventKind::Error)
        .count();
    assert_eq!(errors, 1, "{events:?}");
    assert_eq!(events.len(), 4);
    assert_eq!(p.ended, Ended::Closed);
}

struct Counting {
    sent: Arc<Mutex<Vec<String>>>,
    kills: Arc<AtomicUsize>,
    fail: bool,
}

impl Input for Counting {
    fn send(&mut self, text: &str, _images: &[Attachment]) -> std::io::Result<String> {
        if self.fail {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        }
        self.sent.lock().unwrap().push(text.to_owned());
        Ok(format!("{{\"sent\":\"{text}\"}}"))
    }

    fn control(&mut self, change: &Change) -> std::io::Result<String> {
        if self.fail {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        }
        self.sent.lock().unwrap().push(format!("{change:?}"));
        Ok(crate::harness::claude::control_line(7, change))
    }

    fn answer(&mut self, request_id: &str, answer: &Permission) -> std::io::Result<String> {
        if self.fail {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        }
        self.sent
            .lock()
            .unwrap()
            .push(format!("{request_id} {answer:?}"));
        let input = serde_json::json!({"command": "ls"});
        Ok(crate::harness::claude::permission_line(
            request_id, answer, &input,
        ))
    }

    fn kill(&mut self) -> bool {
        self.kills.fetch_add(1, Ordering::SeqCst);
        true
    }
}

fn counting(
    fail: bool,
    rec: Option<Recorder>,
) -> (Session, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let kills = Arc::new(AtomicUsize::new(0));
    let input = Counting {
        sent: sent.clone(),
        kills: kills.clone(),
        fail,
    };
    let (_tx, rx) = mpsc::channel(1);
    (Session::new(rx, Box::new(input), rec), sent, kills)
}

#[test]
fn session_send_goes_to_the_input_and_the_recorder() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "h",
        "m",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    let (mut s, sent, _) = counting(false, Some(rec.clone()));
    s.send("hi").unwrap();
    assert_eq!(*sent.lock().unwrap(), ["hi"]);
    assert_eq!(
        std::fs::read_to_string(rec.path()).unwrap(),
        "{\"sent\":\"hi\"}\n"
    );
}

#[test]
fn session_send_failure_is_returned() {
    let (mut s, _, _) = counting(true, None);
    assert!(s.send("x").is_err());
    assert!(s.control(&Change::Mode("plan".into())).is_err());
}

#[test]
fn session_control_goes_to_the_input_and_the_recorder() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "h",
        "m",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    let (mut s, sent, _) = counting(false, Some(rec.clone()));
    s.control(&Change::Effort("high".into())).unwrap();
    assert_eq!(*sent.lock().unwrap(), ["Effort(\"high\")"]);
    let text = std::fs::read_to_string(rec.path()).unwrap();
    assert!(text.contains("apply_flag_settings"), "{text}");
}

#[test]
fn session_answer_goes_to_the_input_and_the_recorder() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let rec = Recorder::begin(
        &store,
        dir.path(),
        None,
        "h",
        "m",
        datetime!(2026-01-01 00:00 UTC),
    )
    .unwrap();
    let (mut s, sent, _) = counting(false, Some(rec.clone()));
    s.answer_permission("id_7", &Permission::Allow).unwrap();
    assert_eq!(*sent.lock().unwrap(), ["id_7 Allow"]);
    let text = std::fs::read_to_string(rec.path()).unwrap();
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(v["response"]["request_id"], "id_7");
    let (mut bad, _, _) = counting(true, None);
    assert!(bad.answer_permission("id_7", &Permission::Allow).is_err());
}

#[test]
fn session_kill_and_drop_both_kill() {
    let (mut s, _, kills) = counting(false, None);
    assert!(s.kill());
    assert_eq!(kills.load(Ordering::SeqCst), 1);
    assert_eq!(format!("{s:?}"), "Session");
    assert!(s.events().try_recv().is_err());
    drop(s);
    assert_eq!(kills.load(Ordering::SeqCst), 2);
}

#[test]
fn fake_harness_replays_the_fixture_and_keeps_sent_messages() {
    let fake = FakeHarness::replay(FIXTURE.lines().map(str::to_owned).collect());
    assert_eq!(fake.name(), "fake");
    let spec = SpawnSpec {
        resume: None,
        fork: false,
        throwaway: false,
        mode: None,
        effort: None,
        cwd: Path::new("/"),
        project: Path::new("/"),
        model: None,
        profile: None,
        mcp_config: PathBuf::new(),
        path_env: OsStr::new(""),
        recorder: None,
        branch: None,
        allow: Vec::new(),
        system: None,
        plugins: Vec::new(),
    };
    let mut s = fake.spawn(spec).unwrap();
    let mut got = Vec::new();
    while let Ok(e) = s.events().try_recv() {
        got.push(e);
    }
    assert_eq!(
        got.first().map(SessionEvent::kind),
        Some(EventKind::Started)
    );
    assert_eq!(got.last().map(SessionEvent::kind), Some(EventKind::Done));
    let mut turns = crate::harness::claude::Turns::default();
    let n: usize = FIXTURE
        .lines()
        .map(|l| turns.events(l).unwrap().len())
        .sum();
    assert_eq!(got.len(), n);
    assert_eq!(
        parse_line(FIXTURE.lines().nth(15).unwrap()).map(|e| e.kind()),
        Some(EventKind::Cost)
    );
    s.send("go").unwrap();
    assert_eq!(fake.sent.lock().unwrap().len(), 1);
    s.kill();
}

#[test]
fn spawn_errors_read_well() {
    assert_eq!(
        SpawnError::NotFound("claude").to_string(),
        "claude not found on PATH"
    );
    let e = SpawnError::Start {
        harness: "claude",
        reason: "no pty".into(),
    };
    assert_eq!(e.to_string(), "cannot start claude: no pty");
}

#[test]
fn a_refusing_fake_fails_the_sends_after_its_allowance() {
    let fake = FakeHarness::replay(Vec::new()).refusing_sends_after(1);
    let spec = SpawnSpec {
        resume: None,
        fork: false,
        throwaway: false,
        mode: None,
        effort: None,
        cwd: Path::new("/"),
        project: Path::new("/"),
        model: None,
        profile: None,
        mcp_config: PathBuf::new(),
        path_env: OsStr::new(""),
        recorder: None,
        branch: None,
        allow: Vec::new(),
        system: None,
        plugins: Vec::new(),
    };
    let mut s = fake.spawn(spec).unwrap();
    s.send("first").unwrap();
    let err = s.send("go").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe);
    assert_eq!(fake.sent.lock().unwrap().len(), 1);
}

#[test]
fn the_fake_harness_keeps_model_profile_and_places_of_each_spawn() {
    let h = fake::FakeHarness::replay(Vec::new());
    let work = std::path::Path::new("/srv/acme/widget/.monochrome-worktrees/0a0b0c0d");
    let project = std::path::Path::new("/srv/acme/widget");
    let profile = Profile {
        name: "work".into(),
        config_dir: "/srv/acme/cfg".into(),
        git: None,
    };
    let spec = SpawnSpec {
        resume: Some("sess_0003".into()),
        fork: false,
        throwaway: false,
        mode: None,
        effort: None,
        cwd: work,
        project,
        model: Some("alias-a".into()),
        profile: Some(profile.clone()),
        mcp_config: PathBuf::new(),
        path_env: OsStr::new(""),
        recorder: None,
        branch: Some("ENG-1-fix".into()),
        allow: vec!["DEPLOY".into()],
        system: Some("## Checkout\n- worktree: /w".into()),
        plugins: Vec::new(),
    };
    drop(h.spawn(spec).unwrap());
    let got = h.spawned.lock().unwrap().clone();
    assert_eq!(
        got,
        [fake::Spawned {
            model: Some("alias-a".into()),
            resume: Some("sess_0003".into()),
            fork: false,
            throwaway: false,
            mode: None,
            effort: None,
            profile: Some(profile),
            cwd: work.to_owned(),
            project: project.to_owned(),
            branch: Some("ENG-1-fix".into()),
            allow: vec!["DEPLOY".into()],
            system: Some("## Checkout\n- worktree: /w".into()),
            plugins: Vec::new(),
        }]
    );
}

#[test]
fn a_failed_transcript_write_is_reported_once_per_streak_and_recording_goes_on() {
    let err = || std::io::Error::from(std::io::ErrorKind::StorageFull);
    let mut s = WriteStreak::default();
    let first = s.failed(&err());
    assert_eq!(
        first.as_deref(),
        Some("transcript write failed: StorageFull")
    );
    assert_eq!(s.failed(&err()), None, "the same streak is not repeated");
    s.ok();
    assert!(s.failed(&err()).is_some(), "a new streak is reported again");
}
