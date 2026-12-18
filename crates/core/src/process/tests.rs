use super::*;

fn sh(script: &str, ms: u64) -> Result<Output, Error> {
    Program::new("/bin/sh").run(Path::new("."), &["-c", script], Duration::from_millis(ms))
}

fn script(dir: &Path, body: &str) -> Program {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("fake-tool");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Program::new(path)
}

#[test]
fn a_held_child_runs_in_its_own_group_and_its_owner_reaps_it() {
    assert!(spawn_held(Path::new("sh"), &[]).is_err());
    assert!(spawn_held(Path::new("/no/such/binary"), &[]).is_err());
    let mut child = spawn_held(
        Path::new("/bin/sh"),
        &[
            OsStr::new("-c"),
            OsStr::new("[ \"$(ps -o pgid= -p $$ | tr -d ' ')\" = \"$$\" ]"),
        ],
    )
    .unwrap();
    assert!(
        child.wait().unwrap().success(),
        "the child leads its own group"
    );
}

#[test]
fn run_any_keeps_the_output_of_a_failed_run_that_run_refuses() {
    let argv = ["-c", "echo out; echo err >&2; exit 1"];
    let o = Program::new("/bin/sh")
        .run_any(Path::new("."), &argv, Duration::from_secs(5), None)
        .unwrap();
    assert_eq!(
        (o.status.code(), o.stdout.as_slice(), o.stderr.as_slice()),
        (Some(1), &b"out\n"[..], &b"err\n"[..])
    );
    match sh("echo err >&2; exit 1", 5000) {
        Err(Error::Failed {
            program,
            argv,
            code: Some(1),
            stderr,
        }) => {
            assert_eq!(program, "sh");
            assert_eq!(argv, ["-c", "echo err >&2; exit 1"]);
            assert_eq!(stderr, "err");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_missing_binary_is_an_io_error_naming_the_program() {
    let e = Program::new("/nonexistent/tool")
        .run(Path::new("."), &["x"], Duration::from_secs(5))
        .unwrap_err();
    assert!(
        matches!(&e, Error::Io { program, .. } if program == "tool"),
        "{e:?}"
    );
    assert!(
        e.to_string().starts_with("cannot run tool [\"x\"]: "),
        "{e}"
    );
}

#[test]
fn a_removed_variable_never_reaches_the_child_whoever_set_it() {
    let dir = tempfile::tempdir().unwrap();
    let o = Program::new("/usr/bin/env")
        .with_env("MONO_KEPT", "1")
        .with_env("MONO_DROPPED", "1")
        .without_env("MONO_DROPPED")
        .without_env("HOME")
        .run_any(dir.path(), &[], Duration::from_secs(5), None)
        .unwrap();
    let got = String::from_utf8_lossy(&o.stdout);
    assert!(got.lines().any(|l| l == "MONO_KEPT=1"), "{got}");
    assert!(!got.contains("MONO_DROPPED"), "{got}");
    assert!(!got.lines().any(|l| l.starts_with("HOME=")), "{got}");
}

#[test]
fn a_child_printing_past_the_limit_is_killed_with_a_limit_error() {
    let argv = ["-c", "head -c 200000 /dev/zero; sleep 30"];
    let started = Instant::now();
    let e = Program::new("/bin/sh")
        .run_any(Path::new("."), &argv, Duration::from_secs(20), Some(1000))
        .unwrap_err();
    assert!(matches!(e, Error::OutputLimit { limit: 1000, .. }));
    assert!(started.elapsed() < Duration::from_secs(10));
    let ok = Program::new("/bin/sh").run_any(
        Path::new("."),
        &["-c", "head -c 200000 /dev/zero"],
        Duration::from_secs(20),
        Some(1 << 20),
    );
    assert_eq!(ok.unwrap().stdout.len(), 200_000);
}

#[test]
fn run_stdin_feeds_input_and_closes_it() {
    let cat = Program::new("/bin/cat");
    let big = vec![b'x'; 1 << 20];
    let out = cat
        .run_stdin(Path::new("/"), &[], &big, Duration::from_secs(10), None)
        .unwrap();
    assert_eq!(out.stdout, big);
    let e = cat.run_stdin(
        Path::new("/"),
        &[],
        &big,
        Duration::from_secs(10),
        Some(1000),
    );
    assert!(matches!(e, Err(Error::OutputLimit { .. })));
    let sleep = Program::new("/bin/sleep");
    let e = sleep.run_stdin(
        Path::new("/"),
        &["5"],
        b"x",
        Duration::from_millis(100),
        None,
    );
    assert!(matches!(e, Err(Error::Timeout { .. })));
}

#[test]
fn a_timeout_cap_shortens_every_run() {
    let p = Program::new("/bin/sleep").with_timeout_cap(Duration::from_millis(100));
    let t = Instant::now();
    let e = p
        .run(Path::new("."), &["5"], Duration::from_secs(60))
        .unwrap_err();
    assert!(matches!(e, Error::Timeout { after, .. } if after == Duration::from_millis(100)));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn timeout_kills_child() {
    let t = Instant::now();
    let e = Program::new("/bin/sleep")
        .run(Path::new("."), &["5"], Duration::from_millis(100))
        .unwrap_err();
    assert!(matches!(e, Error::Timeout { .. }));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_timed_out_child_is_asked_to_stop_so_it_can_remove_its_locks() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("index.lock");
    let body = format!(
        "touch '{0}'; trap 'rm -f \"{0}\"; exit 143' TERM; sleep 30 & wait",
        lock.display()
    );
    let e = script(dir.path(), &body)
        .run(dir.path(), &[], Duration::from_millis(300))
        .unwrap_err();
    assert!(matches!(e, Error::Timeout { .. }));
    assert!(!lock.exists(), "the child never got to clean up");
}

#[test]
fn a_child_that_ignores_the_stop_request_is_killed_after_a_short_grace() {
    let dir = tempfile::tempdir().unwrap();
    let p = script(dir.path(), "trap '' TERM; while :; do sleep 1; done");
    let t = Instant::now();
    let e = p
        .run(dir.path(), &[], Duration::from_millis(200))
        .unwrap_err();
    assert!(matches!(e, Error::Timeout { .. }));
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
}

#[test]
fn grandchild_holding_pipes_cannot_extend_a_timeout() {
    let t = Instant::now();
    let e = sh("sleep 3; true", 100).unwrap_err();
    assert!(matches!(e, Error::Timeout { .. }));
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
}

#[test]
fn background_grandchild_cannot_block_a_successful_run() {
    let t = Instant::now();
    let o = sh("sleep 3 & echo hi", 5000).unwrap();
    assert_eq!(o.stdout, b"hi\n");
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
}

#[cfg(target_os = "linux")]
fn exists(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(target_os = "macos")]
fn exists(pid: u32) -> bool {
    Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| !o.stdout.trim_ascii().is_empty())
}

#[test]
fn a_detached_child_is_reaped_when_it_exits_by_a_thread_that_waits() {
    assert!(spawn_detached(Path::new("true"), &[]).is_err());
    assert!(spawn_detached(Path::new("/no/such/binary"), &[]).is_err());
    let d = tempfile::tempdir().unwrap();
    let pidfile = d.path().join("pid");
    let script = format!("echo $$ > '{}'; exit 3", pidfile.display());
    let h = spawn_detached(Path::new("/bin/sh"), &["-c".into(), script]).unwrap();
    let status = h.join().unwrap().expect("exit status");
    assert_eq!(status.code(), Some(3));
    let pid: u32 = std::fs::read_to_string(pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!exists(pid), "{pid} is still a zombie");
}

#[test]
fn a_child_whose_reaper_thread_cannot_start_is_killed_and_reaped_in_place() {
    let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    let pid = child.id();
    let builder = std::thread::Builder::new().stack_size(usize::MAX / 2);
    assert!(reap_in_thread(child, "sleep".into(), builder).is_err());
    assert!(!exists(pid), "{pid} left behind");
}

#[test]
fn a_running_detached_child_is_not_waited_for_by_the_caller() {
    let t = Instant::now();
    let h = spawn_detached(Path::new("/bin/sh"), &["-c".into(), "sleep 0.3".into()]).unwrap();
    assert!(t.elapsed() < Duration::from_millis(250), "spawn blocked");
    assert!(h.join().unwrap().unwrap().success());
}

#[test]
fn errors_never_show_credentials() {
    let e = sh(
        "echo 'fatal: https://u:secret@example.com/x' >&2; exit 3",
        5000,
    )
    .unwrap_err();
    let shown = format!("{e} {e:?}");
    assert!(!shown.contains("secret"), "{shown}");
    assert!(shown.contains("https://***@example.com"));
    let e = Program::new("/bin/sh")
        .run(
            Path::new("."),
            &["-c", "exit 4", "https://u:secret@h/"],
            Duration::from_secs(5),
        )
        .unwrap_err();
    assert!(!format!("{e:?}").contains("secret"));
}

fn with_mode(dir: &Path, name: &str, mode: u32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

#[test]
fn find_on_path_returns_only_executable_files_by_absolute_path() {
    let dir = tempfile::tempdir().unwrap();
    let run = with_mode(dir.path(), "glab", 0o755);
    with_mode(dir.path(), "gh", 0o644);
    let path = std::env::join_paths([dir.path()]).unwrap();
    assert_eq!(find_on_path(&path, "glab"), Some(run));
    assert_eq!(find_on_path(&path, "gh"), None);
    assert_eq!(find_on_path(&path, "nothing"), None);
    let relative = std::env::join_paths(["relative/bin"]).unwrap();
    assert_eq!(find_on_path(&relative, "glab"), None);
}

#[test]
fn find_on_path_skips_a_relative_entry_and_goes_on_to_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let want = with_mode(dir.path(), "glab", 0o755);
    let path = std::env::join_paths([Path::new("."), Path::new("bin"), dir.path()]).unwrap();
    assert_eq!(find_on_path(&path, "glab"), Some(want));
}

#[test]
fn find_where_asks_the_caller_what_runs() {
    let only_a = |p: &Path| p.ends_with("a");
    let path = OsStr::new("/x:/y");
    assert_eq!(find_where(path, "a", &only_a), Some("/x/a".into()));
    assert_eq!(find_where(path, "b", &only_a), None);
    assert_eq!(find_where(OsStr::new("rel"), "a", &only_a), None);
}

#[test]
fn executable_check_reads_metadata_and_follows_symlinks() {
    assert!(is_executable(Path::new("/bin/sh")));
    assert!(!is_executable(Path::new("/")));
    assert!(!is_executable(Path::new("/no/such/file")));
    let dir = tempfile::tempdir().unwrap();
    let target = with_mode(dir.path(), "real", 0o755);
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(is_executable(&link));
    let plain = with_mode(dir.path(), "plain", 0o600);
    let dead = dir.path().join("dead");
    std::os::unix::fs::symlink(&plain, &dead).unwrap();
    assert!(!is_executable(&dead));
}
