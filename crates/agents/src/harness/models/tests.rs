use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use mono_core::process::Error as ProcessError;

use super::*;
use crate::lint::Raw;

const HELP: &str = include_str!("../../../../../tests/fixtures/claude/help.txt");

struct Canned(Result<Raw, String>);

impl ToolRun for Canned {
    fn run(
        &self,
        _binary: &Path,
        _cwd: &Path,
        argv: &[&str],
        _path: &OsStr,
        _timeout: Duration,
    ) -> Result<Raw, ProcessError> {
        assert_eq!(argv, ["--help"]);
        match &self.0 {
            Ok(r) => Ok(Raw {
                code: r.code,
                stdout: r.stdout.clone(),
                stderr: r.stderr.clone(),
            }),
            Err(why) => Err(ProcessError::Io {
                program: "claude".into(),
                argv: vec!["--help".into()],
                source: std::io::Error::other(why.clone()),
            }),
        }
    }
}

fn path_with_claude(dir: &Path) -> std::ffi::OsString {
    let p = dir.join("claude");
    std::fs::write(&p, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir.as_os_str().to_owned()
}

fn ok(stdout: &str) -> Canned {
    Canned(Ok(Raw {
        code: Some(0),
        stdout: stdout.as_bytes().to_vec(),
        stderr: String::new(),
    }))
}

#[test]
fn fixture_help_yields_the_documented_aliases() {
    let c = parse_help(HELP).unwrap();
    assert_eq!(c.aliases, ["fable", "opus", "sonnet"]);
    assert!(c.free_text);
}

#[test]
fn fixture_help_yields_the_permission_modes_and_effort_levels() {
    let c = parse_help(HELP).unwrap();
    assert_eq!(
        c.modes,
        [
            "acceptEdits",
            "auto",
            "bypassPermissions",
            "manual",
            "dontAsk",
            "plan"
        ]
    );
    assert_eq!(c.efforts, ["low", "medium", "high", "xhigh", "max"]);
}

#[test]
fn the_fixture_help_documents_resume() {
    assert!(paragraph(HELP, "-r, --resume").is_some());
}

#[test]
fn help_without_modes_or_levels_has_empty_lists() {
    let c = parse_help(
        "  --model <m>  Pick.\n  --effort <l>  Effort.\n  --permission-mode <m>  Mode.\n",
    )
    .unwrap();
    assert!(c.modes.is_empty() && c.efforts.is_empty());
    assert_eq!(listed("a (x, two words, y-1"), ["x", "y-1"]);
    assert_eq!(double_quoted(r#"a "x" b "two words" "y""#), ["x", "y"]);
}

#[test]
fn paragraph_stops_at_the_next_option() {
    let p = paragraph(HELP, "--model").unwrap();
    assert!(p.starts_with("Model for the current session."), "{p}");
    assert!(p.ends_with("model's full name."), "{p}");
}

#[test]
fn help_without_the_option_is_an_error() {
    assert_eq!(
        parse_help("Usage: x\n  -h, --help  help\n"),
        Err(ModelsError::NoModelOption)
    );
}

#[test]
fn option_without_aliases_or_free_text() {
    let c = parse_help("  --model <m>  Pick a model.\n  --other  x\n").unwrap();
    assert_eq!(c, ModelChoices::default());
}

#[test]
fn quoted_keeps_plain_words_only() {
    assert_eq!(
        quoted("a 'x' b 'y-1' c 'two words' d '' e 'z'"),
        ["x", "y-1", "z"]
    );
    assert!(quoted("no quotes").is_empty());
}

#[test]
fn load_reads_through_the_runner() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_with_claude(dir.path());
    let c = load(&ok(HELP), &path, dir.path()).unwrap();
    assert_eq!(c.aliases.len(), 3);
}

#[test]
fn load_without_a_binary_says_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let err = load(&ok(HELP), dir.path().as_os_str(), dir.path());
    assert_eq!(err, Err(ModelsError::NotFound));
}

#[test]
fn load_reports_a_failed_run_redacted() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_with_claude(dir.path());
    let bad = Canned(Ok(Raw {
        code: Some(2),
        stdout: vec![],
        stderr: "boom https://user:hunter2@example.com/x".into(),
    }));
    let Err(ModelsError::Failed(msg)) = load(&bad, &path, dir.path()) else {
        panic!("expected Failed");
    };
    assert!(
        msg.contains("exit Some(2)") && !msg.contains("hunter2"),
        "{msg}"
    );
    let io = Canned(Err("x".into()));
    assert!(matches!(
        load(&io, &path, dir.path()),
        Err(ModelsError::Failed(_))
    ));
}
