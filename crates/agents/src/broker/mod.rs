mod approval;
pub(crate) mod child;
mod file;
pub(crate) mod gate;
pub(crate) mod http;
pub mod proof;
pub(crate) mod scrub;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use mono_core::domain::{
    RepoId, Secret, SecretAction, SecretApproval, SecretAudit, SecretDelivery, SessionId,
};
use mono_core::redact::redact_text;
use mono_core::store::secrets::VaultActor;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

pub use approval::{ApprovalSink, Ask, Card, ChannelSink, Decision, DenySink, PostCard};

use crate::audit::AuditStore;
use crate::audit::sources::{self, SecretUse};
use crate::vault::{LazyVault, Shut, Vault};
use child::Exit;
use scrub::Patterns;

pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
pub const HTTP_TIMEOUT: Duration = Duration::from_secs(60);
pub const OUTPUT_CAP: usize = 64 * 1024;
pub const CALL_BUDGET: Duration = Duration::from_secs(60 + 60 + 10);

pub type VaultSlot = Arc<OnceLock<Arc<Vault>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub approval: Duration,
    pub http: Duration,
    pub output: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            approval: APPROVAL_TIMEOUT,
            http: HTTP_TIMEOUT,
            output: OUTPUT_CAP,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    pub limits: Limits,
    pub secret_dir: PathBuf,
}

pub fn secret_dir(runtime: Option<&std::ffi::OsStr>, temp: &Path) -> PathBuf {
    file::base(runtime, temp)
}

pub fn sweep_secret_files(secret_dir: &Path) -> usize {
    file::sweep(secret_dir)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Caller {
    pub session: Option<SessionId>,
    pub repo: Option<RepoId>,
    pub cwd: Option<PathBuf>,
    pub profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct RunRequest {
    pub name: String,
    pub env_var: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub as_file: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RunResult {
    pub exit_code: Option<i32>,
    pub stopped: bool,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

pub(crate) struct Revealed(Zeroizing<String>);

impl Revealed {
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
impl Revealed {
    pub(crate) fn for_test(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
    }
}

impl fmt::Debug for Revealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Revealed([redacted])")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Denial {
    OutOfScope,
    AppOnly,
    Refused,
    TimedOut,
    NoApprover,
    Unshown,
    Closed,
    RunEnded,
    NoValue,
    NotRunnable,
    FileOnly,
    Shell,
}

impl Denial {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::OutOfScope => "out of scope",
            Self::AppOnly => "read by the app only",
            Self::Refused => "approval refused",
            Self::TimedOut => "approval timed out",
            Self::NoApprover => "no approval UI attached",
            Self::Unshown => "no open session to show the card",
            Self::Closed => "approval card closed unanswered",
            Self::RunEnded => "the asking run ended before an answer",
            Self::NoValue => "no value stored",
            Self::NotRunnable => "command not runnable",
            Self::FileOnly => "given only as a file (as_file)",
            Self::Shell => SHELL_RULE,
        }
    }

    pub(crate) fn naming(self, word: &str) -> String {
        match self {
            Self::Shell => format!("shell in argv ({word}): {SHELL_FIX}"),
            other => other.reason().to_owned(),
        }
    }
}

const SHELL_FIX: &str = "allow shells on this secret in Secrets";
const SHELL_RULE: &str = "shell in argv: allow shells on this secret in Secrets";

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("no such secret")]
    Unknown,
    #[error("denied: {}", .0.reason())]
    Denied(Denial),
    #[error("denied: {}", Denial::Shell.naming(.0))]
    Shell(String),
    #[error("invalid request: {0}")]
    Invalid(&'static str),
    #[error("{0}")]
    NotRunnable(String),
    #[error("the vault is not open")]
    NoVault,
    #[error("vault: {0}")]
    Vault(String),
    #[error("cannot start the command: {0:?}")]
    Spawn(std::io::ErrorKind),
    #[error("the request failed: {0}")]
    Request(String),
}

impl From<crate::vault::Error> for Error {
    fn from(e: crate::vault::Error) -> Self {
        Error::Vault(e.to_string())
    }
}

pub(crate) fn needs_approval(approval: SecretApproval, action: SecretAction) -> bool {
    !matches!(
        (approval, action),
        (SecretApproval::Allow, _) | (SecretApproval::RunOnly, SecretAction::Run)
    )
}

pub(crate) fn in_scope(secret: &Secret, caller: &Caller) -> bool {
    let place = secret.scope.is_empty() || caller.repo.is_some_and(|r| secret.scope.contains(&r));
    place && of_profile(secret.profile.as_deref(), caller.profile.as_deref())
}

pub fn of_profile(secret: Option<&str>, session: Option<&str>) -> bool {
    secret.is_none() || secret == session
}

fn argv_text(argv: &[String], scrub: impl Fn(&str) -> String) -> String {
    let words: Vec<String> = argv.iter().map(|w| scrub(w)).collect();
    serde_json::to_string(&words).unwrap_or_default()
}

fn exit_reason(exit: Exit) -> Option<&'static str> {
    match exit {
        Exit::Code(_) => None,
        Exit::Signal => Some("ended by a signal"),
        Exit::TimedOut => Some("timed out"),
        Exit::Stopped => Some("stopped"),
    }
}

