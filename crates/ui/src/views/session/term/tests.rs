use std::time::Duration;

use iced::futures::StreamExt;

use super::*;

fn spec(program: &str, args: &[&str], cwd: PathBuf) -> ShellSpec {
    ShellSpec {
        program: program.into(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        cwd,
        env: vec![("TERM".into(), "xterm-256color".into())],
        cells: Cells { cols: 20, rows: 4 },
        cell: (8.0, 16.0),
    }
}

#[test]
fn a_relative_program_or_a_missing_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let rel = spec("sh", &[], dir.path().to_owned());
    assert!(start(&rel, 1).unwrap_err().contains("not an absolute path"));
    let gone = spec("/bin/sh", &[], dir.path().join("gone"));
    assert!(start(&gone, 1).unwrap_err().contains("not a directory"));
    assert_eq!(refuse(&spec("/bin/sh", &[], dir.path().to_owned())), None);
}

#[test]
fn emulator_events_become_notes() {
    use std::os::unix::process::ExitStatusExt;
    let status = std::process::ExitStatus::from_raw(3 << 8);
    assert_eq!(note_of(Event::Wakeup), Some(Note::Wake));
    assert_eq!(
        note_of(Event::PtyWrite("x".into())),
        Some(Note::Reply("x".into()))
    );
    assert_eq!(note_of(Event::ChildExit(status)), Some(Note::Code(Some(3))));
    assert_eq!(note_of(Event::Exit), Some(Note::Exit));
    assert_eq!(note_of(Event::Bell), None);
}

#[test]
fn a_listener_forwards_its_notes() {
    let (tx, rx) = channel();
    Listener(tx).send_event(Event::Wakeup);
    Listener(channel().0).send_event(Event::Bell);
    assert_eq!(rx.try_recv(), Ok(Note::Wake));
}

#[test]
fn window_size_carries_cells_and_pixels() {
    let w = window_size(Cells { cols: 80, rows: 24 }, (8.4, 17.0));
    assert_eq!(
        (w.num_cols, w.num_lines, w.cell_width, w.cell_height),
        (80, 24, 8, 17)
    );
    let w = window_size(Cells { cols: 2, rows: 1 }, (0.0, f32::NAN));
    assert_eq!((w.cell_width, w.cell_height), (1, 1));
}

#[test]
fn a_handle_sends_input_size_and_end_and_ends_on_drop() {
    let (h, rx) = TermHandle::probe();
    h.input(b"ls\r".to_vec());
    h.resize(Cells { cols: 3, rows: 2 });
    h.kill();
    drop(h);
    let got: Vec<Note> = rx.try_iter().collect();
    assert_eq!(
        got,
        [
            Note::Input(b"ls\r".to_vec()),
            Note::Resize(Cells { cols: 3, rows: 2 }),
            Note::Shutdown,
            Note::Shutdown,
        ]
    );
}

#[test]
fn frames_stream_the_newest_and_end_with_the_sender() {
    let (tx, rx) = watch::channel(Arc::new(GridSnap::default()));
    let next = GridSnap {
        cols: 5,
        ..GridSnap::default()
    };
    tx.send_replace(Arc::new(next.clone()));
    drop(tx);
    let got: Vec<_> = iced::futures::executor::block_on(frames(rx).collect::<Vec<_>>());
    assert_eq!(got.len(), 1);
    assert_eq!(*got[0], next);
}

fn run_to_end(s: Started) -> Vec<Arc<GridSnap>> {
    let Started { handle, frames: rx } = s;
    let (tx, done) = channel();
    std::thread::spawn(move || {
        let all = iced::futures::executor::block_on(frames(rx).collect::<Vec<_>>());
        let _ = tx.send(all);
    });
    let got = done.recv_timeout(Duration::from_secs(20)).expect("ended");
    drop(handle);
    got
}

pub(crate) fn script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    crate::testing::put(&p, format!("#!/bin/sh\n{body}\n"));
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

pub(crate) fn gone(pid: u32) -> bool {
    crate::testing::proc_state(pid).is_none_or(|s| s.starts_with('Z'))
}

pub(crate) fn gone_soon(pid: u32) -> bool {
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < until {
        if gone(pid) {
            return true;
        }
        let (_tx, rx) = channel::<()>();
        let _ = rx.recv_timeout(Duration::from_millis(20));
    }
    gone(pid)
}

