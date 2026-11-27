use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{from_shell, merge, parse};

const SH: &str = "/bin/sh";

fn home_with_profile(profile: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join(".profile"), profile).unwrap();
    home
}

fn run(home: &Path, timeout: Duration) -> Result<String, String> {
    let envs = [
        ("HOME", home.as_os_str()),
        ("PATH", OsStr::new("/usr/bin:/bin")),
        ("ENV", OsStr::new("")),
    ];
    from_shell(Path::new(SH), &envs, timeout).map(|p| p.into_string().unwrap())
}

#[test]
fn the_login_profile_path_comes_back_through_rc_noise() {
    let home = home_with_profile("echo hello from rc\nexport PATH=\"/opt/fake/bin:$PATH\"\n");
    let path = run(home.path(), Duration::from_secs(5)).unwrap();
    assert!(path.starts_with("/opt/fake/bin:"), "{path}");
    assert!(path.contains("/usr/bin"), "{path}");
}

#[test]
fn a_daemon_holding_stdout_does_not_stall_the_read() {
    let home = home_with_profile("sleep 30 &\nexport PATH=\"/opt/fake/bin:$PATH\"\n");
    let start = Instant::now();
    let path = run(home.path(), Duration::from_secs(5)).unwrap();
    assert!(path.starts_with("/opt/fake/bin:"), "{path}");
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_hanging_profile_fails_at_the_timeout() {
    let home = home_with_profile("sleep 30\n");
    let start = Instant::now();
    let err = run(home.path(), Duration::from_millis(300)).unwrap_err();
    assert!(err.contains("gave no PATH"), "{err}");
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_missing_shell_is_an_error_not_a_panic() {
    let err = from_shell(Path::new("/nonexistent/shell"), &[], Duration::from_secs(1)).unwrap_err();
    assert!(err.starts_with("/nonexistent/shell:"), "{err}");
}

#[test]
fn login_dirs_go_first_and_duplicates_and_empties_drop() {
    let merged = merge(OsStr::new("/a:/usr/bin::/b"), OsStr::new("/usr/bin:/c:/a"));
    assert_eq!(merged, "/a:/usr/bin:/b:/c");
}

#[test]
fn output_without_markers_or_with_an_empty_path_gives_nothing() {
    assert_eq!(parse(b"noise only"), None);
    assert_eq!(
        parse(b"__MONOCHROME_PATH_BEGIN____MONOCHROME_PATH_END__"),
        None
    );
    assert_eq!(
        parse(b"x__MONOCHROME_PATH_BEGIN__/a:/b__MONOCHROME_PATH_END__y").unwrap(),
        "/a:/b"
    );
}