struct Row<'a> {
    secret: &'a Secret,
    action: SecretAction,
    argv: Option<String>,
    exit_code: Option<i32>,
    reason: Option<String>,
    shell: Option<String>,
}

pub struct Broker {
    vault: LazyVault,
    sink: Arc<dyn ApprovalSink>,
    config: Config,
    archive: Option<Arc<AuditStore>>,
}

#[derive(Clone, Copy)]
struct Log<'a> {
    vault: &'a Vault,
    archive: Option<&'a AuditStore>,
}

impl fmt::Debug for Broker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.config.env.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("Broker")
            .field("vault_open", &self.vault.peek().is_some())
            .field("env", &names)
            .field("limits", &self.config.limits)
            .finish_non_exhaustive()
    }
}

impl Broker {
    pub fn new(vault: impl Into<LazyVault>, sink: Arc<dyn ApprovalSink>, config: Config) -> Self {
        Self {
            vault: vault.into(),
            sink,
            config,
            archive: None,
        }
    }

    #[must_use]
    pub fn with_audit(mut self, archive: Arc<AuditStore>) -> Self {
        self.archive = Some(archive);
        self
    }

    pub(crate) fn run(
        &self,
        req: &RunRequest,
        caller: &Caller,
        stop: &AtomicBool,
    ) -> Result<RunResult, Error> {
        if req.argv.first().is_none_or(String::is_empty) {
            return Err(Error::Invalid("`argv` is empty"));
        }
        gate::check_env_var(&req.env_var, &self.config.env).map_err(Error::Invalid)?;
        let log = self.log()?;
        let secret = admit(log, &req.name, caller, Some(&req.argv))?;
        let plain_argv = Some(argv_text(&req.argv, redact_text));
        if secret.delivery == SecretDelivery::File && !req.as_file {
            let denial = Denial::FileOnly;
            record(log, &secret, caller, SecretAction::Run, plain_argv, denial)?;
            return Err(Error::Denied(denial));
        }
        let shell = gate::shell_word(&req.argv);
        if let Some(word) = shell.filter(|_| !secret.allow_shell) {
            let row = Row {
                secret: &secret,
                action: SecretAction::Denied,
                argv: plain_argv,
                exit_code: None,
                reason: Some(format!("run: {}", Denial::Shell.naming(word))),
                shell: Some(format!("refused:{word}")),
            };
            audit(log, caller, row)?;
            return Err(Error::Shell(word.to_owned()));
        }
        let shell_field = shell.map(|w| format!("allowed:{w}"));
        let binary = match child::resolve(&req.argv[0], self.path_env()) {
            Ok(b) => b,
            Err(why) => {
                let denial = Denial::NotRunnable;
                record(log, &secret, caller, SecretAction::Run, plain_argv, denial)?;
                return Err(Error::NotRunnable(why));
            }
        };
        let words: Vec<String> = req.argv.iter().map(|w| redact_text(w)).collect();
        let mut card = card(
            &secret,
            SecretAction::Run,
            words,
            Some(&req.env_var),
            caller,
        );
        card.as_file = req.as_file;
        card.shell = shell.map(str::to_owned);
        let home = self.home();
        let fixed = shell
            .is_none()
            .then(|| gate::cardless_path(&binary, caller, home.as_deref()))
            .flatten();
        let gate = Gate::Run {
            cardless: fixed.is_some(),
        };
        self.approve(log, &secret, &card, caller, gate, plain_argv.clone())?;
        let Some(value) = log.vault.get(&secret.name, VaultActor::Broker)? else {
            let denial = Denial::NoValue;
            record(log, &secret, caller, SecretAction::Run, plain_argv, denial)?;
            return Err(Error::Denied(denial));
        };
        let patterns = Patterns::of(&value);
        let argv = Some(argv_text(&req.argv, |w| patterns.scrub_str(w)));
        let file = if req.as_file {
            let made = file::SecretFile::create(&self.config.secret_dir, &value);
            Some(made.map_err(|e| Error::Spawn(e.kind()))?)
        } else {
            None
        };
        let file_path = file
            .as_ref()
            .map(|f| f.path().to_string_lossy().into_owned());
        let mut env: Vec<(&str, &str)> = self.env_pairs();
        env.push((&req.env_var, file_path.as_deref().unwrap_or(&value)));
        let cap = self.config.limits.output;
        let expanded: Vec<String> = req.argv[1..]
            .iter()
            .map(|w| tilde(w, home.as_deref()))
            .collect();
        let spec = child::Spec {
            binary: fixed.as_deref().unwrap_or(&binary),
            args: &expanded,
            cwd: caller.cwd.as_deref().unwrap_or(&self.config.cwd),
            env,
            deadline: None,
            stop: Some(stop),
            keep: cap + patterns.longest() + 4096,
        };
        let shown_name = fixed.is_some().then_some(binary.as_path());
        let mut raw = match child::run_as(&spec, shown_name) {
            Ok(raw) => raw,
            Err(e) => {
                let row = Row {
                    secret: &secret,
                    action: SecretAction::Run,
                    argv,
                    exit_code: None,
                    reason: Some(format!("cannot start: {:?}", e.kind())),
                    shell: shell_field,
                };
                audit(log, caller, row)?;
                return Err(Error::Spawn(e.kind()));
            }
        };
        drop(file);
        let (stdout, cut_out) = scrub::finish(&raw.stdout, raw.over_out, &patterns, cap);
        let (stderr, cut_err) = scrub::finish(&raw.stderr, raw.over_err, &patterns, cap);
        raw.stdout.zeroize();
        raw.stderr.zeroize();
        let exit_code = match raw.exit {
            Exit::Code(c) => Some(c),
            Exit::Signal | Exit::TimedOut | Exit::Stopped => None,
        };
        let row = Row {
            secret: &secret,
            action: SecretAction::Run,
            argv,
            exit_code,
            reason: exit_reason(raw.exit).map(str::to_owned),
            shell: shell_field,
        };
        audit(log, caller, row)?;
        Ok(RunResult {
            exit_code,
            stopped: raw.exit == Exit::Stopped,
            stdout,
            stderr,
            truncated: cut_out || cut_err,
        })
    }