#[test]
fn a_shell_that_prints_and_exits_draws_and_reports_its_code() {
    let dir = tempfile::tempdir().unwrap();
    let sh = script(dir.path(), "exits", "printf hi; exit 3");
    let s = spec(sh.to_str().unwrap(), &[], dir.path().to_owned());
    let all = run_to_end(start(&s, 7).unwrap());
    let last = all.last().expect("a frame");
    assert_eq!(last.exited, Some(super::super::grid::Exit(Some(3))));
    assert!(
        all.iter()
            .any(|f| f.runs[0].iter().any(|r| r.text.starts_with("hi")))
    );
    assert_eq!((last.cols, last.rows), (20, 4));
}

#[test]
fn a_killed_shell_ends_its_frames() {
    let dir = tempfile::tempdir().unwrap();
    let sh = script(dir.path(), "cats", "exec cat");
    let s = spec(sh.to_str().unwrap(), &[], dir.path().to_owned());
    let started = start(&s, 8).unwrap();
    started.handle.input(b"x".to_vec());
    started.handle.resize(Cells { cols: 10, rows: 2 });
    started.handle.kill();
    let all = run_to_end(started);
    assert!(all.iter().all(|f| f.cols == 20 || f.cols == 10));
}

#[test]
fn a_shell_that_ignores_hangup_is_killed_with_its_group() {
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("child.pid");
    let body = format!(
        "trap '' HUP\nsleep 300 &\necho $! > '{}'\nwhile :; do sleep 1; done",
        pidfile.display()
    );
    let sh = script(dir.path(), "stubborn", &body);
    let s = spec(sh.to_str().unwrap(), &[], dir.path().to_owned());
    let started = start(&s, 9).unwrap();
    let pid = started.handle.pid().unwrap();
    let ended = started.handle.ended();
    let until = std::time::Instant::now() + Duration::from_secs(5);
    let child = loop {
        if let Some(t) = crate::testing::read(&pidfile)
            && let Ok(c) = t.trim().parse::<u32>()
        {
            break c;
        }
        assert!(std::time::Instant::now() < until, "the script never ran");
        let (_tx, rx) = channel::<()>();
        let _ = rx.recv_timeout(Duration::from_millis(20));
    };
    assert!(!gone(pid) && !gone(child));
    started.handle.kill();
    assert!(ended.wait(END_LIMIT), "the terminal ended");
    assert!(gone_soon(pid), "the shell is gone");
    assert!(gone_soon(child), "its group is gone");
}

#[test]
fn ended_waits_and_reports() {
    let e = Ended::default();
    assert!(!e.wait(Duration::from_millis(1)));
    e.set();
    assert!(e.wait(Duration::ZERO));
    let (h, _rx) = TermHandle::probe();
    assert!(h.ended().wait(Duration::ZERO));
    assert_eq!(h.pid(), None);
}

#[test]
fn the_emulator_answers_a_cursor_query_on_the_shells_input() {
    let dir = tempfile::tempdir().unwrap();
    let body = "stty raw -echo\nprintf '\\033[6n'\n\
        printf 'got=%s' \"$(dd bs=1 count=6 2>/dev/null | od -An -tx1 | tr -d ' \\n')\"";
    let sh = script(dir.path(), "asks", body);
    let s = spec(sh.to_str().unwrap(), &[], dir.path().to_owned());
    let all = run_to_end(start(&s, 9).unwrap());
    let seen = all.iter().any(|f| {
        f.runs
            .iter()
            .flatten()
            .any(|r| r.text.contains("got=1b5b313b3152"))
    });
    assert!(seen, "the reply ESC [ 1 ; 1 R reached the shell");
}

#[test]
fn scroll_moves_the_view_within_the_scrollback_and_says_so() {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::vte::ansi::Processor;
    let mut t = Term::new(Config::default(), &Cells { cols: 6, rows: 2 }, VoidListener);
    let mut p: Processor = Processor::new();
    p.advance(&mut t, b"1\r\n2\r\n3\r\n4\r\n5");
    assert!(scroll(&mut t, Scroll::Delta(2)));
    assert_eq!(t.grid().display_offset(), 2);
    assert!(scroll(&mut t, Scroll::Delta(50)), "clamped to the history");
    assert_eq!(t.grid().display_offset(), 3);
    assert!(!scroll(&mut t, Scroll::Delta(1)), "already at the top");
    assert!(scroll(&mut t, Scroll::Bottom));
    assert!(!scroll(&mut t, Scroll::Bottom));
}

#[test]
fn a_handle_sends_scroll_notes() {
    let (h, rx) = TermHandle::probe();
    h.scroll(-3);
    h.scroll_to(7);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [Note::Scroll(-3), Note::ScrollTo(7)]
    );
}
