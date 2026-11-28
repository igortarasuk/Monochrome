use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use mono_core::redact::{Home, Named, Rule, Rules, Scope};

use crate::audit::{AuditStore, Entry, Kind, Source as AuditSource};
use crate::proxy::{Hub, LiveRules};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ran {
    pub parent: Option<i64>,
    pub session: Option<String>,
    pub repo: Option<String>,
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub const COMPOSER_SECRET: &str = "COMPOSER_SECRET_";

struct SessionRules {
    settings: Vec<Rule>,
    own: Vec<Rule>,
    values: Vec<Named>,
    sensitive: Vec<String>,
    structural: Vec<String>,
    home: Home,
    live: LiveRules,
}

impl SessionRules {
    fn recompile(&self, list: &[Rule]) -> Result<(), String> {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let compiled = Rules::compile(list, &self.values)
            .and_then(|r| r.with_sensitive_files(&self.sensitive))
            .map_err(mono_core::err::text)?
            .protecting(&self.structural)
            .with_home(&self.home)
            .remembering()
            .adopt(&live);
        *live = Arc::new(compiled);
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum AddRuleError {
    #[error("rule {0}: the id is used already")]
    IdUsed(String),
    #[error("{0}")]
    Other(String),
}

impl From<AddRuleError> for String {
    fn from(e: AddRuleError) -> Self {
        e.to_string()
    }
}

/// The rules and vault values of every session this run has started, merged: what masks the log.
#[derive(Default)]
struct LogRules {
    rules: Vec<Rule>,
    values: Vec<Named>,
}

pub struct Gatekeeper {
    archive: Option<Arc<AuditStore>>,
    proxy: Option<Arc<Hub>>,
    redaction: Mutex<HashMap<String, SessionRules>>,
    home: Home,
    plain: std::sync::OnceLock<Arc<Rules>>,
    log: Mutex<LogRules>,
    log_live: Arc<Mutex<Option<Arc<Rules>>>>,
}

pub const UNKNOWN_SESSION: &str = "unknown";

impl std::fmt::Debug for Gatekeeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gatekeeper")
            .field("archive", &self.archive.is_some())
            .finish_non_exhaustive()
    }
}

impl Gatekeeper {
    pub fn new(archive: Option<Arc<AuditStore>>) -> Self {
        Self {
            archive,
            proxy: None,
            redaction: Mutex::new(HashMap::new()),
            home: Home::default(),
            plain: std::sync::OnceLock::new(),
            log: Mutex::new(LogRules::default()),
            log_live: Arc::default(),
        }
    }

    /// The accessor the log writer reads: the rules that mask the log now, or `None` before any
    /// session has brought the engineer's rules and the vault's values (the built-in rules apply).
    /// It holds only the small cell the rules are published to, never this gatekeeper, and a
    /// call is one lock for one `Arc` clone: the rules are compiled when they change, not here.
    pub fn log_source(&self) -> impl Fn() -> Option<Arc<Rules>> + Send + Sync + 'static {
        let live = self.log_live.clone();
        move || live.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Adds rules (a rule of a known id replaces it) and values to what masks the log, then
    /// publishes the rebuilt set. Values only accumulate, so a rotated value stays masked.
    fn learn_for_logs(&self, rules: &[Rule], values: &[Named]) {
        let failed = {
            let mut known = self.log.lock().unwrap_or_else(PoisonError::into_inner);
            for rule in rules {
                match known.rules.iter_mut().find(|r| r.id == rule.id) {
                    Some(old) => *old = rule.clone(),
                    None => known.rules.push(rule.clone()),
                }
            }
            for (name, value) in values {
                if !known.values.iter().any(|(n, v)| n == name && v == value) {
                    known.values.push((name.clone(), value.clone()));
                }
            }
            let list = mono_core::redact::with_builtins(known.rules.clone());
            let compiled = Rules::compile(&list, &known.values);
            match compiled {
                Ok(compiled) => {
                    let old = self.log_source()();
                    let next = compiled.with_home(&self.home).remembering();
                    let next = match old {
                        Some(old) => next.adopt(&old),
                        None => next,
                    };
                    *self.log_live.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(Arc::new(next));
                    None
                }
                Err(e) => Some(e),
            }
        };
        if let Some(e) = failed {
            tracing::warn!("the log is masked with the previous rules: {e}");
        }
    }

    #[must_use]
    pub fn with_home(mut self, home: Home) -> Self {
        self.home = home;
        self.plain = std::sync::OnceLock::new();
        self
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    #[must_use]
    pub fn with_proxy(mut self, hub: Arc<Hub>) -> Self {
        self.proxy = Some(hub);
        self
    }

    pub fn proxy(&self) -> Option<&Arc<Hub>> {
        self.proxy.as_ref()
    }

    pub fn vault(&self) -> Option<Arc<crate::vault::Vault>> {
        self.open_vault().ok()
    }

    pub fn open_vault(&self) -> Result<Arc<crate::vault::Vault>, crate::vault::Shut> {
        self.proxy().ok_or(crate::vault::Shut::Closed)?.open_vault()
    }

    pub fn set_rules(
        &self,
        session: &str,
        rules: Vec<Rule>,
        values: Vec<Named>,
        sensitive: Vec<String>,
    ) -> Result<LiveRules, String> {
        let compiled = Rules::compile(&rules, &values)
            .and_then(|r| r.with_sensitive_files(&sensitive))
            .map_err(mono_core::err::text)?
            .with_home(&self.home)
            .remembering();
        let live: LiveRules = Arc::new(Mutex::new(Arc::new(compiled)));
        self.learn_for_logs(&rules, &values);
        let mut all = self
            .redaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        all.insert(
            session.to_owned(),
            SessionRules {
                settings: rules,
                own: Vec::new(),
                values,
                sensitive,
                structural: Vec::new(),
                home: self.home.clone(),
                live: live.clone(),
            },
        );
        Ok(live)
    }

    pub fn add_session_rule(&self, session: &str, rule: Rule) -> Result<(), AddRuleError> {
        if rule.scope != Scope::Session {
            return Err(AddRuleError::Other(format!(
                "rule {}: only session rules are added here",
                rule.id
            )));
        }
        mono_core::redact::check_one(&rule).map_err(|e| AddRuleError::Other(e.to_string()))?;
        let mut all = self
            .redaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let one = all
            .get_mut(session)
            .ok_or_else(|| AddRuleError::Other("the session has no registered rules".to_owned()))?;
        if one.own.iter().chain(&one.settings).any(|r| r.id == rule.id) {
            return Err(AddRuleError::IdUsed(rule.id));
        }
        let mut own = one.own.clone();
        own.insert(0, rule);
        let list: Vec<Rule> = own.iter().chain(&one.settings).cloned().collect();
        one.recompile(&list).map_err(AddRuleError::Other)?;
        one.own = own;
        Ok(())
    }

    pub fn keep_whole(&self, session: &str, values: &[String]) -> Result<(), String> {
        let mut all = self
            .redaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let one = all
            .get_mut(session)
            .ok_or_else(|| "the session has no registered rules".to_owned())?;
        let new: Vec<String> = values
            .iter()
            .filter(|v| !v.is_empty() && !one.structural.contains(v))
            .cloned()
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let old = one.structural.len();
        one.structural.extend(new);
        let list: Vec<Rule> = one.own.iter().chain(&one.settings).cloned().collect();
        one.recompile(&list)
            .inspect_err(|_| one.structural.truncate(old))
    }

    pub fn store_composer_secrets(
        &self,
        session: Option<&str>,
        values: &[String],
    ) -> Result<Vec<String>, String> {
        let vault = self
            .proxy
            .as_ref()
            .and_then(|h| h.vault())
            .ok_or("the vault is not open")?;
        let mut taken = vault.names().map_err(mono_core::err::text)?;
        let mut out = Vec::with_capacity(values.len());
        for value in values {
            let name = (1..=taken.len() + 1)
                .map(|n| format!("{COMPOSER_SECRET}{n}"))
                .find(|n| !taken.contains(n))
                .unwrap_or_default();
            vault
                .set(
                    &name,
                    value,
                    Vec::new(),
                    mono_core::domain::SecretApproval::AlwaysAsk,
                )
                .map_err(mono_core::err::text)?;
            if let Some(s) = session {
                let mut rule = Rule::new(
                    &format!("composer-{name}"),
                    mono_core::redact::Match::Literal(value.clone()),
                );
                rule.scope = Scope::Session;
                if let Err(e) = self.add_session_rule(s, rule) {
                    tracing::warn!("composer secret not masked in the session: {e}");
                }
            }
            self.learn_for_logs(
                &[],
                &[(name.clone(), zeroize::Zeroizing::new(value.clone()))],
            );
            taken.push(name.clone());
            out.push(name);
        }
        Ok(out)
    }

    pub(crate) fn values_of(&self, session: &str) -> (Vec<Named>, Vec<Named>) {
        let all = self
            .redaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(one) = all.get(session) else {
            return (Vec::new(), Vec::new());
        };
        let mut added = Vec::new();
        for r in &one.own {
            let name = r.id.strip_prefix("composer-");
            if let (Some(name), mono_core::redact::Match::Literal(v)) = (name, &r.matcher) {
                added.push((name.to_owned(), v.clone().into()));
            }
        }
        (one.values.clone(), added)
    }

    pub(crate) fn rules_now(&self, session: &str) -> Option<Arc<Rules>> {
        let all = self
            .redaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let one = all.get(session)?;
        Some(
            one.live
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        )
    }

    pub fn rules_for(&self, session: Option<&str>) -> Arc<Rules> {
        let all = self
            .redaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match session.and_then(|s| all.get(s)) {
            Some(one) => crate::proxy::current(&one.live),
            None => self.plain().clone(),
        }
    }

    pub fn unregister(&self, session: &str) {
        let mut rules = self
            .redaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        rules.remove(session);
    }

    fn plain(&self) -> &Arc<Rules> {
        self.plain.get_or_init(|| {
            let all = mono_core::redact::builtin_rules();
            let (rules, failed) = Rules::compile_or_none(&all);
            if let Some(e) = failed {
                tracing::error!("built-in rules do not compile: {e}");
            }
            Arc::new(rules.with_home(&self.home))
        })
    }

    fn append(&self, entry: Entry) -> Option<i64> {
        let archive = self.archive.as_ref()?;
        archive
            .append(entry)
            .map_err(|e| tracing::warn!("policy decision not archived: {e}"))
            .ok()
    }

    pub fn record_command(&self, ran: &Ran) -> Option<i64> {
        let outcome = ran
            .exit_code
            .map_or_else(|| "error".to_owned(), |c| format!("exit:{c}"));
        let subject = serde_json::to_string(&ran.argv).unwrap_or_default();
        let mut e =
            Entry::new(Kind::Command, "agent", &subject, &outcome).with_source(AuditSource::Gate);
        e.session = Some(
            ran.session
                .clone()
                .unwrap_or_else(|| UNKNOWN_SESSION.into()),
        );
        e.repo.clone_from(&ran.repo);
        e.cwd.clone_from(&ran.cwd);
        e.parent = ran.parent;
        e.payload = Some(format!("stdout:\n{}\nstderr:\n{}", ran.stdout, ran.stderr));
        self.append(e)
    }
}

#[cfg(test)]
mod tests;
