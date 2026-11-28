use std::collections::BTreeMap;
use std::fmt;

use globset::{Glob, GlobBuilder, GlobMatcher, GlobSet, GlobSetBuilder};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::builtin;
use super::encode;
use super::files::{self, Sensitive};
use super::gitleaks::{self, Catalogue};
use super::known::{Form, Known};
use super::memory::{self, Cache, Memory, Teach};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    #[default]
    Mask,
    Deny,
    Allow,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Mask => "mask",
            Action::Deny => "deny",
            Action::Allow => "allow",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Session,
    Project,
    #[default]
    All,
}

/// Where masked text goes, which decides how far the built-in rules reach.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    /// Traffic to a model: code in a request is not taken for a secret.
    Wire,
    /// Transcripts, logs, audit rows, notes and memory: every built-in rule, heuristics included,
    /// because a wrong mask there costs nothing.
    #[default]
    Archive,
    /// Text the product executes, compares or shows as the engineer's own words: only what is
    /// certainly a secret (vault values, the engineer's rules, credential formats), never the
    /// length and entropy heuristics that also match hashes, ids and names.
    Precise,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    Builtin,
    Vault,
    Literal(String),
    Plain(String),
    Secret(String),
    Pattern(String),
    Entropy {
        threshold: f64,
        min_len: usize,
        #[serde(default)]
        globs: Vec<String>,
    },
}

impl fmt::Debug for Match {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Match::Builtin => f.write_str("Builtin"),
            Match::Vault => f.write_str("Vault"),
            Match::Literal(l) => write!(f, "Literal({} chars)", l.chars().count()),
            Match::Plain(l) => write!(f, "Plain({} chars)", l.chars().count()),
            Match::Secret(name) => write!(f, "Secret({name:?})"),
            Match::Pattern(p) => write!(f, "Pattern({p:?})"),
            Match::Entropy {
                threshold, min_len, ..
            } => write!(f, "Entropy({threshold}, {min_len})"),
        }
    }
}

const fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    #[serde(rename = "match")]
    pub matcher: Match,
    #[serde(default)]
    pub action: Action,
    #[serde(default)]
    pub scope: Scope,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

impl Rule {
    pub fn new(id: &str, matcher: Match) -> Self {
        Self {
            id: id.to_owned(),
            matcher,
            action: Action::Mask,
            scope: Scope::All,
            enabled: true,
            tool: None,
            path: None,
            project: None,
        }
    }

    pub fn is_builtin(&self) -> bool {
        builtin::is_id(&self.id)
    }

    pub(crate) fn teaches(&self) -> Option<Teach> {
        match &self.matcher {
            Match::Builtin if builtin::is_allow(&self.id) => None,
            Match::Builtin if builtin::is_strong(&self.id) => Some(Teach::Strong),
            Match::Builtin | Match::Entropy { .. } => Some(Teach::Guess),
            Match::Plain(_) => None,
            Match::Vault | Match::Secret(_) | Match::Literal(_) | Match::Pattern(_) => {
                Some(Teach::Strong)
            }
        }
    }

    pub fn is_gateway(&self) -> bool {
        let session = self.scope == Scope::Session;
        self.action != Action::Allow
            && match self.matcher {
                Match::Vault | Match::Secret(_) => true,
                Match::Literal(_) => session,
                _ => false,
            }
    }
}

pub fn builtin_rules() -> Vec<Rule> {
    builtin::all_ids()
        .iter()
        .map(|id| {
            let m = if id == "vault" {
                Match::Vault
            } else {
                Match::Builtin
            };
            let mut r = Rule::new(id, m);
            r.enabled = !builtin::OFF.contains(&id.as_str());
            if builtin::is_allow(id) {
                r.action = Action::Allow;
            }
            r
        })
        .collect()
}

