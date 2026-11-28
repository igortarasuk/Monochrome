use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mono_core::process::Error as ProcessError;
use mono_git::run::redact;

use super::claude::locate;
use super::profiles::CONFIG_ENV;
use crate::lint::{Raw, ToolRun};

#[derive(Clone, Debug, Default)]
pub struct HelpRunner {
    pub config: Option<PathBuf>,
}

impl ToolRun for HelpRunner {
    fn run(
        &self,
        binary: &Path,
        cwd: &Path,
        argv: &[&str],
        path: &OsStr,
        timeout: Duration,
    ) -> Result<Raw, ProcessError> {
        let program = crate::lint::launcher(binary, path);
        let program = match &self.config {
            Some(d) => program.with_env(CONFIG_ENV, d),
            None => program.without_env(CONFIG_ENV),
        };
        crate::lint::run_with(&program, cwd, argv, timeout)
    }
}

const HELP_TIMEOUT: Duration = Duration::from_secs(15);
const STDERR_MAX: usize = 300;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelChoices {
    pub aliases: Vec<String>,
    pub free_text: bool,
    pub modes: Vec<String>,
    pub efforts: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ModelsError {
    #[error("claude not found on PATH")]
    NotFound,
    #[error("claude --help failed: {0}")]
    Failed(String),
    #[error("claude --help has no --model option")]
    NoModelOption,
}

fn paragraph(help: &str, flag: &str) -> Option<String> {
    let mut lines = help.lines();
    let lead = format!("{flag} ");
    let head = lines.find(|l| l.trim_start().starts_with(&lead))?;
    let indent = |l: &str| l.len() - l.trim_start().len();
    let base = indent(head);
    let mut words: Vec<&str> = head.split_whitespace().skip(2).collect();
    for l in lines {
        if l.trim().is_empty() || indent(l) <= base {
            break;
        }
        words.extend(l.split_whitespace());
    }
    Some(words.join(" "))
}

fn quoted(text: &str) -> Vec<String> {
    text.split('\'')
        .skip(1)
        .step_by(2)
        .filter(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(str::to_owned)
        .collect()
}

fn double_quoted(text: &str) -> Vec<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .filter(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(str::to_owned)
        .collect()
}

fn listed(text: &str) -> Vec<String> {
    let Some((_, tail)) = text.rsplit_once('(') else {
        return Vec::new();
    };
    let inner = tail.split_once(')').map_or(tail, |(i, _)| i);
    inner
        .split(',')
        .map(str::trim)
        .filter(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(str::to_owned)
        .collect()
}

pub fn parse_help(help: &str) -> Result<ModelChoices, ModelsError> {
    let text = paragraph(help, "--model").ok_or(ModelsError::NoModelOption)?;
    let modes = paragraph(help, "--permission-mode").map_or_else(Vec::new, |p| {
        p.split_once("choices:")
            .map_or_else(Vec::new, |(_, c)| double_quoted(c))
    });
    let efforts = paragraph(help, "--effort").map_or_else(Vec::new, |p| listed(&p));
    Ok(ModelChoices {
        aliases: quoted(&text),
        free_text: text.contains("full name"),
        modes,
        efforts,
    })
}

pub fn load(
    runner: &dyn ToolRun,
    path_env: &OsStr,
    cwd: &Path,
) -> Result<ModelChoices, ModelsError> {
    let binary = locate(path_env).ok_or(ModelsError::NotFound)?;
    let raw = runner
        .run(&binary, cwd, &["--help"], path_env, HELP_TIMEOUT)
        .map_err(|e| ModelsError::Failed(redact(&e.to_string())))?;
    if raw.code != Some(0) {
        let err: String = redact(raw.stderr.trim()).chars().take(STDERR_MAX).collect();
        return Err(ModelsError::Failed(format!("exit {:?}: {err}", raw.code)));
    }
    parse_help(&String::from_utf8_lossy(&raw.stdout))
}

#[cfg(test)]
mod tests;
