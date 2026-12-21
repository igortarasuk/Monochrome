use std::path::{Path, PathBuf};

use mono_core::settings::{Key, Result as SettingsResult, Scope, Settings};
use mono_git::run::redact;

mod ansible_lint;
mod golangci;
mod govulncheck;
mod modules;
mod runner;
mod scan;
mod stamps;
#[cfg(test)]
mod testing;
mod tflint;

pub use modules::go_modules;
pub use mono_core::diagnostics::{Diagnostic, Severity, Tool};
pub(crate) use runner::run_tool;
pub use runner::{MissingTool, Outcome, ProgramRunner, Raw, ToolRun};
pub(crate) use runner::{launcher, run_with};
pub use scan::{Cover, Report, Target, scan, scan_target};
pub use stamps::Stamps;

const MESSAGE_MAX: usize = 200;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("cannot read {tool} output: {message}")]
    Parse { tool: &'static str, message: String },
    #[error("{tool} reported: {message}")]
    Reported { tool: &'static str, message: String },
}

fn tidy(problem: impl std::fmt::Display) -> String {
    let text = redact(&problem.to_string());
    let one: Vec<&str> = text.split_whitespace().collect();
    one.join(" ").chars().take(MESSAGE_MAX).collect()
}

pub(crate) fn parse_error(tool: Tool, problem: impl std::fmt::Display) -> Error {
    Error::Parse {
        tool: tool.binary(),
        message: tidy(problem),
    }
}

pub(crate) fn reported(tool: Tool, problem: impl std::fmt::Display) -> Error {
    Error::Reported {
        tool: tool.binary(),
        message: tidy(problem),
    }
}

pub(crate) fn parse(
    tool: Tool,
    stdout: &[u8],
    repo_root: &Path,
    root_rel: &Path,
) -> Result<Vec<Diagnostic>, Error> {
    match tool {
        Tool::Tflint => tflint::parse(stdout, root_rel),
        Tool::AnsibleLint => ansible_lint::parse(stdout, root_rel),
        Tool::GolangciLint => golangci::parse(stdout, repo_root, root_rel),
        Tool::Govulncheck => govulncheck::parse(stdout, repo_root, root_rel),
    }
}

pub(crate) fn repo_path(root_rel: &Path, file: &str) -> PathBuf {
    root_rel.join(file.strip_prefix("./").unwrap_or(file))
}

fn on() -> bool {
    true
}

pub fn installed(path_env: &std::ffi::OsStr) -> Vec<Tool> {
    Tool::ALL
        .into_iter()
        .filter(|t| mono_core::process::find_on_path(path_env, t.program()).is_some())
        .collect()
}

pub fn enabled(settings: &Settings, scope: &Scope) -> SettingsResult<Vec<Tool>> {
    let mut out = Vec::new();
    for tool in Tool::ALL {
        if settings.get(scope, &Key::new(tool.setting(), on))? {
            out.push(tool);
        }
    }
    Ok(out)
}

pub(crate) fn applies(tool: Tool, root: &Path, dirs: &[modules::Dir]) -> bool {
    let ext = |name: &str, wanted: &[&str]| {
        Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| wanted.contains(&e))
    };
    match tool {
        Tool::Tflint => dirs.iter().any(|d| d.files.iter().any(|f| ext(f, &["tf"]))),
        Tool::AnsibleLint => dirs.iter().any(|d| {
            d.rel.file_name().is_some_and(|n| n == "roles")
                || d.files
                    .iter()
                    .filter(|f| ext(f, &["yml", "yaml"]))
                    .any(|f| modules::is_playbook(&root.join(&d.rel).join(f)))
        }),
        Tool::GolangciLint | Tool::Govulncheck => {
            dirs.iter().any(|d| d.files.iter().any(|f| f == "go.mod"))
        }
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    pub(crate) const TFLINT_FINDINGS: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/tflint_findings.json");
    pub(crate) const TFLINT_ERRORS: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/tflint_errors.json");
    pub(crate) const GOLANGCI_NESTED: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/golangci_lint_nested.txt");
    pub(crate) const TFLINT_CLEAN: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/tflint_clean.json");
    pub(crate) const ANSIBLE_FINDINGS: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/ansible_lint_findings.json");
    pub(crate) const ANSIBLE_LOCALE_STDERR: &str =
        include_str!("../../../../tests/fixtures/lint/ansible_lint_locale_stderr.txt");
    pub(crate) const ANSIBLE_BAD_CONFIG_STDERR: &str =
        include_str!("../../../../tests/fixtures/lint/ansible_lint_bad_config_stderr.txt");
    pub(crate) const ANSIBLE_FILE: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/ansible_lint_file.json");
    pub(crate) const ANSIBLE_CLEAN: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/ansible_lint_clean.json");
    pub(crate) const ANSIBLE_WORKTREE: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/ansible_lint_worktree.json");
    pub(crate) const GOLANGCI_FINDINGS: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/golangci_lint_findings.txt");
    pub(crate) const GOLANGCI_CLEAN: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/golangci_lint_clean.txt");
    pub(crate) const GOVULNCHECK_FINDINGS: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/govulncheck_findings.json");
    pub(crate) const GOVULNCHECK_CLEAN: &[u8] =
        include_bytes!("../../../../tests/fixtures/lint/govulncheck_clean.json");
}

#[cfg(test)]
mod tests;