pub fn with_builtins(mut rules: Vec<Rule>) -> Vec<Rule> {
    let family = Catalogue::get();
    rules.retain(|r| {
        !(r.id.starts_with(gitleaks::PREFIX)
            && r.matcher == Match::Builtin
            && family.index(&r.id).is_none())
    });
    let all = builtin_rules();
    let mut have: std::collections::HashSet<String> = rules.iter().map(|r| r.id.clone()).collect();
    let mut next: Vec<Option<String>> = vec![None; all.len()];
    let mut seen: Option<String> = None;
    for (k, b) in all.iter().enumerate().rev() {
        next[k].clone_from(&seen);
        if have.contains(&b.id) {
            seen = Some(b.id.clone());
        }
    }
    for (k, b) in all.iter().enumerate() {
        if have.contains(&b.id) {
            continue;
        }
        let at = next[k]
            .as_ref()
            .and_then(|n| rules.iter().position(|r| r.id == *n))
            .unwrap_or(rules.len());
        rules.insert(at, b.clone());
        have.insert(b.id.clone());
    }
    rules
}

pub const HOME_RULE: &str = "home";
pub const TILDE: &str = "~";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Home(Option<String>);

impl Home {
    pub fn new(path: &str) -> Self {
        let path = path.trim_end_matches('/');
        let usable = path.starts_with('/') && path.len() > 1;
        Self(usable.then(|| path.to_owned()))
    }

    pub fn path(&self) -> Option<&str> {
        self.0.as_deref()
    }

    pub fn find(&self, text: &str) -> Vec<(usize, usize)> {
        let Some(home) = self.0.as_deref() else {
            return Vec::new();
        };
        text.match_indices(home)
            .map(|(s, m)| (s, s + m.len()))
            .filter(|&(s, e)| home_edge(text, s, e))
            .collect()
    }

    pub fn mask(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for (s, e) in self.find(text) {
            out.push_str(&text[at..s]);
            out.push_str(TILDE);
            at = e;
        }
        out.push_str(&text[at..]);
        out
    }
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

fn home_edge(text: &str, s: usize, e: usize) -> bool {
    let before = text[..s].chars().next_back();
    if before.is_some_and(|c| name_char(c) || c == '.') {
        return false;
    }
    let mut after = text[e..].chars();
    match after.next() {
        Some('.') => !after.next().is_some_and(|c| name_char(c) || c == '.'),
        Some(c) => !name_char(c),
        None => true,
    }
}

pub const PATTERN_MAX: usize = 1024;
const REGEX_SIZE: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("rule {id}: {reason}")]
pub struct RuleError {
    pub id: String,
    pub reason: String,
}

fn bad(id: &str, reason: impl Into<String>) -> RuleError {
    RuleError {
        id: id.to_owned(),
        reason: reason.into(),
    }
}

fn pattern(id: &str, text: &str) -> Result<Regex, RuleError> {
    if text.len() > PATTERN_MAX {
        return Err(bad(id, format!("pattern above {PATTERN_MAX} bytes")));
    }
    RegexBuilder::new(text)
        .size_limit(REGEX_SIZE)
        .dfa_size_limit(REGEX_SIZE)
        .build()
        .map_err(|_| bad(id, "pattern does not compile within the size limit"))
}

fn glob(id: &str, text: &str) -> Result<GlobMatcher, RuleError> {
    Ok(glob_of(id, text)?.compile_matcher())
}

fn glob_of(id: &str, text: &str) -> Result<Glob, RuleError> {
    GlobBuilder::new(text)
        .literal_separator(true)
        .build()
        .map_err(|_| bad(id, format!("bad glob `{text}`")))
}

pub fn validate(rules: &[Rule]) -> Result<(), RuleError> {
    if let Some((_, first)) = faults(rules).into_iter().next() {
        return Err(first);
    }
    let ids: std::collections::HashSet<&str> = rules.iter().map(|r| r.id.as_str()).collect();
    if let Some(gone) = builtin::IDS.iter().find(|id| !ids.contains(**id)) {
        return Err(bad(gone, "a built-in rule can be disabled, not deleted"));
    }
    Ok(())
}

pub(crate) fn faults(rules: &[Rule]) -> Vec<(usize, RuleError)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (ix, r) in rules.iter().enumerate() {
        let fault = if r.id.trim().is_empty() {
            Err(bad("", "an id is empty"))
        } else if !seen.insert(r.id.as_str()) {
            Err(bad(&r.id, "the id is used twice"))
        } else if r.scope == Scope::Session {
            Err(bad(&r.id, "session rules are not stored in settings"))
        } else if matches!(r.matcher, Match::Literal(_) | Match::Plain(_)) {
            Err(bad(
                &r.id,
                "a literal is a secret: keep it in the vault, match it by name",
            ))
        } else {
            check_one(r)
        };
        out.extend(fault.err().map(|f| (ix, f)));
    }
    out
}