    #[cfg(test)]
    pub(crate) fn reveal(&self, name: &str, caller: &Caller) -> Result<Revealed, Error> {
        self.reveal_into(name, caller, None)
    }

    pub(crate) fn reveal_into(
        &self,
        name: &str,
        caller: &Caller,
        into: Option<&str>,
    ) -> Result<Revealed, Error> {
        let log = self.log()?;
        let secret = admit(log, name, caller, None)?;
        let card = card(&secret, SecretAction::Reveal, Vec::new(), into, caller);
        self.approve(log, &secret, &card, caller, Gate::Reveal, None)?;
        let Some(value) = log.vault.get(&secret.name, VaultActor::Broker)? else {
            let denial = Denial::NoValue;
            record(log, &secret, caller, SecretAction::Reveal, None, denial)?;
            return Err(Error::Denied(denial));
        };
        let row = Row {
            secret: &secret,
            action: SecretAction::Reveal,
            argv: None,
            exit_code: None,
            reason: None,
            shell: None,
        };
        audit(log, caller, row)?;
        Ok(Revealed(value))
    }

    pub(crate) fn list(&self, caller: &Caller) -> Result<Vec<Listed>, Error> {
        let vault = self.vault.open().map_err(no_vault)?;
        let mut scopes = vec![mono_core::settings::Scope::Global];
        if let Some(r) = caller.repo {
            scopes.push(mono_core::settings::Scope::Repo(r));
        }
        let (policies, rows) = vault.listing(&scopes)?;
        Ok(listing(policies, rows, caller))
    }

