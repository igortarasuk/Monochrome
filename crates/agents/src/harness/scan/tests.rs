use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;

use mono_core::process::Error as ProcessError;

use super::*;
use crate::harness::profiles::Home;
use crate::lint::Raw;

const SIGNED_IN: &str =
    include_str!("../../../../../tests/fixtures/claude/auth-status-signed-in.json");
const SIGNED_OUT: &str =
    include_str!("../../../../../tests/fixtures/claude/auth-status-signed-out.json");

struct Canned(Option<i32>, &'static str);

impl ToolRun for Canned {
    fn run(
        &self,
        _binary: &Path,
        _cwd: &Path,
        argv: &[&str],
        _path: &OsStr,
        _timeout: Duration,
    ) -> Result<Raw, ProcessError> {
        assert_eq!(argv, STATUS_ARGS);
        Ok(Raw {
            code: self.0,
            stdout: self.1.as_bytes().to_vec(),
            stderr: "boom".into(),
        })
    }
}

fn path_with_claude(dir: &Path) -> OsString {
    let p = dir.join("claude");
    std::fs::write(&p, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir.as_os_str().to_owned()
}

fn profile(dir: &Path) -> Profile {
    Profile {
        name: "work".into(),
        config_dir: dir.to_owned(),
        git: None,
    }
}

#[test]
fn the_captured_statuses_read_as_signed_in_and_signed_out() {
    let s = parse_status(SIGNED_IN).unwrap();
    assert!(s.logged_in);
    assert_eq!(
        health(&s, "/Users/acme/.claude"),
        Health::Ok {
            account: Some("engineer@example.com · engineer@example.com's Organization".into()),
            method: "claude.ai".into(),
        }
    );
    let s = parse_status(SIGNED_OUT).unwrap();
    assert_eq!(
        health(&s, "/Users/acme/.claude-work"),
        Health::Problem("not signed in under /Users/acme/.claude-work".into())
    );
    assert!(parse_status("not json").is_err());
}

#[test]
fn a_profile_is_checked_for_its_path_its_directory_and_its_login() {
    let bin = tempfile::tempdir().unwrap();
    let cfg = tempfile::tempdir().unwrap();
    let path = path_with_claude(bin.path());
    let home = Home::default();
    let at =
        |runner: &dyn ToolRun, p: &Profile| check(runner, &path, &home, "work", Some(p)).health;
    let out = Canned(Some(1), SIGNED_OUT);
    let shown = cfg.path().display();
    assert_eq!(
        at(&out, &profile(cfg.path())),
        Health::Problem(format!("not signed in under {shown}"))
    );
    assert!(matches!(
        at(&Canned(Some(0), SIGNED_IN), &profile(cfg.path())),
        Health::Ok { .. }
    ));
    assert_eq!(
        at(&out, &profile(Path::new("Users/acme/.claude-work"))),
        Health::Problem("not signed in under Users/acme/.claude-work".into())
    );
    assert_eq!(
        at(&out, &profile(&cfg.path().join("gone"))),
        Health::Problem("directory missing".into())
    );
    let Health::Problem(why) = at(&Canned(Some(2), ""), &profile(cfg.path())) else {
        panic!("an exit 2 is a problem");
    };
    assert!(
        why.contains("exit Some(2)") && why.contains("boom"),
        "{why}"
    );
    let none = check(
        &out,
        OsStr::new(""),
        &home,
        "work",
        Some(&profile(cfg.path())),
    );
    assert_eq!(
        none.health,
        Health::Problem("claude not found on PATH".into())
    );
    assert_eq!(
        none.notice().as_deref(),
        Some("profile work: claude not found on PATH")
    );
    let unset = check(&out, &path, &home, "", None);
    assert_eq!(
        unset.health,
        Health::Problem(crate::harness::profiles::NO_PROFILE.into())
    );
}

#[test]
fn every_profile_runs_auth_status_with_its_own_dir() {
    let bin = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let cfg = tempfile::tempdir().unwrap();
    let p = bin.path().join("claude");
    let body = "#!/bin/sh\n\
        printf '{\"loggedIn\":true,\"authMethod\":\"%s\"}\\n' \"${CLAUDE_CONFIG_DIR-unset}\"\n";
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path: OsString = format!("{}:/usr/bin:/bin", bin.path().display()).into();
    let home = Home::from_env(Some(home.path().into()));
    let all = crate::harness::profiles::from_lines(&[mono_core::settings::ProfileLine {
        name: "work".into(),
        config_dir: cfg.path().to_owned(),
        git: None,
    }]);
    let got: Vec<(String, Health)> = check_all(&path, &home, &all)
        .into_iter()
        .map(|c| (c.name, c.health))
        .collect();
    let ok = |method: &str| Health::Ok {
        account: None,
        method: method.into(),
    };
    assert_eq!(got, [("work".to_owned(), ok(cfg.path().to_str().unwrap()))]);
}
