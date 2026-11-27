use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mono_git::run::redact;
use serde::Deserialize;

use super::claude::locate;
use super::models::HelpRunner;
use super::profiles::{Home, Profile};
use crate::lint::ToolRun;

const STATUS_ARGS: [&str; 3] = ["auth", "status", "--json"];
const STATUS_TIMEOUT: Duration = Duration::from_secs(15);
const STDERR_MAX: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    Ok {
        account: Option<String>,
        method: String,
    },
    Problem(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub name: String,
    pub dir: Option<PathBuf>,
    pub health: Health,
}

impl Checked {
    pub fn notice(&self) -> Option<String> {
        match &self.health {
            Health::Ok { .. } => None,
            Health::Problem(why) => Some(format!("profile {}: {why}", self.name)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub logged_in: bool,
    #[serde(default)]
    pub auth_method: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub org_name: Option<String>,
}

pub fn parse_status(text: &str) -> Result<Status, String> {
    serde_json::from_str(text.trim()).map_err(|e| format!("auth status unreadable: {e}"))
}

pub fn health(status: &Status, shown: &str) -> Health {
    if !status.logged_in {
        return Health::Problem(format!("not signed in under {shown}"));
    }
    let account: Vec<&str> = [status.email.as_deref(), status.org_name.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    Health::Ok {
        account: (!account.is_empty()).then(|| account.join(" · ")),
        method: status.auth_method.clone(),
    }
}

pub fn check(
    runner: &dyn ToolRun,
    path_env: &OsStr,
    home: &Home,
    name: &str,
    profile: Option<&Profile>,
) -> Checked {
    let dir = home.dir_for(profile);
    let health = match profile {
        None => Health::Problem(super::profiles::NO_PROFILE.into()),
        Some(_) => probe(runner, path_env, dir.as_deref()),
    };
    Checked {
        name: name.to_owned(),
        dir,
        health,
    }
}

fn probe(runner: &dyn ToolRun, path_env: &OsStr, dir: Option<&Path>) -> Health {
    let Some(dir) = dir else {
        return Health::Problem("no config dir".into());
    };
    if dir.is_absolute() && !dir.is_dir() {
        return Health::Problem("directory missing".into());
    }
    let Some(binary) = locate(path_env) else {
        return Health::Problem("claude not found on PATH".into());
    };
    let raw = match runner.run(
        &binary,
        Path::new("/"),
        &STATUS_ARGS,
        path_env,
        STATUS_TIMEOUT,
    ) {
        Ok(r) => r,
        Err(e) => return Health::Problem(redact(&e.to_string())),
    };
    if !matches!(raw.code, Some(0 | 1)) {
        let err: String = redact(raw.stderr.trim()).chars().take(STDERR_MAX).collect();
        return Health::Problem(format!("auth status exit {:?}: {err}", raw.code));
    }
    match parse_status(&String::from_utf8_lossy(&raw.stdout)) {
        Ok(s) => health(&s, &dir.display().to_string()),
        Err(e) => Health::Problem(e),
    }
}

pub fn session(path_env: &OsStr, home: &Home, name: &str, profile: Option<&Profile>) -> Checked {
    let runner = HelpRunner {
        config: home.dir_for(profile),
    };
    check(&runner, path_env, home, name, profile)
}

pub fn check_all(path_env: &OsStr, home: &Home, profiles: &[Profile]) -> Vec<Checked> {
    profiles
        .iter()
        .map(|p| session(path_env, home, &p.name, Some(p)))
        .collect()
}

#[cfg(test)]
mod tests;