    fn log(&self) -> Result<Log<'_>, Error> {
        let vault = self.vault.open().map_err(no_vault)?;
        Ok(Log {
            vault,
            archive: self.archive.as_deref(),
        })
    }

    fn path_env(&self) -> &str {
        self.env_pairs()
            .into_iter()
            .find(|(k, _)| *k == "PATH")
            .map_or("", |(_, v)| v)
    }

    fn home(&self) -> Option<PathBuf> {
        let home = self.config.env.iter().find(|(k, _)| k == "HOME");
        home.map(|(_, v)| PathBuf::from(v))
            .filter(|p| p.is_absolute())
    }

    fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.config
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }

    fn ask(&self, card: &Card) -> Decision {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (sink, shown) = (self.sink.clone(), card.clone());
        let limit = self.config.limits.approval;
        let spawned = std::thread::Builder::new()
            .name("mono-approval".into())
            .spawn(move || {
                let _ = tx.send(sink.ask(&shown, limit));
            });
        if spawned.is_err() {
            return Decision::Unavailable;
        }
        match rx.recv_timeout(limit + ASK_GRACE) {
            Ok(decision) => decision,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Decision::TimedOut,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Decision::Refused,
        }
    }

    fn approve(
        &self,
        log: Log<'_>,
        secret: &Secret,
        card: &Card,
        caller: &Caller,
        gate: Gate,
        argv: Option<String>,
    ) -> Result<(), Error> {
        let risky = matches!(gate, Gate::Run { cardless: false });
        if !needs_approval(secret.approval, card.action) && !risky {
            return Ok(());
        }
        let denial = match self.ask(card) {
            Decision::Approved | Decision::ApprovedForSession => {
                if let Some(archive) = log.archive {
                    approved_use(archive, caller, secret, card);
                }
                return Ok(());
            }
            Decision::Refused => Denial::Refused,
            Decision::TimedOut => Denial::TimedOut,
            Decision::Unavailable => Denial::NoApprover,
            Decision::Unshown => Denial::Unshown,
            Decision::Closed => Denial::Closed,
            Decision::RunEnded => Denial::RunEnded,
        };
        let engineer = denial == Denial::Refused;
        let shell = card.shell.as_deref().filter(|_| engineer);
        let row = Row {
            secret,
            action: SecretAction::Denied,
            argv,
            exit_code: None,
            reason: Some(format!("{}: {}", action_word(card.action), denial.reason())),
            shell: shell.map(|w| format!("refused-by-engineer:{w}")),
        };
        if let Some(archive) = log.archive {
            archive_use(archive, caller, &row, engineer);
        }
        vault_row(log, caller, row)?;
        Err(Error::Denied(denial))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Run { cardless: bool },
    Reveal,
}

const ASK_GRACE: Duration = Duration::from_millis(250);

fn admit(
    log: Log<'_>,
    name: &str,
    caller: &Caller,
    argv: Option<&[String]>,
) -> Result<Secret, Error> {
    let (policies, _) = log.vault.listing(&[])?;
    let name = &stored_name(&policies, caller, name);
    let secret = log.vault.policy(name)?.ok_or(Error::Unknown)?;
    let app_only = mono_core::settings::is_secret_name(mono_core::domain::secret_logical(name));
    let denial = if app_only {
        Denial::AppOnly
    } else if in_scope(&secret, caller) {
        return Ok(secret);
    } else {
        Denial::OutOfScope
    };
    let action = if argv.is_some() {
        SecretAction::Run
    } else {
        SecretAction::Reveal
    };
    let argv = argv.map(|a| argv_text(a, redact_text));
    record(log, &secret, caller, action, argv, denial)?;
    Err(Error::Unknown)
}

