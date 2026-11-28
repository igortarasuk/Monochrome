use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use super::*;

fn script(dir: &Path, body: &str) -> std::path::PathBuf {
    let p = dir.join("fake");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn read_all(mut r: Box<dyn Read + Send>) -> String {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n) = r.read(&mut buf) {
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

const BIN: &str = "/usr/bin:/bin";

fn start(b: &Path, a: &[OsString], c: &Path, p: &std::ffi::OsStr) -> Result<Started, String> {
    super::start(b, a, c, p, &[], Box::new(|_| {}))
}

fn start_told(b: &Path, c: &Path) -> (Started, std::sync::mpsc::Receiver<io::ErrorKind>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let told = Box::new(move |kind| tx.send(kind).unwrap());
    (
        super::start(b, &[], c, BIN.as_ref(), &[], told).unwrap(),
        rx,
    )
}

const LARGE: usize = 1 << 20;

#[test]
fn extra_variables_reach_the_child() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "printf '%s\\n' \"$CLAUDE_CONFIG_DIR\"");
    let env = [("CLAUDE_CONFIG_DIR".into(), "/srv/acme/cfg".into())];
    let s = super::start(&bin, &[], dir.path(), BIN.as_ref(), &env, Box::new(|_| {})).unwrap();
    assert!(read_all(s.reader).contains("/srv/acme/cfg"));
}

#[test]
fn relative_binary_is_refused() {
    let err = start(Path::new("claude"), &[], Path::new("/"), "/bin".as_ref());
    assert!(err.is_err_and(|e| e.contains("absolute")));
}

#[test]
fn missing_working_directory_is_refused_not_replaced() {
    let err = start(
        Path::new("/bin/sh"),
        &[],
        Path::new("/nonexistent/d"),
        "/bin".as_ref(),
    );
    assert!(err.is_err_and(|e| e.contains("not a directory")));
}

#[test]
fn missing_binary_is_an_error_not_a_panic() {
    let err = start(
        Path::new("/nonexistent/x"),
        &[],
        Path::new("/"),
        "/bin".as_ref(),
    );
    assert!(err.is_err());
}

#[test]
fn a_group_needs_a_usable_process_id() {
    assert!(Group::new(None).is_err());
    assert!(Group::new(Some(0)).is_err());
    assert!(Group::new(Some(1)).is_err());
    assert!(Group::new(Some(u32::MAX)).is_err());
    assert!(Group::new(Some(2)).is_ok());
}

#[test]
fn raw_mode_needs_a_real_tty() {
    assert!(open_raw(Path::new("/nonexistent/tty")).is_err());
    assert!(open_raw(Path::new("/dev/null")).is_err());
}

#[test]
fn input_is_a_pipe_and_output_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(
        dir.path(),
        "[ -t 0 ] && echo in-tty || echo in-pipe\n[ -t 1 ] && echo out-tty",
    );
    let s = start(&bin, &[], dir.path(), BIN.as_ref()).unwrap();
    assert_eq!(read_all(s.reader), "in-pipe\nout-tty\n");
}

#[test]
fn input_is_not_echoed_and_long_lines_arrive_whole() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("got");
    let bin = script(
        dir.path(),
        &format!(
            "IFS= read -r l; printf '%s' \"$l\" | wc -c > '{}'; echo done",
            out.display()
        ),
    );
    let s = start(&bin, &[], dir.path(), BIN.as_ref()).unwrap();
    s.pty.queue_line(&"x".repeat(9000)).unwrap();
    let mut child = s.child;
    let text = read_all(s.reader);
    assert_eq!(text, "done\n", "no echo, no carriage return");
    assert!(child.wait().unwrap().success());
    assert_eq!(std::fs::read_to_string(&out).unwrap().trim(), "9000");
}

#[test]
fn path_and_cwd_and_args_reach_the_child() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "echo \"$PATH|$(pwd -P)|$1\"");
    let args = [OsString::from("--flag=v")];
    let s = start(&bin, &args, dir.path(), BIN.as_ref()).unwrap();
    let mut child = s.child;
    let text = read_all(s.reader);
    child.wait().unwrap();
    let want = dir.path().canonicalize().unwrap();
    assert_eq!(text.trim(), format!("{BIN}|{}|--flag=v", want.display()));
}

#[test]
fn kill_ends_grandchildren_too() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "sleep 60 & echo up; wait");
    let s = start(&bin, &[], dir.path(), BIN.as_ref()).unwrap();
    let mut child = s.child;
    let mut reader = s.reader;
    let mut first = [0u8; 3];
    reader.read_exact(&mut first).unwrap();
    assert!(s.pty.kill_group());
    let began = Instant::now();
    assert!(!child.wait().unwrap().success());
    let rest = read_all(reader);
    assert!(began.elapsed() < Duration::from_secs(10), "{rest:?}");
}

#[test]
fn no_signal_is_sent_once_the_child_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "exit 0");
    let s = start(&bin, &[], dir.path(), BIN.as_ref()).unwrap();
    let group = s.pty.group();
    group.wait_exit().unwrap();
    let zombie_killable = cfg!(target_os = "linux");
    assert_eq!(
        group.kill(),
        zombie_killable,
        "an unreaped child holds its id"
    );
    group.mark_gone();
    let mut child = s.child;
    assert!(child.wait().unwrap().success());
    assert!(!group.kill());
    assert!(!s.pty.kill_group());
}

