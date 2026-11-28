use std::path::Path;
use std::sync::Mutex;

use serde_json::Value;

use super::{Error, Key, Result, Scope, Setting, Settings};
use crate::domain::RepoId;
use crate::redact::{
    self, Rule, RuleError, builtin_rules, faults, shrinks, validate, with_builtins,
};
use crate::store;

pub(super) const RETENTION_MAX: u16 = 3650;

pub(super) const RETENTION_DAYS: Key<u16> = Key::new(Setting::AuditRetentionDays, || 0);
pub(super) const RULES: Key<String> = Key::new(Setting::AuditRules, builtin_text);
pub(super) const PROXY: Key<bool> = Key::new(Setting::AuditProxy, || true);
pub(super) const SENSITIVE_FILES: Key<Vec<String>> =
    Key::new(Setting::AuditSensitiveFiles, sensitive_defaults);

fn sensitive_defaults() -> Vec<String> {
    crate::redact::SENSITIVE_FILES
        .iter()
        .map(|g| (*g).to_owned())
        .collect()
}
pub(super) const UPSTREAM: Key<String> = Key::new(Setting::ApiUpstream, default_upstream);

pub const DEFAULT_UPSTREAM: &str = "https://api.anthropic.com";

fn default_upstream() -> String {
    DEFAULT_UPSTREAM.to_owned()
}