fn card(
    secret: &Secret,
    action: SecretAction,
    argv: Vec<String>,
    env_var: Option<&str>,
    caller: &Caller,
) -> Card {
    Card {
        secret: secret.name.clone(),
        action,
        argv,
        env_var: env_var.map(str::to_owned),
        as_file: false,
        shell: None,
        note: secret.note.clone(),
        scope: secret.scope.clone(),
        session: caller.session,
        repo: caller.repo,
    }
}

fn record(
    log: Log<'_>,
    secret: &Secret,
    caller: &Caller,
    action: SecretAction,
    argv: Option<String>,
    denial: Denial,
) -> Result<(), Error> {
    let row = Row {
        secret,
        action: SecretAction::Denied,
        argv,
        exit_code: None,
        reason: Some(format!("{}: {}", action_word(action), denial.reason())),
        shell: None,
    };
    audit(log, caller, row)
}

fn audit(log: Log<'_>, caller: &Caller, row: Row<'_>) -> Result<(), Error> {
    if let Some(archive) = log.archive {
        archive_use(archive, caller, &row, false);
    }
    vault_row(log, caller, row)
}

fn no_vault(shut: Shut) -> Error {
    match shut {
        Shut::Closed => Error::NoVault,
        Shut::Failed(e) => Error::Vault(e),
    }
}

fn vault_row(log: Log<'_>, caller: &Caller, row: Row<'_>) -> Result<(), Error> {
    log.vault.secret_audit(&SecretAudit {
        id: 0,
        secret: row.secret.id,
        session: caller.session,
        action: row.action,
        argv: row.argv,
        at: time::OffsetDateTime::now_utc(),
        exit_code: row.exit_code,
        reason: row.reason,
    })?;
    Ok(())
}

fn approved_use(archive: &AuditStore, caller: &Caller, secret: &Secret, card: &Card) {
    let session = caller.session.map(|s| s.0.to_string());
    let repo = caller.repo.map(|r| r.0.to_string());
    let action = card.action;
    let shell = card.shell.as_deref().map(|w| format!("allowed:{w}"));
    let mut entry = sources::secret_use(SecretUse {
        session: session.as_deref(),
        repo: repo.as_deref(),
        cwd: caller.cwd.as_deref(),
        secret: &secret.name,
        action: action_word(action),
        exit_code: None,
        reason: None,
        engineer: true,
        shell: None,
    });
    entry.policy_rule = Some(sources::with_shell(
        format!("approved: {}", action_word(action)),
        shell.as_deref(),
    ));
    if let Err(e) = archive.append(entry) {
        tracing::warn!("secret approval not archived: {e}");
    }
}