pub(crate) fn shrinks(stored: &[Rule], next: &[Rule]) -> Result<(), RuleError> {
    let Err(refused) = validate(next) else {
        return Ok(());
    };
    let ids: std::collections::HashSet<&str> = next.iter().map(|r| r.id.as_str()).collect();
    if let Some(gone) = builtin::IDS.iter().find(|id| !ids.contains(**id)) {
        return Err(bad(gone, "a built-in rule can be disabled, not deleted"));
    }
    let mut old: Vec<RuleError> = faults(stored).into_iter().map(|(_, f)| f).collect();
    let new: Vec<RuleError> = faults(next).into_iter().map(|(_, f)| f).collect();
    if old.is_empty() || new.is_empty() {
        return Err(refused);
    }
    for f in &new {
        let Some(at) = old.iter().position(|o| o == f) else {
            return Err(f.clone());
        };
        old.swap_remove(at);
    }
    if old.is_empty() {
        let why = format!("{}; fix or remove a marked rule first", new[0].reason);
        return Err(bad(&new[0].id, why));
    }
    Ok(())
}

pub fn check_one(r: &Rule) -> Result<(), RuleError> {
    let fixed = match r.id.as_str() {
        "vault" => Some(Match::Vault),
        id if builtin::is_id(id) => Some(Match::Builtin),
        _ => None,
    };
    if r.action == Action::Allow && matches!(r.matcher, Match::Vault | Match::Secret(_)) {
        return Err(bad(&r.id, "a vault value is never an allow"));
    }
    match (&fixed, &r.matcher) {
        (Some(want), got) if want != got => {
            return Err(bad(&r.id, "a built-in rule keeps its own match"));
        }
        (None, Match::Builtin | Match::Vault) => {
            return Err(bad(&r.id, "only built-in ids use that match"));
        }
        _ => {}
    }
    match &r.matcher {
        Match::Literal(l) | Match::Plain(l) if l.is_empty() => {
            return Err(bad(&r.id, "the literal is empty"));
        }
        Match::Secret(n) if n.trim().is_empty() => {
            return Err(bad(&r.id, "the secret name is empty"));
        }
        Match::Pattern(p) => {
            pattern(&r.id, p)?;
        }
        Match::Entropy {
            threshold,
            min_len,
            globs,
        } => {
            if !(0.5..=8.0).contains(threshold) || *min_len < 8 {
                return Err(bad(&r.id, "entropy needs 0.5 to 8 bits and 8 chars"));
            }
            for g in globs {
                glob(&r.id, g)?;
            }
        }
        _ => {}
    }
    if let Some(p) = &r.path {
        glob(&r.id, p)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Ctx<'a> {
    pub surface: Surface,
    pub tool: Option<&'a str>,
    pub path: Option<&'a str>,
    pub project: Option<&'a str>,
}

impl Ctx<'_> {
    pub fn archive() -> Self {
        Self::default()
    }

    pub fn wire() -> Self {
        Self {
            surface: Surface::Wire,
            ..Self::default()
        }
    }

    pub fn precise() -> Self {
        Self {
            surface: Surface::Precise,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub rule: String,
    pub action: Action,
    pub start: usize,
    pub len: usize,
    pub class: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub text: String,
    pub hits: Vec<Hit>,
    pub denied: Option<String>,
}

impl Outcome {
    pub fn changed(&self) -> bool {
        self.hits.iter().any(|h| h.class > 0)
    }
}

pub fn class(len: usize) -> usize {
    [8, 16, 32].into_iter().find(|c| len <= *c).unwrap_or(64)
}

enum Finder {
    Builtin,
    Gitleaks(Option<usize>),
    Vault,
    Literal(Zeroizing<String>),
    Known(Known),
    Pattern(Regex),
    Entropy {
        threshold: f64,
        min_len: usize,
        globs: Option<GlobSet>,
    },
}

struct Compiled {
    rule: Rule,
    finder: Finder,
    path: Option<GlobMatcher>,
}

pub type Named = (String, Zeroizing<String>);

pub struct Rules {
    list: Vec<Compiled>,
    vault: Known,
    sensitive: Sensitive,
    memory: Option<std::sync::Mutex<Memory>>,
    cache: Option<std::sync::Mutex<Cache>>,
    structural: Known,
    home: Home,
}

const HOME: usize = usize::MAX - 2;
const MEMORY: usize = usize::MAX;
const MEMORY_VAULT: usize = usize::MAX - 1;
pub const MEMORY_RULE: &str = "memory";
pub const KNOWN_RULE: &str = "known-value";

fn locked<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl fmt::Debug for Rules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Rules({} rules, {} vault forms)",
            self.list.len(),
            self.vault.len()
        )
    }
}