fn builtin_text() -> String {
    serde_json::to_string(&builtin_rules()).unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditSettings {
    pub retention_days: u16,
}

impl AuditSettings {
    pub fn load(settings: &Settings) -> Result<Self> {
        let g = Scope::Global;
        Ok(Self {
            retention_days: settings.get(&g, &RETENTION_DAYS)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionAudit {
    pub proxy: bool,
    pub upstream: String,
    pub rules: Vec<Rule>,
    pub sensitive_files: Vec<String>,
    pub env: std::result::Result<super::EnvLoad, String>,
    pub default_branch: Option<String>,
    pub allow_bypass: bool,
}

impl SessionAudit {
    pub fn load(settings: &Settings, scope: &Scope) -> Result<Self> {
        let upstream = settings.get(&Scope::Global, &UPSTREAM)?;
        Ok(Self {
            proxy: settings.get(scope, &PROXY)?,
            upstream: if upstream.trim().is_empty() {
                default_upstream()
            } else {
                upstream
            },
            rules: session_rules(settings, scope)?,
            sensitive_files: settings.get(scope, &SENSITIVE_FILES)?,
            env: super::EnvSettings::session(settings, scope),
            default_branch: None,
            allow_bypass: false,
        })
    }

    pub fn for_project(
        settings: &Settings,
        root: &Path,
    ) -> Result<(Option<crate::domain::RepoId>, Self)> {
        let found = crate::store::repos::get_by_path(settings.store().conn(), root)?;
        let id = found.as_ref().map(|r| r.id);
        let scope = id.map_or(Scope::Global, Scope::Repo);
        let mut audit = Self::load(settings, &scope)?;
        if let Some(id) = id {
            audit.allow_bypass = super::AgentSettings::bypass(settings, id)?;
        }
        audit.default_branch = found.map(|r| r.default_branch);
        Ok((id, audit))
    }

    pub fn prefill_upstream(settings: &Settings, inherited: Option<&str>) -> Result<bool> {
        let Some(url) = inherited.map(str::trim).filter(|u| upstream(u).is_ok()) else {
            return Ok(false);
        };
        if url.is_empty() || settings.get_own(&Scope::Global, &UPSTREAM)?.is_some() {
            return Ok(false);
        }
        settings.set(&Scope::Global, &UPSTREAM, &url.to_owned())?;
        Ok(true)
    }
}

pub fn project_key(id: RepoId) -> String {
    Scope::Repo(id).text()
}

pub fn pin_to_project(rule: &mut Rule, id: RepoId) {
    rule.scope = redact::Scope::Project;
    rule.project = Some(project_key(id));
}

pub fn rules_for(all: &[Rule], scope: &Scope) -> Vec<Rule> {
    let own = match scope {
        Scope::Repo(id) => Some(project_key(*id)),
        Scope::Global => None,
    };
    let mine = all.iter().filter(|r| own.is_some() && r.project == own);
    let shared = all.iter().filter(|r| r.project.is_none());
    mine.chain(shared).cloned().collect()
}

fn session_rules(settings: &Settings, scope: &Scope) -> Result<Vec<Rule>> {
    let all = stored_rules(settings)?;
    if let Scope::Repo(_) = scope
        && settings.get_own(scope, &RULES)?.is_some()
    {
        return Err(Error::Invalid(
            "audit.rules: this project's old list does not parse".into(),
        ));
    }
    let mut rules = rules_for(&all, scope);
    for r in &mut rules {
        r.project = None;
    }
    Ok(rules)
}

pub fn stored_rules(settings: &Settings) -> Result<Vec<Rule>> {
    let global = Scope::Global.text();
    let rows = store::settings::list_key(settings.store().conn(), RULES.name)?;
    if rows.iter().all(|(scope, _)| *scope == global) {
        let text = match rows.into_iter().next() {
            Some((_, json)) => serde_json::from_str(&json)?,
            None => builtin_text(),
        };
        return parse_rules(&text).map_err(Error::Invalid);
    }
    let (rules, folded) = super::immediate(settings, |conn| fold_projects(conn, &global))?;
    settings.notify(RULES.name, &Scope::Global);
    for scope in folded.iter().filter_map(|s| Scope::parse(s)) {
        settings.notify(RULES.name, &scope);
    }
    Ok(rules)
}

pub type Fault = (usize, RuleError);

pub fn stored_rules_marked(settings: &Settings) -> Result<(Vec<Rule>, Vec<Fault>)> {
    let refused = match stored_rules(settings) {
        Ok(rules) => return Ok((rules, Vec::new())),
        Err(e) => e,
    };
    let global = Scope::Global.text();
    let rows = store::settings::list_key(settings.store().conn(), RULES.name)?;
    let Some((_, json)) = rows.into_iter().find(|(scope, _)| *scope == global) else {
        return Err(refused);
    };
    let text: String = serde_json::from_str(&json)?;
    let Ok(rules) = serde_json::from_str::<Vec<Rule>>(&text) else {
        return Err(refused);
    };
    let rules = with_builtins(rules);
    let marked = faults(&rules);
    if marked.is_empty() {
        return Err(refused);
    }
    Ok((rules, marked))
}

static EDITING: Mutex<()> = Mutex::new(());

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error(transparent)]
    Settings(#[from] Error),
    #[error("{0}")]
    Refused(String),
}

fn write_rules(settings: &Settings, rules: &[Rule]) -> Result<()> {
    let text = serde_json::to_string(rules)?;
    let parsed = Setting::AuditRules.parse(&text).map_err(Error::Invalid)?;
    settings.write_unlocked(&Scope::Global, Setting::AuditRules, &parsed)
}

/// The only way to change the stored rule list: the read, the edit and the write happen under one
/// lock, so two editors in a process cannot overwrite each other. A list with faults is refused.
pub fn edit_rules<T>(
    settings: &Settings,
    edit: impl FnOnce(Vec<Rule>) -> std::result::Result<(Vec<Rule>, T), String>,
) -> std::result::Result<T, EditError> {
    let _one = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (next, out) = edit(stored_rules(settings)?).map_err(EditError::Refused)?;
    write_rules(settings, &next)?;
    Ok(out)
}

/// Like [`edit_rules`], for a list that may hold marked faults: it then only accepts a change that
/// shrinks the faults, see [`write_shrinking`].
pub fn edit_rules_marked<T>(
    settings: &Settings,
    edit: impl FnOnce(&[Rule], &[Fault]) -> std::result::Result<(Vec<Rule>, T), String>,
) -> std::result::Result<T, EditError> {
    let _one = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (all, marked) = stored_rules_marked(settings)?;
    let (next, out) = edit(&all, &marked).map_err(EditError::Refused)?;
    if marked.is_empty() {
        validate(&next).map_err(|e| Error::Invalid(e.to_string()))?;
        write_rules(settings, &next)?;
    } else {
        write_shrinking(settings, &next)?;
    }
    Ok(out)
}

pub(super) fn write_shrinking(settings: &Settings, next: &[Rule]) -> Result<()> {
    let global = Scope::Global.text();
    super::immediate(settings, |conn| {
        let rows = store::settings::list_key(conn, RULES.name)?;
        let text = match rows.iter().find(|(scope, _)| *scope == global) {
            Some((_, json)) => serde_json::from_str(json)?,
            None => builtin_text(),
        };
        let stored = with_builtins(serde_json::from_str::<Vec<Rule>>(&text)?);
        shrinks(&stored, next).map_err(|e| Error::Invalid(format!("audit.rules: {e}")))?;
        let text = serde_json::to_string(&serde_json::to_string(next)?)?;
        store::settings::set_text(conn, &global, RULES.name, &text)?;
        Ok(())
    })?;
    settings.notify(RULES.name, &Scope::Global);
    Ok(())
}

fn fold_projects(conn: &rusqlite::Connection, global: &str) -> Result<(Vec<Rule>, Vec<String>)> {
    let rows = store::settings::list_key(conn, RULES.name)?;
    let text = match rows.iter().find(|(scope, _)| scope == global) {
        Some((_, json)) => serde_json::from_str(json)?,
        None => builtin_text(),
    };
    let mut rules = parse_rules(&text).map_err(Error::Invalid)?;
    let mut folded = Vec::new();
    for (scope, json) in rows.iter().filter(|(scope, _)| scope != global) {
        let Ok(theirs) = serde_json::from_str::<String>(json)
            .map_err(|e| e.to_string())
            .and_then(|t| parse_rules(&t))
        else {
            continue;
        };
        fold(&mut rules, scope, theirs);
        folded.push(scope.clone());
    }
    validate(&rules).map_err(|e| Error::Invalid(format!("audit.rules: {e}")))?;
    let stored = serde_json::to_string(&serde_json::to_string(&rules)?)?;
    store::settings::set_text(conn, global, RULES.name, &stored)?;
    for scope in &folded {
        store::settings::delete(conn, scope, RULES.name)?;
    }
    Ok((rules, folded))
}

fn fold(rules: &mut Vec<Rule>, project: &str, theirs: Vec<Rule>) {
    let mut at = 0;
    for mut r in theirs {
        if r.is_builtin() || rules.contains(&r) {
            continue;
        }
        r.scope = redact::Scope::Project;
        r.project = Some(project.to_owned());
        let base = r.id.clone();
        let mut n = 1;
        while rules.iter().any(|x| x.id == r.id) {
            n += 1;
            r.id = format!("{base}-{n}");
        }
        rules.insert(at, r);
        at += 1;
    }
}

pub fn parse_rules(text: &str) -> std::result::Result<Vec<Rule>, String> {
    let rules: Vec<Rule> = serde_json::from_str(text)
        .map_err(|e| format!("audit.rules does not parse: line {}", e.line()))?;
    let rules = with_builtins(rules);
    validate(&rules).map_err(|e| format!("audit.rules: {e}"))?;
    Ok(rules)
}

pub(super) fn rules_text(t: &str) -> std::result::Result<Value, String> {
    let rules: Vec<Rule> =
        serde_json::from_str(t).map_err(|e| format!("not a rule list: line {}", e.line()))?;
    validate(&rules).map_err(crate::err::text)?;
    let text = serde_json::to_string(&rules).map_err(crate::err::text)?;
    Ok(Value::String(text))
}

pub(super) fn upstream(t: &str) -> std::result::Result<Value, String> {
    if t.is_empty() {
        return Ok(Value::String(String::new()));
    }
    let rest = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .ok_or("starts with https:// or http://")?;
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() || t.chars().any(char::is_whitespace) {
        return Err("a URL with a host and no spaces".into());
    }
    if host.contains('@') || t.contains(['?', '#']) {
        return Err("no user info, query or fragment".into());
    }
    if t.starts_with("http://") && !loopback(host) {
        return Err("plain http only to this machine; use https".into());
    }
    Ok(Value::String(t.trim_end_matches('/').to_owned()))
}

pub fn loopback(host: &str) -> bool {
    let local = |name: &str| {
        name == "localhost"
            || name
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    };
    if local(host) {
        return true;
    }
    let (name, port) = match host.strip_prefix('[') {
        Some(v6) => match v6.split_once(']') {
            Some((name, "")) => (name, None),
            Some((name, rest)) => (name, rest.strip_prefix(':').or(Some(""))),
            None => return false,
        },
        None => match host.rsplit_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        },
    };
    let numbered = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    port.is_none_or(numbered) && local(name)
}

pub(super) fn sensitive_files(t: &str) -> std::result::Result<Value, String> {
    let globs: Vec<String> = t
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    crate::redact::Sensitive::new(&globs)?;
    Ok(Value::Array(globs.into_iter().map(Value::String).collect()))
}

pub(super) fn retention(t: &str) -> std::result::Result<Value, String> {
    let n: u16 = t.parse().map_err(|_| "a whole number".to_string())?;
    if n <= RETENTION_MAX {
        Ok(Value::from(n))
    } else {
        Err(format!("between 0 and {RETENTION_MAX}"))
    }
}
