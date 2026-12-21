use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use mono_core::process::{Error as ProcessError, Program};
use mono_git::run::{git_environment, redact};

use super::{Diagnostic, Tool, parse};
use crate::forge::describe;

const OUTPUT_CAP: usize = 16 * 1024 * 1024;
const STDERR_MAX: usize = 400;
const LOCALE: &str = "C.UTF-8";

#[derive(Debug)]
pub struct Raw {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

pub trait ToolRun: Send + Sync {
    fn run(
        &self,
        binary: &Path,
        cwd: &Path,
        argv: &[&str],
        path: &OsStr,
        timeout: Duration,
    ) -> Result<Raw, ProcessError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProgramRunner;

impl ToolRun for ProgramRunner {
    fn run(
        &self,
        binary: &Path,
        cwd: &Path,
        argv: &[&str],
        path: &OsStr,
        timeout: Duration,
    ) -> Result<Raw, ProcessError> {
        run_with(&launcher(binary, path), cwd, argv, timeout)
    }
}

pub(crate) fn launcher(binary: &Path, path: &OsStr) -> Program {
    git_environment(Program::new(binary))
        .with_env("NO_COLOR", "1")
        .with_env("PATH", path)
        .with_env("LC_ALL", LOCALE)
}

pub(crate) fn run_with(
    program: &Program,
    cwd: &Path,
    argv: &[&str],
    timeout: Duration,
) -> Result<Raw, ProcessError> {
    let out = program.run_any(cwd, argv, timeout, Some(OUTPUT_CAP))?;
    Ok(Raw {
        code: out.status.code(),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingTool(pub Tool);

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Skipped(MissingTool),
    Ran(Vec<Diagnostic>),
    Failed(String),
}

pub(crate) struct Place<'a> {
    pub root: &'a Path,
    pub rel: &'a Path,
    pub files: &'a [String],
}

pub(crate) fn run_tool(
    runner: &dyn ToolRun,
    tool: Tool,
    at: &Place<'_>,
    path_env: &OsStr,
    home: Option<&str>,
    timeout: Duration,
) -> Outcome {
    let Some(binary) = mono_core::process::find_on_path(path_env, tool.program()) else {
        return Outcome::Skipped(MissingTool(tool));
    };
    let cwd = at.root.join(at.rel);
    let failed = |text: &str| Outcome::Failed(redact(&scrub(text, &cwd, home)));
    let argv: Vec<&str> = tool
        .argv()
        .iter()
        .copied()
        .chain(at.files.iter().map(String::as_str))
        .collect();
    let mut raw = match runner.run(&binary, &cwd, &argv, path_env, timeout) {
        Ok(raw) => raw,
        Err(e) => return failed(&describe(&e)),
    };
    raw.stderr = strip_ansi(&raw.stderr);
    if raw.stdout.len() > OUTPUT_CAP {
        return failed(&format!("{} printed more than 16 MiB", tool.binary()));
    }
    match parse(tool, &raw.stdout, at.root, at.rel) {
        Ok(_) if !accepted(tool, raw.code) => failed(&failure_text(&raw, "not a findings code")),
        Ok(found) => Outcome::Ran(found),
        Err(e) => failed(&failure_text(&raw, &e.to_string())),
    }
}

fn findings_code(tool: Tool) -> i32 {
    match tool {
        Tool::AnsibleLint | Tool::Tflint => 2,
        Tool::GolangciLint => 1,
        Tool::Govulncheck => 3,
    }
}

fn accepted(tool: Tool, code: Option<i32>) -> bool {
    code.is_some_and(|c| c == 0 || c == findings_code(tool))
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for f in chars.by_ref() {
                    if ('@'..='~').contains(&f) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(f) = chars.next() {
                    if f == '\u{7}' || (f == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            Some('(' | ')') => {
                chars.next();
            }
            _ => {}
        }
    }
    out
}

fn said_lines(stderr: &str) -> Vec<&str> {
    let mut frames = false;
    let mut out = Vec::new();
    for line in stderr.lines() {
        if line.starts_with("Traceback (most recent call last)") {
            frames = true;
            continue;
        }
        if frames && line.starts_with(char::is_whitespace) {
            continue;
        }
        frames = false;
        let line = line.trim();
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

fn names_error(line: &str) -> bool {
    let low = line.to_ascii_lowercase();
    !low.starts_with("warn")
        && ["error", "fatal", "critical"]
            .iter()
            .any(|w| low.contains(w))
}

fn scrub(text: &str, cwd: &Path, home: Option<&str>) -> String {
    let mut out = text.to_owned();
    let cwd = cwd.components().collect::<std::path::PathBuf>();
    if let Some(dir) = cwd.to_str().filter(|d| d.len() > 1) {
        out = out.replace(&format!("{dir}/"), "").replace(dir, ".");
    }
    match home.filter(|h| h.len() > 1) {
        Some(h) => out.replace(h, "~"),
        None => out,
    }
}

fn failure_text(raw: &Raw, problem: &str) -> String {
    let lines = said_lines(&raw.stderr);
    let (errors, rest): (Vec<&str>, Vec<&str>) = lines.into_iter().partition(|l| names_error(l));
    let said: String = [errors, rest]
        .concat()
        .join(" ")
        .chars()
        .take(STDERR_MAX)
        .collect();
    let code = raw
        .code
        .map_or_else(|| "a signal".to_owned(), |c| c.to_string());
    if said.is_empty() {
        format!("exited with {code}: {problem}")
    } else {
        format!("{said} (exited with {code}: {problem})")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::fixtures::{
        ANSIBLE_BAD_CONFIG_STDERR, ANSIBLE_CLEAN, ANSIBLE_FINDINGS, ANSIBLE_LOCALE_STDERR,
        GOLANGCI_FINDINGS, GOVULNCHECK_FINDINGS, TFLINT_ERRORS, TFLINT_FINDINGS,
    };
    use super::super::testing::{bin_dir, raw};
    use super::*;

    struct Fake {
        reply: Mutex<Option<Result<Raw, ProcessError>>>,
        seen: Mutex<Vec<(String, Vec<String>)>>,
        path: Mutex<Option<std::ffi::OsString>>,
    }

    impl Fake {
        fn said(raw: Result<Raw, ProcessError>) -> Self {
            Self {
                reply: Mutex::new(Some(raw)),
                seen: Mutex::new(Vec::new()),
                path: Mutex::new(None),
            }
        }
    }

    impl ToolRun for Fake {
        fn run(
            &self,
            binary: &Path,
            _: &Path,
            argv: &[&str],
            path: &OsStr,
            _: Duration,
        ) -> Result<Raw, ProcessError> {
            *self.path.lock().unwrap() = Some(path.to_owned());
            let name = binary.file_name().unwrap().to_string_lossy().into_owned();
            let argv = argv.iter().map(|a| (*a).to_owned()).collect();
            self.seen.lock().unwrap().push((name, argv));
            self.reply.lock().unwrap().take().expect("one call")
        }
    }

    fn run(tool: Tool, fake: &Fake, path: &Path) -> Outcome {
        let at = Place {
            root: Path::new("/repo"),
            rel: Path::new(""),
            files: &[],
        };
        run_tool(fake, tool, &at, path.as_os_str(), None, tool.timeout())
    }

    #[test]
    fn a_missing_binary_is_skipped_without_running_anything() {
        let dir = bin_dir(&[]);
        let fake = Fake::said(Ok(raw(0, b"", "")));
        let out = run(Tool::Tflint, &fake, dir.path());
        assert_eq!(out, Outcome::Skipped(MissingTool(Tool::Tflint)));
        assert!(fake.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn the_binary_and_argv_are_the_tools_own() {
        let dir = bin_dir(&["tflint"]);
        let fake = Fake::said(Ok(raw(2, TFLINT_FINDINGS, "")));
        let out = run(Tool::Tflint, &fake, dir.path());
        assert!(matches!(&out, Outcome::Ran(found) if found.len() == 3));
        let seen = fake.seen.lock().unwrap();
        assert_eq!(seen[0].0, "tflint");
        assert_eq!(seen[0].1, ["--recursive", "--format=json"]);
    }

    #[test]
    fn a_non_zero_exit_with_parseable_stdout_still_ran() {
        let dir = bin_dir(&["golangci-lint"]);
        let fake = Fake::said(Ok(raw(1, GOLANGCI_FINDINGS, "")));
        let out = run(Tool::GolangciLint, &fake, dir.path());
        assert!(matches!(&out, Outcome::Ran(found) if found.len() == 12));
    }

    #[test]
    fn unparseable_stdout_fails_with_code_and_stderr() {
        let dir = bin_dir(&["tflint"]);
        let fake = Fake::said(Ok(raw(3, b"", "Failed to load config\n")));
        let Outcome::Failed(text) = run(Tool::Tflint, &fake, dir.path()) else {
            panic!("expected a failure");
        };
        assert!(text.starts_with("Failed to load config (exited with 3: cannot read tflint"));
    }

    #[test]
    fn stderr_is_redacted_and_shortened() {
        let dir = bin_dir(&["tflint"]);
        let noise = format!(
            "fetch https://user:hunter2@example.com/x {}",
            "z".repeat(900)
        );
        let fake = Fake::said(Ok(raw(1, b"", &noise)));
        let Outcome::Failed(text) = run(Tool::Tflint, &fake, dir.path()) else {
            panic!("expected a failure");
        };
        assert!(!text.contains("hunter2") && text.contains("***"));
        assert!(text.chars().count() < 600);
    }

    #[test]
    fn output_over_the_cap_is_failed_and_not_parsed() {
        let dir = bin_dir(&["tflint"]);
        let mut big = TFLINT_FINDINGS.to_vec();
        big.resize(OUTPUT_CAP + 1, b' ');
        let fake = Fake::said(Ok(raw(0, &big, "")));
        let out = run(Tool::Tflint, &fake, dir.path());
        assert_eq!(
            out,
            Outcome::Failed("tflint printed more than 16 MiB".into())
        );
    }

    #[test]
    fn a_timeout_or_spawn_error_is_failed_with_a_one_line_reason() {
        let dir = bin_dir(&["tflint"]);
        let timeout = ProcessError::Timeout {
            program: "tflint".into(),
            argv: vec![],
            after: Duration::from_secs(30),
        };
        let fake = Fake::said(Err(timeout));
        let Outcome::Failed(text) = run(Tool::Tflint, &fake, dir.path()) else {
            panic!("expected a failure");
        };
        assert!(text.starts_with("timed out after"));
    }

    #[test]
    fn govulncheck_runs_through_go_never_as_its_own_binary() {
        let alone = bin_dir(&["govulncheck"]);
        let fake = Fake::said(Ok(raw(0, GOVULNCHECK_FINDINGS, "")));
        let out = run(Tool::Govulncheck, &fake, alone.path());
        assert_eq!(out, Outcome::Skipped(MissingTool(Tool::Govulncheck)));
        assert!(fake.seen.lock().unwrap().is_empty());
        let with_go = bin_dir(&["go"]);
        let out = run(Tool::Govulncheck, &fake, with_go.path());
        assert!(
            matches!(&out, Outcome::Ran(found) if found.len() == 4),
            "{out:?}"
        );
        let seen = fake.seen.lock().unwrap();
        assert_eq!(seen[0].0, "go");
        assert_eq!(
            seen[0].1,
            [
                "run",
                "golang.org/x/vuln/cmd/govulncheck@latest",
                "-json",
                "./..."
            ]
        );
    }

    #[test]
    fn a_reported_tool_error_is_failed_not_clean() {
        let dir = bin_dir(&["tflint"]);
        let fake = Fake::said(Ok(raw(1, TFLINT_ERRORS, "")));
        let Outcome::Failed(text) = run(Tool::Tflint, &fake, dir.path()) else {
            panic!("expected a failure");
        };
        assert!(text.contains("tflint reported: Failed to run in ."));
    }

    #[test]
    fn the_child_gets_the_searched_path() {
        let dir = bin_dir(&["tflint"]);
        let fake = Fake::said(Ok(raw(0, TFLINT_FINDINGS, "")));
        run(Tool::Tflint, &fake, dir.path());
        let seen = fake.path.lock().unwrap().clone();
        assert_eq!(seen.as_deref(), Some(dir.path().as_os_str()));
    }

    #[test]
    fn the_real_runner_sets_the_child_path() {
        let env = mono_core::process::find_on_path(OsStr::new("/usr/bin:/bin"), "env")
            .expect("env on this machine");
        let dir = tempfile::tempdir().unwrap();
        let path = OsStr::new("/a:/b");
        let out = ProgramRunner
            .run(&env, dir.path(), &[], path, Duration::from_secs(5))
            .unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("\nPATH=/a:/b\n"));
    }

    #[test]
    fn paths_in_a_failure_lose_the_cwd_and_the_home_prefix() {
        let cwd = Path::new("/home/ada/repo/svc");
        let text = "open /home/ada/repo/svc/main.go: in /home/ada/repo/svc; cache /home/ada/.cache";
        assert_eq!(
            scrub(text, cwd, Some("/home/ada")),
            "open main.go: in .; cache ~/.cache"
        );
        assert_eq!(scrub("a /x", Path::new("/"), None), "a /x");
        assert_eq!(scrub("a /x", Path::new("/r"), Some("/")), "a /x");
    }

    #[test]
    fn a_failure_text_never_carries_the_working_directory() {
        let dir = bin_dir(&["tflint"]);
        let fake = Fake::said(Ok(raw(2, b"", "cannot open /repo/x.tf")));
        let Outcome::Failed(text) = run(Tool::Tflint, &fake, dir.path()) else {
            panic!("expected a failure");
        };
        assert!(!text.contains("/repo") && text.contains("cannot open x.tf"));
    }

    #[test]
    fn a_signal_exit_is_named_in_the_failure() {
        let signalled = Raw {
            code: None,
            stdout: Vec::new(),
            stderr: String::new(),
        };
        assert!(failure_text(&signalled, "p").starts_with("exited with a signal: p"));
    }

    #[test]
    fn the_real_runner_returns_output_of_a_failing_child() {
        let dir = tempfile::tempdir().unwrap();
        let git = mono_git::run::Git::locate().unwrap().binary;
        let out = ProgramRunner
            .run(
                &git,
                dir.path(),
                &["no-such-subcommand"],
                OsStr::new("/usr/bin"),
                Duration::from_secs(5),
            )
            .unwrap();
        assert_ne!(out.code, Some(0));
        assert!(!out.stderr.is_empty());
    }

    #[test]
    fn the_real_runner_gives_the_child_a_utf8_locale() {
        let env = mono_core::process::find_on_path(OsStr::new("/usr/bin:/bin"), "env")
            .expect("env on this machine");
        let dir = tempfile::tempdir().unwrap();
        let out = ProgramRunner
            .run(
                &env,
                dir.path(),
                &[],
                OsStr::new("/a"),
                Duration::from_secs(5),
            )
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(said.contains("\nLC_ALL=C.UTF-8\n"), "{said}");
        assert!(said.contains("\nNO_COLOR=1\n"), "{said}");
    }

    #[test]
    fn the_locale_failure_names_its_cause_first() {
        let dir = bin_dir(&["ansible-lint"]);
        let fake = Fake::said(Ok(raw(1, b"", ANSIBLE_LOCALE_STDERR)));
        let Outcome::Failed(text) = run(Tool::AnsibleLint, &fake, dir.path()) else {
            panic!("expected a failure");
        };
        let cause = "ERROR: Ansible requires the locale encoding to be UTF-8; Detected None.";
        assert!(text.starts_with(cause), "{text}");
        assert!(text.contains("CalledProcessError"), "{text}");
        assert!(text.contains("exited with 1"), "{text}");
        assert!(!text.contains("File \"") && !text.contains("~~~"), "{text}");
    }

    #[test]
    fn ansi_codes_never_reach_the_failure_text() {
        let dir = bin_dir(&["ansible-lint"]);
        assert!(ANSIBLE_BAD_CONFIG_STDERR.contains('\u{1b}'));
        let fake = Fake::said(Ok(raw(1, b"", ANSIBLE_BAD_CONFIG_STDERR)));
        let Outcome::Failed(text) = run(Tool::AnsibleLint, &fake, dir.path()) else {
            panic!("expected a failure");
        };
        assert!(!text.contains('\u{1b}'), "{text}");
        let cause = "yaml.parser.ParserError: while parsing a flow node";
        assert!(text.starts_with(cause), "{text}");
        assert!(
            text.contains("did not find expected node content"),
            "{text}"
        );
    }

    #[test]
    fn an_exit_code_outside_the_tools_table_is_a_failure() {
        let dir = bin_dir(&["ansible-lint"]);
        let fake = Fake::said(Ok(raw(3, ANSIBLE_CLEAN, "bad option\n")));
        let Outcome::Failed(text) = run(Tool::AnsibleLint, &fake, dir.path()) else {
            panic!("expected a failure");
        };
        assert!(text.starts_with("bad option"), "{text}");
        assert!(text.contains("exited with 3"), "{text}");
    }

    #[test]
    fn the_findings_code_of_each_tool_counts_as_run() {
        let cases: [(Tool, i32, &[u8]); 4] = [
            (Tool::AnsibleLint, 2, ANSIBLE_FINDINGS),
            (Tool::AnsibleLint, 0, ANSIBLE_CLEAN),
            (Tool::Tflint, 2, TFLINT_FINDINGS),
            (Tool::GolangciLint, 1, GOLANGCI_FINDINGS),
        ];
        for (tool, code, stdout) in cases {
            let dir = bin_dir(&[tool.binary()]);
            let fake = Fake::said(Ok(raw(code, stdout, "")));
            let out = run(tool, &fake, dir.path());
            assert!(matches!(out, Outcome::Ran(_)), "{tool:?} {code}: {out:?}");
        }
        for (tool, code) in [(Tool::AnsibleLint, 1), (Tool::GolangciLint, 2)] {
            assert!(!accepted(tool, Some(code)), "{tool:?} {code}");
        }
        assert!(accepted(Tool::Govulncheck, Some(3)));
        assert!(!accepted(Tool::Tflint, None));
    }

    #[test]
    fn ansi_sequences_are_removed_and_plain_text_kept() {
        let coloured =
            "\u{1b}[1;35mError\u{1b}[0m: \u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{7} \u{1b}(Bok";
        assert_eq!(strip_ansi(coloured), "Error: link ok");
        assert_eq!(strip_ansi("plain ü"), "plain ü");
        assert_eq!(strip_ansi("cut \u{1b}["), "cut ");
    }
}