impl Rules {
    pub fn compile_or_none(rules: &[Rule]) -> (Self, Option<RuleError>) {
        match Self::compile(rules, &[]) {
            Ok(r) => (r, None),
            Err(e) => (
                Self {
                    list: Vec::new(),
                    vault: Known::default(),
                    sensitive: Sensitive::default(),
                    memory: None,
                    cache: None,
                    structural: Known::default(),
                    home: Home::default(),
                },
                Some(e),
            ),
        }
    }

    pub fn compile(rules: &[Rule], values: &[Named]) -> Result<Self, RuleError> {
        let mut out = Vec::with_capacity(rules.len());
        for r in rules {
            check_one(r)?;
            let finder = match &r.matcher {
                Match::Builtin if r.id.starts_with(gitleaks::PREFIX) => {
                    Finder::Gitleaks(Catalogue::get().index(&r.id))
                }
                Match::Builtin => Finder::Builtin,
                Match::Vault => Finder::Vault,
                Match::Literal(l) if r.scope == Scope::Session && l.len() >= encode::VAULT_MIN => {
                    Finder::Known(Known::new([l.as_str()]))
                }
                Match::Plain(l) => Finder::Known(Known::exact([l.as_str()])),
                Match::Literal(l) => Finder::Literal(Zeroizing::new(l.clone())),
                Match::Secret(name) => Finder::Known(Known::new(
                    values
                        .iter()
                        .filter(|(n, _)| n == name)
                        .take(1)
                        .map(|(_, v)| v.as_str()),
                )),
                Match::Pattern(p) => Finder::Pattern(pattern(&r.id, p)?),
                Match::Entropy {
                    threshold,
                    min_len,
                    globs,
                } => {
                    let set = if globs.is_empty() {
                        None
                    } else {
                        let mut b = GlobSetBuilder::new();
                        for g in globs {
                            b.add(glob_of(&r.id, g)?);
                        }
                        Some(b.build().map_err(|_| bad(&r.id, "bad globs"))?)
                    };
                    Finder::Entropy {
                        threshold: *threshold,
                        min_len: *min_len,
                        globs: set,
                    }
                }
            };
            let path = r.path.as_deref().map(|p| glob(&r.id, p)).transpose()?;
            out.push(Compiled {
                rule: r.clone(),
                finder,
                path,
            });
        }
        Ok(Self {
            list: out,
            vault: Known::new(values.iter().map(|(_, v)| v.as_str())),
            sensitive: Sensitive::default(),
            memory: None,
            cache: None,
            structural: Known::default(),
            home: Home::default(),
        })
    }

    #[must_use]
    pub fn remembering(mut self) -> Self {
        self.memory = Some(std::sync::Mutex::new(Memory::default()));
        self.cache = Some(std::sync::Mutex::new(Cache::default()));
        self
    }

    #[must_use]
    pub fn protecting(mut self, values: &[String]) -> Self {
        let long = values.iter().filter(|v| v.len() >= memory::MEMORY_MIN);
        self.structural = Known::exact(long.map(String::as_str));
        self
    }