#[test]
fn wait_exit_fails_for_a_child_that_is_not_ours() {
    let group = Group::new(Some(999_999)).unwrap();
    assert!(group.wait_exit().is_err());
}

#[test]
fn kill_group_refuses_everything_and_a_missing_group() {
    assert!(!kill_group(0));
    assert!(!kill_group(1));
    assert!(!kill_group(u32::MAX));
    assert!(!kill_group(i32::MAX as u32), "no such group");
}

#[test]
fn a_plain_file_has_no_foreground_group() {
    use std::os::fd::AsFd;
    let f = tempfile::tempfile().unwrap();
    assert_eq!(foreground_group(f.as_fd()), None);
}

#[test]
fn a_binary_held_open_for_writing_is_retried_then_refused() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "exit 0");
    let held = OpenOptions::new().write(true).open(&bin).unwrap();
    let began = Instant::now();
    let first = spawn_retrying(&mut std::process::Command::new(&bin));
    if cfg!(target_os = "macos") {
        assert!(first.unwrap().wait().unwrap().success());
    } else {
        let err = first.unwrap_err();
        assert_eq!(err.raw_os_error(), Some(Errno::ETXTBSY as i32));
        assert!(began.elapsed() >= Duration::from_millis(80));
    }
    drop(held);
    assert!(
        spawn_retrying(&mut std::process::Command::new(&bin))
            .unwrap()
            .wait()
            .unwrap()
            .success()
    );
}

#[test]
fn queued_lines_return_at_once_and_arrive_whole_and_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("got");
    let bin = script(
        dir.path(),
        &format!(
            "sleep 1; head -n 3 | awk '{{ print substr($0, 1, 1), length($0) }}' > '{}'; echo done",
            out.display()
        ),
    );
    let (s, told) = start_told(&bin, dir.path());
    let began = Instant::now();
    for c in ["a", "b", "c"] {
        s.pty.queue_line(&c.repeat(LARGE)).unwrap();
    }
    assert!(
        began.elapsed() < Duration::from_millis(500),
        "{:?}",
        began.elapsed()
    );
    let mut child = s.child;
    assert_eq!(read_all(s.reader), "done\n");
    assert!(child.wait().unwrap().success());
    let want = format!("a {LARGE}\nb {LARGE}\nc {LARGE}\n");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), want);
    assert!(told.try_recv().is_err(), "nothing went undelivered");
}

#[test]
fn a_write_to_a_closed_input_is_told_once_and_later_lines_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "exec 0<&-; echo up; sleep 60");
    let (s, told) = start_told(&bin, dir.path());
    let mut reader = s.reader;
    let mut first = [0u8; 3];
    reader.read_exact(&mut first).unwrap();
    s.pty.queue_line("hello").unwrap();
    let kind = told.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(kind, io::ErrorKind::BrokenPipe);
    let end = Instant::now() + Duration::from_secs(10);
    while s.pty.queue_line("again").is_ok() {
        assert!(Instant::now() < end, "the writer never stopped");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(told.try_recv().is_err(), "told once");
    assert!(s.pty.kill_group());
}

#[test]
fn a_kill_ends_a_write_the_child_never_reads() {
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "echo up; sleep 60");
    let (s, told) = start_told(&bin, dir.path());
    let mut reader = s.reader;
    let mut first = [0u8; 3];
    reader.read_exact(&mut first).unwrap();
    s.pty.queue_line(&"x".repeat(LARGE)).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(told.try_recv().is_err(), "still waiting for the reader");
    assert!(s.pty.kill_group());
    let kind = told.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(kind, io::ErrorKind::BrokenPipe);
    let mut child = s.child;
    assert!(!child.wait().unwrap().success());
}

#[test]
fn the_writer_stops_when_the_child_is_gone_though_a_grandchild_holds_its_input() {
    let dir = tempfile::tempdir().unwrap();
    let setsid = if cfg!(target_os = "macos") {
        "perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV'"
    } else {
        "setsid"
    };
    let bin = script(
        dir.path(),
        &format!("{setsid} sleep 5 &\nsleep 0.5\nexit 0"),
    );
    let (s, told) = start_told(&bin, dir.path());
    s.pty.queue_line(&"x".repeat(LARGE)).unwrap();
    let group = s.pty.group();
    group.wait_exit().unwrap();
    group.mark_gone();
    let kind = told.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(kind, io::ErrorKind::BrokenPipe);
    assert_eq!(
        s.pty.queue_line("late").unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    let mut child = s.child;
    assert!(child.wait().unwrap().success());
}

#[test]
fn the_writer_thread_joins_the_session_that_started_it() {
    let seen = mono_core::logging::capture::install();
    let dir = tempfile::tempdir().unwrap();
    let bin = script(dir.path(), "exec 0<&-; echo up; sleep 60");
    let (tx, rx) = std::sync::mpsc::channel();
    let told = Box::new(move |_| {
        tracing::warn!("told on the writer thread");
        tx.send(()).unwrap();
    });
    let span = mono_core::logging::session_span("s-1", Some("r-1"));
    let s = span
        .in_scope(|| super::start(&bin, &[], dir.path(), BIN.as_ref(), &[], told))
        .unwrap();
    let mut reader = s.reader;
    let mut first = [0u8; 3];
    reader.read_exact(&mut first).unwrap();
    s.pty.queue_line("hello").unwrap();
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(s.pty.kill_group());
    let text = seen.text();
    assert!(
        text.contains("WARN session=s-1 repo=r-1 ") && text.contains("told on the writer thread"),
        "{text}"
    );
}