fn archive_use(archive: &AuditStore, caller: &Caller, row: &Row<'_>, engineer: bool) {
    let session = caller.session.map(|s| s.0.to_string());
    let repo = caller.repo.map(|r| r.0.to_string());
    let entry = sources::secret_use(SecretUse {
        session: session.as_deref(),
        repo: repo.as_deref(),
        cwd: caller.cwd.as_deref(),
        secret: &row.secret.name,
        action: action_word(row.action),
        exit_code: row.exit_code,
        reason: row.reason.as_deref(),
        engineer,
        shell: row.shell.as_deref(),
    });
    if let Err(e) = archive.append(entry) {
        tracing::warn!("secret use not archived: {e}");
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Listed {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub delivery: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_var: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<&'static str>,
    #[serde(rename = "use")]
    pub how: String,
}

fn approval_word(a: SecretApproval) -> &'static str {
    match a {
        SecretApproval::Allow => "allow",
        SecretApproval::RunOnly => "run_only",
        SecretApproval::AlwaysAsk => "always_ask",
    }
}

pub(crate) fn run_use(name: &str, file: bool) -> String {
    if file {
        format!(
            "secret_run(name=\"{name}\", env_var=\"<VAR the program reads a password file path from>\", argv=[...], as_file=true)"
        )
    } else {
        format!("secret_run(name=\"{name}\", env_var=\"<VAR the program reads>\", argv=[...])")
    }
}

pub(crate) fn env_use(var: &str, branches: &mono_core::settings::Branches) -> String {
    let when = match branches {
        mono_core::settings::Branches::Any => String::new(),
        b @ mono_core::settings::Branches::Only { .. } => format!(" (only on {})", b.describe()),
    };
    format!(
        "${var} is in the session's environment from its start{when}; reference it in commands, never print it"
    )
}

fn listing(
    policies: Vec<Secret>,
    rows: Vec<mono_core::settings::EnvRow>,
    caller: &Caller,
) -> Vec<Listed> {
    let mut out: Vec<Listed> = Vec::new();
    let names = shown_names(&policies, caller);
    let shown = |stored: &str| {
        names
            .iter()
            .find(|(s, _)| s == stored)
            .map_or_else(|| stored.to_owned(), |(_, n)| n.clone())
    };
    let mut listed: Vec<String> = Vec::new();
    for row in rows {
        let (None, Some(entry)) = (&row.invalid, &row.vault) else {
            continue;
        };
        let policy = policies.iter().find(|p| p.name == *entry);
        if policy.is_some_and(|p| !of_profile(p.profile.as_deref(), caller.profile.as_deref())) {
            continue;
        }
        listed.push(entry.clone());
        out.push(Listed {
            name: shown(entry),
            note: policy.map(|p| p.note.clone()).unwrap_or_default(),
            delivery: "env",
            env_var: Some(row.name.clone()),
            approval: None,
            how: env_use(&row.name, &row.branches),
        });
    }
    for p in policies {
        if !in_scope(&p, caller)
            || mono_core::settings::is_secret_name(&p.name)
            || listed.contains(&p.name)
        {
            continue;
        }
        let name = shown(&p.name);
        let file = p.delivery == SecretDelivery::File;
        let how = run_use(&name, file);
        out.push(Listed {
            name,
            note: p.note,
            delivery: if file { "file" } else { "broker" },
            env_var: None,
            approval: Some(approval_word(p.approval)),
            how,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub(crate) fn tilde(word: &str, home: Option<&Path>) -> String {
    let Some(home) = home.and_then(Path::to_str) else {
        return word.to_owned();
    };
    let (head, rest) = match word.split_once('=') {
        Some((k, v)) if k.starts_with('-') => (format!("{k}="), v),
        _ => (String::new(), word),
    };
    if rest == "~" {
        return format!("{head}{home}");
    }
    match rest.strip_prefix("~/") {
        Some(tail) => format!("{head}{home}/{tail}"),
        None => word.to_owned(),
    }
}

pub(crate) const GLOBAL_PREFIX: &str = "global:";

pub(crate) fn shown_names(policies: &[Secret], caller: &Caller) -> Vec<(String, String)> {
    use mono_core::domain::secret_logical;
    let seen: Vec<&Secret> = policies.iter().filter(|p| in_scope(p, caller)).collect();
    seen.iter()
        .map(|p| {
            let logical = secret_logical(&p.name);
            let twins = seen
                .iter()
                .filter(|o| secret_logical(&o.name) == logical)
                .count();
            let name = if twins == 1 || !p.scope.is_empty() {
                logical.to_owned()
            } else {
                format!("{GLOBAL_PREFIX}{logical}")
            };
            (p.name.clone(), name)
        })
        .collect()
}

pub(crate) fn stored_name(policies: &[Secret], caller: &Caller, asked: &str) -> String {
    shown_names(policies, caller)
        .into_iter()
        .find(|(_, shown)| shown == asked)
        .map_or_else(|| asked.to_owned(), |(stored, _)| stored)
}

pub(crate) fn action_word(action: SecretAction) -> &'static str {
    match action {
        SecretAction::Run => "run",
        SecretAction::Reveal => "reveal",
        SecretAction::Denied => "denied",
        SecretAction::Copy => "copy",
        SecretAction::Env => "env",
        SecretAction::Policy => "policy",
    }
}

#[cfg(test)]
mod tests;
