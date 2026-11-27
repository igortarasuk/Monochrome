use std::path::PathBuf;

use serde_json::Value;

use super::{Key, Result, Scope, Setting, Settings};
use crate::domain::RepoId;

pub(super) const PROFILES: Key<Vec<String>> = Key::new(Setting::AgentProfiles, Vec::new);
pub(super) const MODEL: Key<String> = Key::new(Setting::AgentModel, String::new);
pub(super) const MODE: Key<String> = Key::new(Setting::AgentMode, String::new);
pub(super) const EFFORT: Key<String> = Key::new(Setting::AgentEffort, String::new);
pub(super) const BYPASS: Key<bool> = Key::new(Setting::AgentBypass, || false);
pub(super) const PROFILE: Key<String> = Key::new(Setting::AgentProfile, String::new);
pub(super) const CHECKOUT: Key<String> = Key::new(Setting::AgentCheckout, || WORKTREE.into());

pub(super) const MODES: [&str; 6] = [
    "acceptEdits",
    "auto",
    "bypassPermissions",
    "manual",
    "dontAsk",
    "plan",
];

const WORKTREE: &str = "worktree";
const CURRENT: &str = "current";
pub(super) const CHECKOUTS: [&str; 2] = [WORKTREE, CURRENT];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Checkout {
    #[default]
    Worktree,
    Current,
}

impl Checkout {
    pub fn word(self) -> &'static str {
        match self {
            Checkout::Worktree => WORKTREE,
            Checkout::Current => CURRENT,
        }
    }
}

const NAME_MAX: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitIdentity {
    pub name: String,
    pub email: String,
}

impl GitIdentity {
    pub fn parse(text: &str) -> std::result::Result<Self, String> {
        let bad = || format!("git identity {text:?}: write it as Name <email>");
        let (name, rest) = text.trim().split_once('<').ok_or_else(bad)?;
        let email = rest.strip_suffix('>').ok_or_else(bad)?.trim();
        let name = name.trim();
        let clean = |s: &str| !s.chars().any(|c| c.is_control() || matches!(c, '<' | '>'));
        if name.is_empty() || !clean(name) {
            return Err(bad());
        }
        let parts = email.split_once('@');
        if !parts.is_some_and(|(u, d)| !u.is_empty() && !d.is_empty())
            || !clean(email)
            || email.contains(char::is_whitespace)
        {
            return Err(format!("git identity {text:?}: {email:?} is not an email"));
        }
        Ok(Self {
            name: name.to_owned(),
            email: email.to_owned(),
        })
    }

    pub fn text(&self) -> String {
        format!("{} <{}>", self.name, self.email)
    }

