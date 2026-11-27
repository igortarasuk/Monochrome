use serde_json::Value;

use super::{Key, Result, Scope, Setting, Settings};

pub(super) const ENDPOINT: Key<String> = Key::new(Setting::LinearEndpoint, String::new);
pub(super) const KEY_FILE: Key<String> = Key::new(Setting::LinearKeyFile, String::new);

pub(super) const TEAM: Key<String> = Key::new(Setting::LinearTeam, String::new);
pub(super) const PROJECTS: Key<String> = Key::new(Setting::LinearProjects, String::new);
pub const PLANNER: Key<String> = Key::new(Setting::LinearPlanner, String::new);

pub(super) fn planner(t: &str) -> std::result::Result<Value, String> {
    if t.is_empty() || uuid::Uuid::parse_str(t).is_ok() {
        Ok(Value::String(t.into()))
    } else {
        Err("a mono id".into())
    }
}

fn planner_id(t: &str) -> Option<crate::domain::MonoId> {
    uuid::Uuid::parse_str(t).ok().map(crate::domain::MonoId)
}

fn project_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn projects_text(t: &str) -> String {
    project_list(t).join(", ")
}
pub(super) const WEEK_TARGET: Key<u16> =
    Key::new(Setting::LinearWeekTargetHours, default_week_target);

pub(super) const REFRESH: Key<u16> = Key::new(Setting::LinearRefreshSecs, default_refresh);
pub const REFRESH_DEFAULT: u16 = 60;

fn default_refresh() -> u16 {
    REFRESH_DEFAULT
}

pub(super) const WEEK_TARGET_MIN: u16 = 1;
pub(super) const WEEK_TARGET_MAX: u16 = 80;
pub(super) const WEEK_TARGET_DEFAULT: u16 = 40;

fn default_week_target() -> u16 {
    WEEK_TARGET_DEFAULT
}

const LOOPBACK: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

pub(super) fn endpoint(t: &str) -> std::result::Result<Value, String> {
    let loopback = t.strip_prefix("http://").is_some_and(|rest| {
        let authority = rest.split('/').next().unwrap_or_default();
        LOOPBACK.iter().any(|h| {
            authority == *h
                || authority
                    .strip_prefix(h)
                    .is_some_and(|r| r.starts_with(':'))
        })
    });
    let ok = t.is_empty() || t.starts_with("https://") || loopback;
    if ok && !t.contains(char::is_whitespace) {
        Ok(Value::String(t.into()))
    } else {
        Err("https, or http to 127.0.0.1, localhost or [::1]".into())
    }
}

pub(super) fn team(t: &str) -> std::result::Result<Value, String> {
    if t.chars().any(char::is_whitespace) {
        Err("a team key has no spaces".into())
    } else {
        Ok(Value::String(t.into()))
    }
}

pub(super) const TOKEN_MAX: usize = 512;

pub(super) fn token(t: &str) -> std::result::Result<Value, String> {
    if t.is_empty() {
        Err("the token cannot be empty".into())
    } else if t.len() > TOKEN_MAX {
        Err(format!("at most {TOKEN_MAX} characters"))
    } else if t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Err("a token has no spaces or control characters".into())
    } else {
        Ok(Value::String(t.into()))
    }
}

pub(super) fn week_target(t: &str) -> std::result::Result<Value, String> {
    let n: u16 = t.parse().map_err(|_| "a whole number".to_string())?;
    if (WEEK_TARGET_MIN..=WEEK_TARGET_MAX).contains(&n) {
        Ok(Value::from(n))
    } else {
        Err(format!("between {WEEK_TARGET_MIN} and {WEEK_TARGET_MAX}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinearSettings {
    pub endpoint: String,
    pub key_file: String,
    pub team: String,
    pub projects: Vec<String>,
    pub planner: Option<crate::domain::MonoId>,
    pub week_target_hours: u16,
    pub refresh_secs: u16,
}

impl Default for LinearSettings {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            key_file: String::new(),
            team: String::new(),
            projects: Vec::new(),
            planner: None,
            week_target_hours: WEEK_TARGET_DEFAULT,
            refresh_secs: REFRESH_DEFAULT,
        }
    }
}

impl LinearSettings {
    pub fn load(settings: &Settings) -> Result<Self> {
        let g = Scope::Global;
        Ok(Self {
            endpoint: settings.get(&g, &ENDPOINT)?,
            key_file: settings.get(&g, &KEY_FILE)?,
            team: settings.get(&g, &TEAM)?,
            projects: project_list(&settings.get(&g, &PROJECTS)?),
            planner: planner_id(&settings.get(&g, &PLANNER)?),
            week_target_hours: settings.get(&g, &WEEK_TARGET)?,
            refresh_secs: settings.get(&g, &REFRESH)?,
        })
    }
}