    #[must_use]
    pub fn with_home(mut self, home: &Home) -> Self {
        self.home = home.clone();
        self
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    #[must_use]
    pub fn adopt(self, old: &Rules) -> Self {
        if let (Some(mine), Some(theirs)) = (&self.memory, &old.memory) {
            let theirs = locked(theirs);
            locked(mine).absorb(&theirs);
        }
        self
    }

    pub fn memory_generation(&self) -> u64 {
        self.memory.as_ref().map_or(0, |m| locked(m).generation)
    }

    #[cfg(test)]
    pub(crate) fn cached(&self) -> usize {
        self.cache.as_ref().map_or(0, |c| locked(c).len())
    }

    pub fn remembered(&self) -> usize {
        self.memory.as_ref().map_or(0, |m| locked(m).len())
    }

    pub fn with_sensitive_files(mut self, globs: &[String]) -> Result<Self, RuleError> {
        self.sensitive = Sensitive::new(globs).map_err(|why| bad("file-values", why))?;
        Ok(self)
    }

    pub fn sensitive_read(&self, path: Option<&str>, command: Option<&str>) -> Option<String> {
        self.sensitive.read_by(path, command)
    }

    pub fn builtin_with_home(home: &Home) -> Result<Rules, RuleError> {
        Ok(Rules::compile(&builtin_rules(), &[])?.with_home(home))
    }

    pub fn builtin() -> &'static Rules {
        static ONE: std::sync::OnceLock<Rules> = std::sync::OnceLock::new();
        ONE.get_or_init(|| {
            Rules::compile(&builtin_rules(), &[]).unwrap_or(Rules {
                list: Vec::new(),
                vault: Known::default(),
                sensitive: Sensitive::default(),
                memory: None,
                cache: None,
                structural: Known::default(),
                home: Home::default(),
            })
        })
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    fn applies(c: &Compiled, ctx: &Ctx<'_>) -> bool {
        let r = &c.rule;
        r.enabled
            && r.tool.as_deref().is_none_or(|t| ctx.tool == Some(t))
            && r.project.as_deref().is_none_or(|p| ctx.project == Some(p))
            && c.path
                .as_ref()
                .is_none_or(|g| ctx.path.is_some_and(|p| g.is_match(p)))
    }

    fn spans(
        &self,
        c: &Compiled,
        text: &str,
        ctx: &Ctx<'_>,
        active: &mut Option<Vec<bool>>,
    ) -> Vec<(usize, usize, Option<Form>)> {
        let plain = |v: Vec<(usize, usize)>| v.into_iter().map(|(s, e)| (s, e, None)).collect();
        let known = |k: &Known| {
            k.find(text)
                .into_iter()
                .map(|(s, e, f)| (s, e, Some(f)))
                .collect()
        };
        match &c.finder {
            Finder::Builtin if c.rule.id == "file-values" => {
                if ctx.path.is_some_and(|p| self.sensitive.matches(p)) {
                    plain(files::values(text))
                } else {
                    Vec::new()
                }
            }
            Finder::Builtin => plain(builtin::find(&c.rule.id, text, ctx.surface)),
            Finder::Gitleaks(None) => Vec::new(),
            Finder::Gitleaks(Some(ix)) => {
                let family = Catalogue::get();
                let on = active.get_or_insert_with(|| family.active(text));
                if on.get(*ix).copied().unwrap_or(false) {
                    plain(family.find(*ix, text, ctx.path, ctx.surface))
                } else {
                    Vec::new()
                }
            }
            Finder::Vault => known(&self.vault),
            Finder::Literal(l) => plain(literal(text, l)),
            Finder::Known(k) => known(k),
            Finder::Pattern(re) => re
                .find_iter(text)
                .filter(|m| !m.is_empty())
                .map(|m| (m.start(), m.end(), None))
                .collect(),
            Finder::Entropy {
                threshold,
                min_len,
                globs,
            } => {
                if ctx.surface == Surface::Precise {
                    return Vec::new();
                }
                let inside = globs
                    .as_ref()
                    .is_none_or(|g| ctx.path.is_some_and(|p| g.is_match(p)));
                if !inside {
                    return Vec::new();
                }
                builtin::words(text, *min_len)
                    .into_iter()
                    .filter(|(s, e)| builtin::entropy(&text[*s..*e]) >= *threshold)
                    .map(|(s, e)| (s, e, None))
                    .collect()
            }
        }
    }

    pub fn find(&self, text: &str, ctx: &Ctx<'_>) -> Found {
        let cache = self
            .cache
            .as_ref()
            .filter(|_| text.len() >= memory::CACHE_MIN);
        let key = cache.map(|_| memory::key(text, ctx));
        if let (Some(c), Some(k)) = (cache, &key)
            && let Some(f) = locked(c).get(k, self.memory_generation())
        {
            return f;
        }
        let found = self.find_fresh(text, ctx);
        if let (Some(c), Some(k)) = (cache, key) {
            locked(c).put(k, self.memory_generation(), &found);
        }
        found
    }

    fn find_fresh(&self, text: &str, ctx: &Ctx<'_>) -> Found {
        let mut claims: BTreeMap<usize, Claim> = BTreeMap::new();
        let mut denied: Option<usize> = None;
        let mut active = None;
        let keep: Vec<(usize, usize)> = self
            .structural
            .find(text)
            .into_iter()
            .map(|(s, e, _)| (s, e))
            .filter(|(s, e)| bounded(text, *s, *e))
            .collect();
        let mut taught: Vec<(usize, usize, Teach)> = Vec::new();
        for gateway in [true, false] {
            for (i, c) in self.list.iter().enumerate() {
                if c.rule.is_gateway() != gateway || !Self::applies(c, ctx) {
                    continue;
                }
                let action = c.rule.action;
                let teaches = c.rule.teaches().filter(|_| action != Action::Allow);
                let teaches = teaches.map(|t| if gateway { Teach::Vault } else { t });
                for (s, e, form) in self.spans(c, text, ctx, &mut active) {
                    for (s, e) in guarded(&keep, s, e, form, gateway) {
                        if e <= s || !self.claim(&mut claims, i, s, e, form) {
                            continue;
                        }
                        if let Some(t) = teaches {
                            taught.push((s, e, t));
                        }
                        if action == Action::Deny {
                            denied = Some(denied.map_or(i, |d| d.min(i)));
                        }
                    }
                }
            }
            if let (true, Some(m)) = (gateway, &self.memory) {
                for (s, e, form) in locked(m).find(text, true) {
                    for (s, e) in guarded(&keep, s, e, Some(form), true) {
                        self.claim(&mut claims, MEMORY_VAULT, s, e, Some(form));
                    }
                }
            }
        }
        for (s, e) in self.home.find(text) {
            if !keep.iter().any(|(ks, ke)| *ks < e && s < *ke) {
                self.claim(&mut claims, HOME, s, e, None);
            }
        }
        if let Some(m) = &self.memory {
            let mut m = locked(m);
            for (s, e, teach) in taught {
                if !keep.iter().any(|(ks, ke)| *ks < e && s < *ke) {
                    m.learn(&text[s..e], teach);
                }
            }
            for (s, e, form) in m.find(text, false) {
                for (s, e) in guarded(&keep, s, e, Some(form), false) {
                    self.claim(&mut claims, MEMORY, s, e, Some(form));
                }
            }
        }
        let spans = claims
            .into_iter()
            .filter(|(_, c)| {
                c.deny.is_some()
                    || !self.list.get(c.owner).is_some_and(|r| {
                        r.rule.action == Action::Allow && builtin::is_allow(&r.rule.id)
                    })
            })
            .map(|(start, c)| {
                if c.owner == HOME {
                    return Span {
                        rule: HOME_RULE.to_owned(),
                        action: Action::Mask,
                        start,
                        end: c.end,
                        class: TILDE.len(),
                        with: Some(TILDE),
                    };
                }
                let named = c.deny.unwrap_or(c.owner);
                let (id, action) = if named >= MEMORY_VAULT {
                    (MEMORY_RULE, Action::Mask)
                } else {
                    let r = &self.list[named].rule;
                    (r.id.as_str(), r.action)
                };
                let n = if action == Action::Allow {
                    0
                } else {
                    class(c.end - start)
                };
                let rule = match c.form.and_then(Form::name) {
                    Some(f) if action == Action::Mask => format!("{KNOWN_RULE}:{f}"),
                    _ => id.to_owned(),
                };
                Span {
                    rule,
                    action,
                    start,
                    end: c.end,
                    class: n,
                    with: None,
                }
            })
            .collect();
        Found {
            spans,
            denied: denied.map(|i| self.list[i].rule.id.clone()),
        }
    }

    pub fn apply(&self, text: &str, ctx: &Ctx<'_>) -> Outcome {
        let found = self.find(text, ctx);
        let mut out = String::with_capacity(text.len());
        let mut hits = Vec::with_capacity(found.spans.len());
        let mut at = 0;
        for s in found.spans {
            out.push_str(&text[at..s.start]);
            let start = out.len();
            out.push_str(&s.output(&text[s.start..s.end]));
            hits.push(Hit {
                rule: s.rule,
                action: s.action,
                start,
                len: out.len() - start,
                class: s.class,
            });
            at = s.end;
        }
        out.push_str(&text[at..]);
        Outcome {
            text: out,
            hits,
            denied: found.denied,
        }
    }

    fn action_of(&self, i: usize) -> Action {
        self.list.get(i).map_or(Action::Mask, |c| c.rule.action)
    }

    fn claim(
        &self,
        claims: &mut BTreeMap<usize, Claim>,
        i: usize,
        s: usize,
        e: usize,
        form: Option<Form>,
    ) -> bool {
        let mut over: Vec<usize> = claims
            .range(..e)
            .rev()
            .take_while(|(_, c)| c.end > s)
            .map(|(k, _)| *k)
            .collect();
        let allow = |idx: usize| self.action_of(idx) == Action::Allow;
        let strong = i == HOME
            || self
                .list
                .get(i)
                .is_some_and(|c| c.rule.teaches() == Some(Teach::Strong));
        if strong {
            let soft = |idx: usize| {
                allow(idx)
                    && self
                        .list
                        .get(idx)
                        .is_some_and(|c| builtin::is_allow(&c.rule.id))
            };
            over.retain(|k| {
                let keep = !soft(claims[k].owner);
                if !keep {
                    claims.remove(k);
                }
                keep
            });
        }
        if over.iter().any(|k| allow(claims[k].owner)) || (allow(i) && !over.is_empty()) {
            return false;
        }
        let mut joined = Claim {
            end: e,
            owner: i,
            deny: (self.action_of(i) == Action::Deny).then_some(i),
            form,
        };
        let mut start = s;
        for k in over {
            if let Some(c) = claims.remove(&k) {
                start = start.min(k);
                joined.end = joined.end.max(c.end);
                let rank = |c: &Claim| {
                    let form = c.form.is_some_and(|f| f != Form::Exact);
                    (c.owner == HOME, c.owner, form)
                };
                if rank(&c) < rank(&joined) {
                    (joined.owner, joined.form) = (c.owner, c.form);
                }
                joined.deny = match (joined.deny, c.deny) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
        }
        claims.insert(start, joined);
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub rule: String,
    pub action: Action,
    pub start: usize,
    pub end: usize,
    pub class: usize,
    pub with: Option<&'static str>,
}

impl Span {
    pub fn output<'a>(&self, original: &'a str) -> std::borrow::Cow<'a, str> {
        match (self.with, self.class) {
            (Some(w), _) => w.into(),
            (None, 0) => original.into(),
            (None, n) => "*".repeat(n).into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub spans: Vec<Span>,
    pub denied: Option<String>,
}

#[derive(Clone, Copy)]
struct Claim {
    end: usize,
    owner: usize,
    deny: Option<usize>,
    form: Option<Form>,
}

fn bounded(text: &str, s: usize, e: usize) -> bool {
    let before = text[..s].chars().next_back();
    let after = text[e..].chars().next();
    !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
}

fn guarded(
    keep: &[(usize, usize)],
    s: usize,
    e: usize,
    form: Option<Form>,
    gateway: bool,
) -> Vec<(usize, usize)> {
    if gateway {
        let exact = form.is_none_or(|f| f == Form::Exact);
        let inside = keep.iter().any(|(ks, ke)| *ks <= s && e <= *ke);
        return if exact || !inside {
            vec![(s, e)]
        } else {
            Vec::new()
        };
    }
    let mut out = Vec::new();
    let mut at = s;
    for &(ks, ke) in keep {
        if ke <= at || ks >= e {
            continue;
        }
        if ks > at {
            out.push((at, ks));
        }
        at = at.max(ke);
    }
    if at < e {
        out.push((at, e));
    }
    out
}

fn literal(text: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    text.match_indices(needle)
        .map(|(i, m)| (i, i + m.len()))
        .collect()
}

#[cfg(test)]
mod tests;