    pub fn env(&self) -> [(&'static str, &str); 4] {
        [
            ("GIT_AUTHOR_NAME", self.name.as_str()),
            ("GIT_AUTHOR_EMAIL", self.email.as_str()),
            ("GIT_COMMITTER_NAME", self.name.as_str()),
            ("GIT_COMMITTER_EMAIL", self.email.as_str()),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileLine {
    pub name: String,
    pub config_dir: PathBuf,
    pub git: Option<GitIdentity>,
}

impl ProfileLine {
    pub fn text(&self) -> String {
        let base = format!("{} = {}", self.name, self.config_dir.display());
        match &self.git {
            Some(g) => format!("{base} | {}", g.text()),
            None => base,
        }
    }
}

pub fn parse_profile(line: &str) -> std::result::Result<ProfileLine, String> {
    let (name, dir) = match line.split_once('=') {
        Some((n, d)) => (n.trim(), Some(d.trim())),
        None => (line.trim(), None),
    };
    if name.is_empty() || name.chars().count() > NAME_MAX {
        return Err(format!("a profile name has 1 to {NAME_MAX} characters"));
    }
    if name.chars().any(char::is_control) {
        return Err("a profile name has no control characters".into());
    }
    let (dir, git) = match dir.and_then(|d| d.split_once('|')) {
        Some((d, g)) => (Some(d.trim()), Some(GitIdentity::parse(g)?)),
        None => (dir, None),
    };
    let Some(config_dir) = dir.filter(|d| !d.is_empty()).map(PathBuf::from) else {
        return Err(format!("profile {name} needs a folder"));
    };
    Ok(ProfileLine {
        name: name.to_owned(),
        config_dir,
        git,
    })
}

pub(super) fn profiles(t: &str) -> std::result::Result<Value, String> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for line in t.lines().filter(|l| !l.trim().is_empty()) {
        let p = parse_profile(line)?;
        let key = p.name.to_lowercase();
        if seen.contains(&key) {
            return Err(format!("profile {} is named twice", p.name));
        }
        seen.push(key);
        out.push(Value::String(p.text()));
    }
    Ok(Value::Array(out))
}

pub(super) fn mode(t: &str) -> std::result::Result<Value, String> {
    if t.is_empty() || MODES.contains(&t) {
        Ok(Value::String(t.into()))
    } else {
        Err(format!("one of: {}", MODES.join(", ")))
    }
}

pub(super) fn model(t: &str) -> std::result::Result<Value, String> {
    if t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Err("a model name has no spaces".into())
    } else {
        Ok(Value::String(t.into()))
    }
}

pub(super) fn profile_name(t: &str) -> std::result::Result<Value, String> {
    if t.is_empty() {
        return Ok(Value::String(String::new()));
    }
    if t.contains('=') {
        return Err("a profile name, not a definition".into());
    }
    let n = t.trim();
    if n.chars().count() > NAME_MAX || n.chars().any(char::is_control) {
        return Err(format!("a profile name has 1 to {NAME_MAX} characters"));
    }
    Ok(Value::String(n.to_owned()))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub model: Option<String>,
    pub profile: Option<String>,
    pub mode: Option<String>,
    pub effort: Option<String>,
    pub bypass: bool,
    pub unset: Vec<Setting>,
}

impl Chosen {
    pub fn is_unset(&self, knob: Setting) -> bool {
        self.unset.contains(&knob)
    }
}

pub struct AgentSettings;

impl AgentSettings {
    pub fn profiles(s: &Settings) -> Result<Vec<ProfileLine>> {
        let lines = s.get(&Scope::Global, &PROFILES)?;
        lines
            .iter()
            .map(|l| parse_profile(l).map_err(super::Error::Invalid))
            .collect()
    }

    pub fn default_profile(s: &Settings) -> Result<String> {
        s.get(&Scope::Global, &PROFILE)
    }

    pub fn set_profiles(s: &Settings, lines: &[ProfileLine]) -> Result<()> {
        let text: Vec<String> = lines.iter().map(ProfileLine::text).collect();
        s.set(&Scope::Global, &PROFILES, &text)
    }

    pub fn chosen(s: &Settings, repo: RepoId) -> Result<Chosen> {
        let scope = Scope::Repo(repo);
        let some = |t: String| (!t.is_empty()).then_some(t);
        let mut unset = Vec::new();
        let mut knob = |key: &Key<String>| -> Result<Option<String>> {
            let own = s.get_own(&scope, key)?;
            if own.as_deref() == Some("") {
                unset.push(key.setting);
            }
            Ok(own.and_then(some))
        };
        let (model, mode, effort) = (knob(&MODEL)?, knob(&MODE)?, knob(&EFFORT)?);
        Ok(Chosen {
            model,
            profile: some(s.get(&scope, &PROFILE)?),
            mode,
            effort,
            bypass: s.get(&scope, &BYPASS)?,
            unset,
        })
    }

    fn choose_word(
        s: &Settings,
        repo: RepoId,
        key: &Key<String>,
        word: Option<&str>,
    ) -> Result<()> {
        match word {
            Some(w) => s.set(&Scope::Repo(repo), key, &w.to_owned()),
            None => s.reset(&Scope::Repo(repo), key).map(drop),
        }
    }

    pub fn choose_model(s: &Settings, repo: RepoId, model: Option<&str>) -> Result<()> {
        Self::choose_word(s, repo, &MODEL, model)
    }

    pub fn choose_mode(s: &Settings, repo: RepoId, mode: Option<&str>) -> Result<()> {
        Self::choose_word(s, repo, &MODE, mode)
    }

    pub fn choose_effort(s: &Settings, repo: RepoId, effort: Option<&str>) -> Result<()> {
        Self::choose_word(s, repo, &EFFORT, effort)
    }

    pub fn bypass(s: &Settings, repo: RepoId) -> Result<bool> {
        s.get(&Scope::Repo(repo), &BYPASS)
    }

    pub fn allow_bypass(s: &Settings, repo: RepoId, allow: bool) -> Result<()> {
        s.set(&Scope::Repo(repo), &BYPASS, &allow)
    }

    pub fn checkout(s: &Settings, repo: RepoId) -> Result<Checkout> {
        let word = s.get(&Scope::Repo(repo), &CHECKOUT)?;
        Ok(if word == CURRENT {
            Checkout::Current
        } else {
            Checkout::Worktree
        })
    }

    pub fn choose_checkout(s: &Settings, repo: RepoId, c: Checkout) -> Result<()> {
        s.set(&Scope::Repo(repo), &CHECKOUT, &c.word().to_owned())
    }

    pub fn choose_profile(s: &Settings, repo: RepoId, profile: Option<&str>) -> Result<()> {
        match profile.filter(|p| !p.trim().is_empty()) {
            Some(p) => s.set(&Scope::Repo(repo), &PROFILE, &p.to_owned()),
            None => s.reset(&Scope::Repo(repo), &PROFILE).map(drop),
        }
    }
}
