use std::os::unix::fs::PermissionsExt;

use super::*;

const PATH: &str = "/usr/bin:/bin";
const WAIT: Duration = Duration::from_secs(10);

/// Outer bound for a call that must end because the child group was killed, not because the
/// grandchild's 30 s sleep ran out; wide enough for a loaded machine.
const BEFORE_THE_SLEEP_ENDS: Duration = Duration::from_secs(25);

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn spec<'a>(binary: &'a Path, cwd: &'a Path, timeout: Duration) -> Spec<'a> {
    Spec {
        binary,
        args: &[],
        cwd,
        env: vec![("PATH", PATH)],
        deadline: Some(timeout),
        stop: None,
        keep: 1024,
    }
}

fn gone(pid: i32) -> bool {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        if crate::testing::proc_state(pid).is_none_or(|s| s.starts_with('Z')) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn shell_set(line: &str) -> bool {
    ["PWD=", "SHLVL=", "_="].iter().any(|p| line.starts_with(p))
}

#[test]
fn resolve_finds_names_on_the_given_path_and_checks_absolute_ones() {
    let dir = tempfile::tempdir().unwrap();
    let tool = script(dir.path(), "acme-tool", "true");
    let path = format!("relative:{}", dir.path().display());
    assert_eq!(resolve("acme-tool", &path).unwrap(), tool);
    assert!(resolve("acme-tool", PATH).is_err(), "not on that PATH");
    assert_eq!(resolve(tool.to_str().unwrap(), "").unwrap(), tool);
    let plain = dir.path().join("plain");
    std::fs::write(&plain, "x").unwrap();
    assert!(
        resolve(plain.to_str().unwrap(), "").is_err(),
        "not executable"
    );
    assert!(resolve("./acme-tool", &path).is_err(), "relative path");
    assert!(resolve("", &path).is_err());
}

#[test]
fn the_child_sees_only_the_given_environment() {
    let dir = tempfile::tempdir().unwrap();
    let env_bin = script(dir.path(), "print-env", "exec /usr/bin/env");
    let mut s = spec(&env_bin, dir.path(), WAIT);
    s.env.push(("ACME_TOKEN", "v"));
    let raw = run(&s).unwrap();
    assert_eq!(raw.exit, Exit::Code(0));
    let mut lines: Vec<&str> = std::str::from_utf8(&raw.stdout).unwrap().lines().collect();
    lines.sort_unstable();
    lines.retain(|l| !shell_set(l));
    assert_eq!(lines, vec!["ACME_TOKEN=v", "PATH=/usr/bin:/bin"]);
}

#[test]
fn exit_codes_and_signals_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let fail = script(dir.path(), "fail", "echo out; echo err >&2; exit 3");
    let raw = run(&spec(&fail, dir.path(), WAIT)).unwrap();
    assert_eq!(raw.exit, Exit::Code(3));
    assert_eq!(
        (raw.stdout, raw.stderr),
        (b"out\n".to_vec(), b"err\n".to_vec())
    );
    let killed = script(dir.path(), "killed", "kill -9 $$");
    assert_eq!(
        run(&spec(&killed, dir.path(), WAIT)).unwrap().exit,
        Exit::Signal
    );
}

#[test]
fn a_timeout_kills_the_whole_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let slow = script(dir.path(), "slow", "sleep 30 & echo $!; wait");
    let start = Instant::now();
    let raw = run(&spec(&slow, dir.path(), Duration::from_millis(1500))).unwrap();
    assert_eq!(raw.exit, Exit::TimedOut);
    assert!(start.elapsed() < BEFORE_THE_SLEEP_ENDS);
    let pid: i32 = std::str::from_utf8(&raw.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(gone(pid), "grandchild {pid} survived");
}

#[test]
fn a_grandchild_holding_the_pipes_is_killed_after_the_parent_exits() {
    let dir = tempfile::tempdir().unwrap();
    let leaves = script(dir.path(), "leaves", "sleep 30 & echo $!");
    let start = Instant::now();
    let raw = run(&spec(&leaves, dir.path(), WAIT)).unwrap();
    assert_eq!(raw.exit, Exit::Code(0));
    assert!(start.elapsed() < BEFORE_THE_SLEEP_ENDS);
    let pid: i32 = std::str::from_utf8(&raw.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(gone(pid), "grandchild {pid} survived");
}

#[test]
fn output_past_the_limit_is_dropped_and_flagged() {
    let dir = tempfile::tempdir().unwrap();
    let loud = script(dir.path(), "loud", "head -c 100000 /dev/zero | tr '\\0' a");
    let raw = run(&spec(&loud, dir.path(), WAIT)).unwrap();
    assert_eq!(raw.exit, Exit::Code(0));
    assert!(raw.over_out && !raw.over_err);
    assert_eq!(raw.stdout.len(), 1024);
}

#[test]
fn an_overflow_on_stdout_leaves_stderr_whole() {
    let dir = tempfile::tempdir().unwrap();
    let body = "head -c 100000 /dev/zero | tr '\\0' a; echo acme-err >&2";
    let loud = script(dir.path(), "loud-out", body);
    let raw = run(&spec(&loud, dir.path(), WAIT)).unwrap();
    assert!(raw.over_out, "stdout overflowed");
    assert!(!raw.over_err, "stderr did not");
    assert_eq!(raw.stderr, b"acme-err\n".to_vec());
}

#[test]
fn a_missing_working_directory_is_a_spawn_error() {
    let dir = tempfile::tempdir().unwrap();
    let t = script(dir.path(), "t", "true");
    let missing = dir.path().join("missing");
    assert!(run(&spec(&t, &missing, WAIT)).is_err());
    let none = drain(&mpsc::channel().1, 1, Duration::from_millis(1));
    assert_eq!(none, 0);
}

#[test]
fn run_as_keeps_the_given_program_name_while_executing_another_path() {
    let dir = tempfile::tempdir().unwrap();
    let args = ["-c".to_owned(), "echo \"$0\"".to_owned()];
    let mut s = spec(Path::new("/bin/sh"), dir.path(), WAIT);
    s.args = &args;
    let named = run_as(&s, Some(Path::new("/usr/local/bin/acme-name"))).unwrap();
    assert_eq!(named.stdout, b"/usr/local/bin/acme-name\n".to_vec());
    let plain = run(&s).unwrap();
    assert_eq!(plain.stdout, b"/bin/sh\n".to_vec());
}
