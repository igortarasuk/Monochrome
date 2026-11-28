use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

use mono_core::domain::{
    RepoId, SECRET_MARK, Secret, SecretAction, SecretApproval, SecretAudit, SecretDelivery,
    SecretId, secret_logical,
};
use mono_core::redact::Masked;
use mono_core::settings::{
    Branches, EnvKind, EnvOp, EnvSettings, EnvValue, EnvVar, MASK_MIN, Scope, Settings, check_name,
    is_secret_name, maskable,
};
use mono_core::store::secrets::{self, VaultActor};
use time::OffsetDateTime;
use zeroize::Zeroizing;

use crate::audit::AuditStore;
use crate::audit::sources::{self, SecretUse};
use crate::vault::Vault;

pub const HISTORY_MAX: usize = 1000;
pub const VAULT_SHUT: &str = "the vault is not open";
const NAME_MAX: usize = 128;
const GONE: &str = "the secret changed meanwhile: look again";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Secret(SecretId),
    Entry(String),
    Plain(Scope, String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Global,
    Repos(Vec<RepoId>),
}

impl Place {
    fn of(scope: &[RepoId]) -> Self {
        if scope.is_empty() {
            Place::Global
        } else {
            Place::Repos(scope.to_vec())
        }
    }

    fn of_scope(scope: &Scope) -> Self {
        match scope {
            Scope::Global => Place::Global,
            Scope::Repo(id) => Place::Repos(vec![*id]),
        }
    }

    fn repos(&self) -> Vec<RepoId> {
        match self {
            Place::Global => Vec::new(),
            Place::Repos(r) => r.clone(),
        }
    }

    fn env_scopes(&self) -> Vec<Scope> {
        match self {
            Place::Global => vec![Scope::Global],
            Place::Repos(r) => r.iter().map(|id| Scope::Repo(*id)).collect(),
        }
    }

    fn env_scope(&self) -> Result<Scope, String> {
        match self {
            Place::Global => Ok(Scope::Global),
            Place::Repos(r) if r.len() == 1 => Ok(Scope::Repo(r[0])),
            Place::Repos(_) => {
                Err("a session variable lives in one project or in every one: move it first".into())
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    Vault { stored: Option<bool> },
    Plain { value: String },
    Invalid { why: String },
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Vault { stored } => write!(f, "Vault {{ stored: {stored:?} }}"),
            Source::Plain { value } => write!(f, "Plain({} chars)", value.chars().count()),
            Source::Invalid { why } => write!(f, "Invalid({why:?})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Delivery {
    Env,
    Broker,
    File,
    App,
}

impl Delivery {
    pub fn word(self) -> &'static str {
        match self {
            Delivery::Env => "env",
            Delivery::Broker => "broker",
            Delivery::File => "file",
            Delivery::App => "app",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvUse {
    pub scope: Scope,
    pub var: String,
    pub kind: EnvKind,
    pub branches: Branches,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub key: Key,
    pub name: String,
    pub place: Place,
    pub source: Source,
    pub approval: Option<SecretApproval>,
    pub delivery: Delivery,
    pub env: Vec<EnvUse>,
    pub last_used: Option<OffsetDateTime>,
    pub created_at: Option<OffsetDateTime>,
    pub note: String,
    pub allow_shell: bool,
    pub profile: Option<String>,
}

impl Record {
    pub fn is_app(&self) -> bool {
        self.delivery == Delivery::App
    }

    pub fn missing(&self) -> bool {
        self.source
            == Source::Vault {
                stored: Some(false),
            }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultState {
    Open,
    Shut(String),
}

pub const KEY_PLACE: &str = "OS keyring (Secret Service), service \"monochrome\"";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub vault: VaultState,
    pub file: Option<std::path::PathBuf>,
    pub records: Vec<Record>,
    pub unreadable: Vec<(Scope, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Reveal,
    Copy,
}

#[derive(Clone)]
pub struct Revealed(Arc<Zeroizing<String>>);

impl Revealed {
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(value: &str) -> Self {
        Self(Arc::new(Zeroizing::new(value.to_owned())))
    }
}

impl fmt::Debug for Revealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Revealed(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deliver {
    Env { kind: EnvKind, branches: Branches },
    Broker,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct New {
    pub name: String,
    pub value: Masked,
    pub place: Place,
    pub approval: SecretApproval,
    pub deliver: Deliver,
    pub note: String,
    pub profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Create(New),
    SetValue {
        key: Key,
        value: Masked,
    },
    Rename {
        key: Key,
        to: String,
    },
    Delete {
        key: Key,
    },
    SetPlace {
        key: Key,
        place: Place,
    },
    SetApproval {
        key: Key,
        approval: SecretApproval,
    },
    SetNote {
        key: Key,
        note: String,
    },
    SetDelivery {
        key: Key,
        deliver: Deliver,
    },
    SetAllowShell {
        key: Key,
        allow: bool,
    },
    SetProfile {
        key: Key,
        profile: Option<String>,
    },
    SetKind {
        scope: Scope,
        var: String,
        kind: EnvKind,
    },
    SetBranches {
        scope: Scope,
        var: String,
        branches: Branches,
    },
    MoveToVault {
        scope: Scope,
        var: String,
    },
}

pub fn catalog(vault: Option<&Vault>, shut: &str, s: &Settings) -> Result<Catalog, String> {
    let (policies, used) = s.with_store(|st| {
        let policies = secrets::list(st.conn()).map_err(mono_core::err::text)?;
        let used: HashMap<SecretId, OffsetDateTime> = secrets::last_used(st.conn())
            .map_err(mono_core::err::text)?
            .into_iter()
            .collect();
        Ok::<_, String>((policies, used))
    })?;
    let stored: Option<BTreeSet<String>> = match vault {
        Some(v) => Some(
            v.names()
                .map_err(mono_core::err::text)?
                .into_iter()
                .collect(),
        ),
        None => None,
    };
    let has = |name: &str| stored.as_ref().map(|set| set.contains(name));
    let mut records: Vec<Record> = policies
        .iter()
        .map(|p| Record {
            key: Key::Secret(p.id),
            name: p.name.clone(),
            place: Place::of(&p.scope),
            source: Source::Vault {
                stored: has(&p.name),
            },
            approval: Some(p.approval),
            delivery: broker_delivery(p.delivery),
            env: Vec::new(),
            last_used: used.get(&p.id).copied(),
            created_at: Some(p.created_at),
            note: p.note.clone(),
            allow_shell: p.allow_shell,
            profile: p.profile.clone(),
        })
        .collect();
    for name in stored.iter().flatten() {
        if !records.iter().any(|r| r.name == *name) {
            records.push(bare(name, Some(true)));
        }
    }
    let mut unreadable = Vec::new();
    for (scope, rows) in EnvSettings::everywhere(s).map_err(mono_core::err::text)? {
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                unreadable.push((scope, e));
                continue;
            }
        };
        for row in rows {
            let given = EnvUse {
                scope: scope.clone(),
                var: row.name.clone(),
                kind: row.kind,
                branches: row.branches.clone(),
            };
            let plain = |source: Source| Record {
                key: Key::Plain(scope.clone(), row.name.clone()),
                name: row.name.clone(),
                place: Place::of_scope(&scope),
                source,
                approval: None,
                delivery: Delivery::Env,
                env: vec![given.clone()],
                last_used: None,
                created_at: None,
                note: String::new(),
                allow_shell: false,
                profile: None,
            };
            match (&row.invalid, &row.vault, &row.value) {
                (Some(why), _, _) => records.push(plain(Source::Invalid { why: why.clone() })),
                (None, Some(entry), _) => {
                    if let Some(r) = records.iter_mut().find(|r| r.name == *entry) {
                        r.env.push(given);
                    } else {
                        let mut r = bare(entry, has(entry));
                        r.env.push(given);
                        records.push(r);
                    }
                }
                (None, None, value) => records.push(plain(Source::Plain {
                    value: value.clone().unwrap_or_default(),
                })),
            }
        }
    }
    for r in &mut records {
        if is_secret_name(&r.name) {
            r.delivery = Delivery::App;
        } else if !r.env.is_empty() {
            r.delivery = Delivery::Env;
        }
    }
    records.sort_by(|a, b| a.name.cmp(&b.name));
    let vault_file = vault.map(|v| v.path().to_path_buf());
    let vault = match vault {
        Some(_) => VaultState::Open,
        None => VaultState::Shut(shut.to_owned()),
    };
    let file = vault_file;
    Ok(Catalog {
        vault,
        file,
        records,
        unreadable,
    })
}

fn broker_delivery(d: SecretDelivery) -> Delivery {
    match d {
        SecretDelivery::Broker => Delivery::Broker,
        SecretDelivery::File => Delivery::File,
    }
}

fn bare(name: &str, stored: Option<bool>) -> Record {
    Record {
        key: Key::Entry(name.to_owned()),
        name: name.to_owned(),
        place: Place::Global,
        source: Source::Vault { stored },
        approval: None,
        delivery: Delivery::Broker,
        env: Vec::new(),
        last_used: None,
        created_at: None,
        note: String::new(),
        allow_shell: false,
        profile: None,
    }
}

pub fn history(s: &Settings, key: &Key) -> Result<Vec<SecretAudit>, String> {
    let Key::Secret(id) = key else {
        return Ok(Vec::new());
    };
    s.with_store(|st| secrets::history(st.conn(), *id, HISTORY_MAX))
        .map_err(mono_core::err::text)
}

pub fn reveal(
    vault: Option<&Vault>,
    archive: Option<&AuditStore>,
    s: &Settings,
    key: &Key,
    why: Use,
) -> Result<Revealed, String> {
    let vault = vault.ok_or(VAULT_SHUT)?;
    let name = vault_name(s, key)?;
    let value = vault
        .get(&name, VaultActor::Engineer)
        .map_err(mono_core::err::text)?
        .ok_or_else(|| format!("{name}: no value stored"))?;
    let policy = vault.ensure_policy(&name).map_err(mono_core::err::text)?;
    let action = match why {
        Use::Reveal => SecretAction::Reveal,
        Use::Copy => SecretAction::Copy,
    };
    vault
        .secret_audit(&SecretAudit {
            id: 0,
            secret: policy.id,
            session: None,
            action,
            argv: None,
            at: OffsetDateTime::now_utc(),
            exit_code: None,
            reason: None,
        })
        .map_err(mono_core::err::text)?;
    if let Some(a) = archive {
        let entry = sources::secret_use(SecretUse {
            session: None,
            repo: None,
            cwd: None,
            secret: &name,
            action: crate::broker::action_word(action),
            exit_code: None,
            reason: None,
            engineer: true,
            shell: None,
        });
        if let Err(e) = a.append(entry) {
            tracing::warn!(
                "secret {} not archived: {e}",
                crate::broker::action_word(action)
            );
        }
    }
    Ok(Revealed(Arc::new(value)))
}

fn set_allow_shell(
    vault: Option<&Vault>,
    archive: Option<&AuditStore>,
    s: &Settings,
    key: &Key,
    allow: bool,
) -> Result<String, String> {
    let name = writable(s, key)?;
    let vault = need(vault)?;
    let reason = format!("allow_shell: {}", if allow { "on" } else { "off" });
    vault
        .change_policy_audited(&name, |p| p.allow_shell = allow, &reason)
        .map_err(mono_core::err::text)?;
    if let Some(a) = archive {
        let entry = sources::secret_use(SecretUse {
            session: None,
            repo: None,
            cwd: None,
            secret: &name,
            action: crate::broker::action_word(SecretAction::Policy),
            exit_code: None,
            reason: Some(&reason),
            engineer: true,
            shell: None,
        });
        if let Err(e) = a.append(entry) {
            tracing::warn!("secret policy change not archived: {e}");
        }
    }
    Ok(format!("{name}: {}", shell_flag_word(allow)))
}

fn vault_name(s: &Settings, key: &Key) -> Result<String, String> {
    match key {
        Key::Secret(id) => s
            .with_store(|st| secrets::get(st.conn(), *id))
            .map_err(mono_core::err::text)?
            .map(|p| p.name)
            .ok_or_else(gone),
        Key::Entry(name) => Ok(name.clone()),
        Key::Plain(..) => Err("a plain variable is shown as it is: nothing to reveal".into()),
    }
}

pub fn apply(
    vault: Option<&Vault>,
    archive: Option<&AuditStore>,
    s: &Settings,
    edit: Edit,
) -> Result<String, String> {
    match edit {
        Edit::Create(new) => create(vault, s, &new),
        Edit::SetValue { key, value } => set_value(vault, s, &key, &value),
        Edit::Rename { key, to } => rename(vault, s, &key, to.trim()),
        Edit::Delete { key } => delete(vault, s, &key),
        Edit::SetPlace { key, place } => set_place(vault, s, &key, &place),
        Edit::SetApproval { key, approval } => {
            let name = writable(s, &key)?;
            need(vault)?
                .change_policy(&name, |p| p.approval = approval)
                .map_err(mono_core::err::text)?;
            Ok(format!("{name}: {}", approval_word(approval)))
        }
        Edit::SetNote { key, note } => {
            let name = writable(s, &key)?;
            let note = note.trim().to_owned();
            check_note(&name, &note)?;
            need(vault)?
                .change_policy(&name, |p| p.note = note)
                .map_err(mono_core::err::text)?;
            Ok(format!("{name}: note saved"))
        }
        Edit::SetDelivery { key, deliver } => set_delivery(vault, s, &key, deliver),
        Edit::SetAllowShell { key, allow } => set_allow_shell(vault, archive, s, &key, allow),
        Edit::SetProfile { key, profile } => {
            let name = writable(s, &key)?;
            let said = profile_word(profile.as_deref());
            if let Some(me) = need(vault)?.policy(&name).map_err(mono_core::err::text)? {
                let claim = Claim {
                    scope: &me.scope,
                    profile: profile.as_deref(),
                    except: Some(me.id),
                };
                place_clash(s, &me, &claim)?;
            }
            need(vault)?
                .change_policy(&name, |p| p.profile = profile)
                .map_err(mono_core::err::text)?;
            Ok(format!("{name}: {said}"))
        }
        Edit::SetKind { scope, var, kind } => {
            env_edit(
                vault,
                s,
                &scope,
                EnvOp::SetKind {
                    name: var.clone(),
                    kind,
                },
            )?;
            Ok(format!("{var}: {}", kind_word(kind)))
        }
        Edit::SetBranches {
            scope,
            var,
            branches,
        } => {
            let said = branches.describe();
            env_edit(
                vault,
                s,
                &scope,
                EnvOp::SetBranches {
                    name: var.clone(),
                    branches,
                },
            )?;
            Ok(format!("{var}: {said}"))
        }
        Edit::MoveToVault { scope, var } => move_to_vault(vault, s, &scope, &var),
    }
}

pub fn usage(r: &Record) -> String {
    match r.delivery {
        Delivery::App => "read by the app itself; agents never get it".into(),
        Delivery::Env => {
            let uses: Vec<String> = r
                .env
                .iter()
                .map(|u| crate::broker::env_use(&u.var, &u.branches))
                .collect();
            if uses.is_empty() {
                return "no session gets it yet: add a session variable that gives it".into();
            }
            if matches!(r.source, Source::Plain { .. } | Source::Invalid { .. }) {
                return format!(
                    "{} (a plain public variable, not a secret)",
                    uses.join("; ")
                );
            }
            uses.join("; ")
        }
        Delivery::Broker => crate::broker::run_use(&r.name, false),
        Delivery::File => crate::broker::run_use(&r.name, true),
    }
}

pub fn approval_word(a: SecretApproval) -> &'static str {
    match a {
        SecretApproval::Allow => "Allow",
        SecretApproval::RunOnly => "Run only",
        SecretApproval::AlwaysAsk => "Always ask",
    }
}

pub fn profile_word(profile: Option<&str>) -> &'static str {
    if profile.is_some() {
        "this profile only"
    } else {
        "every profile"
    }
}

pub fn shell_flag_word(allow: bool) -> &'static str {
    if allow {
        "shells allowed in secret_run argv"
    } else {
        "shells refused in secret_run argv"
    }
}

pub fn kind_word(k: EnvKind) -> &'static str {
    match k {
        EnvKind::Public => "public",
        EnvKind::Masked => "masked",
    }
}

fn gone() -> String {
    GONE.to_owned()
}

fn need(vault: Option<&Vault>) -> Result<&Vault, String> {
    vault.ok_or_else(|| VAULT_SHUT.to_owned())
}

fn writable(s: &Settings, key: &Key) -> Result<String, String> {
    let name = vault_name(s, key)?;
    if is_secret_name(&name) {
        return Err(format!("{name} is read by the app: change it in Settings"));
    }
    Ok(name)
}

pub struct Claim<'a> {
    pub scope: &'a [RepoId],
    pub profile: Option<&'a str>,
    pub except: Option<SecretId>,
}

impl Claim<'_> {
    const GLOBAL: Claim<'static> = Claim {
        scope: &[],
        profile: None,
        except: None,
    };
}

fn overlaps(a: &Claim<'_>, scope: &[RepoId], profile: Option<&str>) -> bool {
    let places = match (a.scope.is_empty(), scope.is_empty()) {
        (true, true) => true,
        (false, false) => a.scope.iter().any(|r| scope.contains(r)),
        _ => false,
    };
    let profiles = match (a.profile, profile) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    };
    places && profiles
}

fn free_name(vault: &Vault, s: &Settings, name: &str, claim: &Claim<'_>) -> Result<String, String> {
    check_free(name)?;
    let policies = s
        .with_store(|st| secrets::list(st.conn()))
        .map_err(mono_core::err::text)?;
    let clash = policies.iter().any(|p| {
        Some(p.id) != claim.except
            && secret_logical(&p.name) == name
            && overlaps(claim, &p.scope, p.profile.as_deref())
    });
    let entries = vault.names().map_err(mono_core::err::text)?;
    let bare = entries
        .iter()
        .any(|n| n == name && !policies.iter().any(|p| p.name == *n));
    if clash || (bare && claim.scope.is_empty()) {
        return Err(format!("{name} is taken"));
    }
    let held = entries.iter().any(|n| n == name)
        || policies
            .iter()
            .any(|p| p.name == name && Some(p.id) != claim.except);
    if !held {
        return Ok(name.to_owned());
    }
    let id = SecretId::new().0.simple().to_string();
    let tail = &id[id.len() - 8..];
    Ok(format!("{name}{SECRET_MARK}{tail}"))
}

fn place_clash(s: &Settings, me: &Secret, claim: &Claim<'_>) -> Result<(), String> {
    let policies = s
        .with_store(|st| secrets::list(st.conn()))
        .map_err(mono_core::err::text)?;
    let name = secret_logical(&me.name);
    let clash = policies.iter().any(|p| {
        p.id != me.id
            && secret_logical(&p.name) == name
            && overlaps(claim, &p.scope, p.profile.as_deref())
    });
    if clash {
        return Err(format!("{name} is taken there by another secret"));
    }
    Ok(())
}

fn check_free(name: &str) -> Result<(), String> {
    if name.contains(SECRET_MARK) {
        return Err(format!("a name has no {SECRET_MARK}"));
    }
    if name.is_empty() {
        return Err("a secret needs a name".into());
    }
    if name.chars().count() > NAME_MAX {
        return Err(format!("a name has at most {NAME_MAX} characters"));
    }
    if name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("a name has no spaces or control characters".into());
    }
    if is_secret_name(name) {
        return Err(format!("{name} is a setting the app reads"));
    }
    Ok(())
}

const NOTE_MAX: usize = 500;

fn check_note(name: &str, note: &str) -> Result<(), String> {
    if note.chars().count() > NOTE_MAX {
        return Err(format!("{name}: a note has at most {NOTE_MAX} characters"));
    }
    if note.chars().any(char::is_control) {
        return Err(format!("{name}: a note is one line of text"));
    }
    Ok(())
}

fn check_value(name: &str, value: &Masked) -> Result<(), String> {
    if value.expose().is_empty() {
        return Err(format!("{name}: the value is empty"));
    }
    if value.expose().contains('\0') {
        return Err(format!("{name}: a value cannot hold a NUL"));
    }
    Ok(())
}

fn check_env(vault: Option<&Vault>, v: &EnvVar) -> Result<(), String> {
    let (EnvKind::Masked, EnvValue::Vault(entry)) = (v.kind, &v.value) else {
        return Ok(());
    };
    let value = need(vault)?
        .get(entry, VaultActor::App)
        .map_err(|e| format!("variable {}: {e}", v.name))?
        .ok_or_else(|| format!("variable {}: no vault entry {entry}", v.name))?;
    if maskable(&value) {
        Ok(())
    } else {
        Err(format!(
            "variable {}: a masked value needs at least {MASK_MIN} characters",
            v.name
        ))
    }
}

fn env_edit(vault: Option<&Vault>, s: &Settings, scope: &Scope, op: EnvOp) -> Result<(), String> {
    EnvSettings::edit(s, scope, op, &|v| check_env(vault, v))
        .map(|_| ())
        .map_err(mono_core::err::text)
}

fn uses_of(s: &Settings, entry: &str) -> Result<Vec<(Scope, EnvVar)>, String> {
    let mut out = Vec::new();
    for (scope, rows) in EnvSettings::everywhere(s).map_err(mono_core::err::text)? {
        for row in rows.into_iter().flatten() {
            if row.vault.as_deref() == Some(entry)
                && let Some(v) =
                    EnvSettings::var(s, &scope, &row.name).map_err(mono_core::err::text)?
            {
                out.push((scope.clone(), v));
            }
        }
    }
    Ok(out)
}

fn create(vault: Option<&Vault>, s: &Settings, new: &New) -> Result<String, String> {
    let vault = need(vault)?;
    let name = new.name.trim().to_owned();
    let repos = new.place.repos();
    let stored = free_name(
        vault,
        s,
        &name,
        &Claim {
            scope: &repos,
            profile: new.profile.as_deref(),
            except: None,
        },
    )?;
    check_value(&name, &new.value)?;
    let note = new.note.trim().to_owned();
    check_note(&name, &note)?;
    let env = match &new.deliver {
        Deliver::Env { kind, branches } => {
            check_name(&name).map_err(|e| format!("{name}: {e}"))?;
            Some((
                new.place.env_scopes(),
                EnvVar {
                    name: name.clone(),
                    value: EnvValue::Vault(stored.clone()),
                    kind: *kind,
                    branches: branches.clone(),
                },
            ))
        }
        Deliver::Broker | Deliver::File => None,
    };
    if let Some((_, v)) = &env {
        mono_core::settings::check_var(v)?;
        if v.kind == EnvKind::Masked && !maskable(new.value.expose()) {
            return Err(format!(
                "variable {name}: a masked value needs at least {MASK_MIN} characters"
            ));
        }
    }
    vault
        .set(&stored, new.value.expose(), repos, new.approval)
        .map_err(mono_core::err::text)?;
    let file = new.deliver == Deliver::File;
    if file || !note.is_empty() || new.profile.is_some() {
        let profile = new.profile.clone();
        vault
            .change_policy(&stored, |p| {
                if file {
                    p.delivery = SecretDelivery::File;
                }
                p.note = note;
                p.profile = profile;
            })
            .map_err(mono_core::err::text)?;
    }
    if let Some((scopes, v)) = env {
        let mut done: Vec<Scope> = Vec::new();
        for scope in scopes {
            if let Err(e) = env_edit(Some(vault), s, &scope, EnvOp::Put(v.clone())) {
                for back in &done {
                    if let Err(undo) = env_edit(Some(vault), s, back, EnvOp::Remove(v.name.clone()))
                    {
                        tracing::warn!("env row of a refused secret not removed: {undo}");
                    }
                }
                if let Err(undo) = vault.delete(&stored) {
                    tracing::warn!("value of a refused secret not deleted from the vault: {undo}");
                }
                return Err(e);
            }
            done.push(scope);
        }
    }
    Ok(format!("{name} added"))
}

fn set_value(
    vault: Option<&Vault>,
    s: &Settings,
    key: &Key,
    value: &Masked,
) -> Result<String, String> {
    if let Key::Plain(scope, var) = key {
        let mut v = EnvSettings::var(s, scope, var)
            .map_err(mono_core::err::text)?
            .ok_or_else(gone)?;
        if !matches!(v.value, EnvValue::Plain(_)) {
            return Err(GONE.into());
        }
        v.value = EnvValue::Plain(value.expose().to_owned());
        mono_core::settings::check_var(&v)?;
        env_edit(vault, s, scope, EnvOp::Put(v))?;
        return Ok(format!("{var}: value replaced"));
    }
    let vault = need(vault)?;
    let name = writable(s, key)?;
    check_value(&name, value)?;
    let masked = uses_of(s, &name)?
        .iter()
        .any(|(_, v)| v.kind == EnvKind::Masked);
    if masked && !maskable(value.expose()) {
        return Err(format!(
            "{name}: a masked session variable needs at least {MASK_MIN} characters"
        ));
    }
    vault
        .put_value(&name, value.expose())
        .map_err(mono_core::err::text)?;
    Ok(format!("{name}: value replaced"))
}

fn rename(vault: Option<&Vault>, s: &Settings, key: &Key, to: &str) -> Result<String, String> {
    if let Key::Plain(scope, var) = key {
        check_name(to).map_err(|e| format!("{to}: {e}"))?;
        if EnvSettings::var(s, scope, to)
            .map_err(mono_core::err::text)?
            .is_some()
        {
            return Err(format!("{to} is taken"));
        }
        let mut v = EnvSettings::var(s, scope, var)
            .map_err(mono_core::err::text)?
            .ok_or_else(gone)?;
        to.clone_into(&mut v.name);
        env_edit(vault, s, scope, EnvOp::Put(v))?;
        env_edit(vault, s, scope, EnvOp::Remove(var.clone()))?;
        return Ok(format!("{var} renamed to {to}"));
    }
    let vault = need(vault)?;
    let from = writable(s, key)?;
    let me = vault
        .policy(&from)
        .map_err(mono_core::err::text)?
        .ok_or_else(gone)?;
    let stored = free_name(
        vault,
        s,
        to,
        &Claim {
            scope: &me.scope,
            profile: me.profile.as_deref(),
            except: Some(me.id),
        },
    )?;
    let to = stored.as_str();
    vault.rename(&from, to).map_err(mono_core::err::text)?;
    let mut scopes: Vec<Scope> = Vec::new();
    for (scope, _) in uses_of(s, &from)? {
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    for scope in scopes {
        env_edit(
            Some(vault),
            s,
            &scope,
            EnvOp::Retarget {
                from: from.clone(),
                to: to.to_owned(),
            },
        )?;
    }
    Ok(format!(
        "{} renamed to {}",
        secret_logical(&from),
        secret_logical(to)
    ))
}

fn delete(vault: Option<&Vault>, s: &Settings, key: &Key) -> Result<String, String> {
    if let Key::Plain(scope, var) = key {
        env_edit(vault, s, scope, EnvOp::Remove(var.clone()))?;
        return Ok(format!("{var} removed"));
    }
    let vault = need(vault)?;
    let name = writable(s, key)?;
    for (scope, v) in uses_of(s, &name)? {
        env_edit(Some(vault), s, &scope, EnvOp::Remove(v.name))?;
    }
    vault.delete(&name).map_err(mono_core::err::text)?;
    Ok(format!("{name} deleted"))
}

fn move_var(
    vault: Option<&Vault>,
    s: &Settings,
    from: &Scope,
    to: &Scope,
    v: EnvVar,
) -> Result<(), String> {
    if from == to {
        return Ok(());
    }
    if EnvSettings::var(s, to, &v.name)
        .map_err(mono_core::err::text)?
        .is_some()
    {
        return Err(format!("{} is set there already", v.name));
    }
    let name = v.name.clone();
    env_edit(vault, s, to, EnvOp::Put(v))?;
    env_edit(vault, s, from, EnvOp::Remove(name))
}

fn set_place(
    vault: Option<&Vault>,
    s: &Settings,
    key: &Key,
    place: &Place,
) -> Result<String, String> {
    if let Key::Plain(scope, var) = key {
        let to = place.env_scope()?;
        let v = EnvSettings::var(s, scope, var)
            .map_err(mono_core::err::text)?
            .ok_or_else(gone)?;
        move_var(vault, s, scope, &to, v)?;
        return Ok(format!("{var} moved"));
    }
    let vault = need(vault)?;
    let name = writable(s, key)?;
    if let Some(me) = vault.policy(&name).map_err(mono_core::err::text)? {
        let repos = place.repos();
        let claim = Claim {
            scope: &repos,
            profile: me.profile.as_deref(),
            except: Some(me.id),
        };
        place_clash(s, &me, &claim)?;
    }
    let uses = uses_of(s, &name)?;
    if let Some((_, first)) = uses.first() {
        let to = place.env_scopes();
        for scope in &to {
            if uses.iter().any(|(at, _)| at == scope) {
                continue;
            }
            if EnvSettings::var(s, scope, &first.name)
                .map_err(mono_core::err::text)?
                .is_some()
            {
                return Err(format!("{} is set there already", first.name));
            }
            env_edit(Some(vault), s, scope, EnvOp::Put(first.clone()))?;
        }
        for (from, v) in &uses {
            if !to.contains(from) {
                env_edit(Some(vault), s, from, EnvOp::Remove(v.name.clone()))?;
            }
        }
    }
    let repos = place.repos();
    vault
        .change_policy(&name, |p| p.scope = repos)
        .map_err(mono_core::err::text)?;
    Ok(format!("{name} moved"))
}

fn set_delivery(
    vault: Option<&Vault>,
    s: &Settings,
    key: &Key,
    deliver: Deliver,
) -> Result<String, String> {
    if matches!(key, Key::Plain(..)) {
        return Err("a plain variable is given at start only: move it to the vault first".into());
    }
    let vault = need(vault)?;
    let name = writable(s, key)?;
    let uses = uses_of(s, &name)?;
    match deliver {
        Deliver::Env { kind, branches } => {
            if !uses.is_empty() {
                return Err(format!("{name} is a session variable already"));
            }
            let var = secret_logical(&name).to_owned();
            check_name(&var).map_err(|e| format!("{var}: {e}: rename it first"))?;
            let place = vault
                .policy(&name)
                .map_err(mono_core::err::text)?
                .map_or(Place::Global, |p| Place::of(&p.scope));
            let v = EnvVar {
                name: var,
                value: EnvValue::Vault(name.clone()),
                kind,
                branches,
            };
            for scope in place.env_scopes() {
                env_edit(Some(vault), s, &scope, EnvOp::Put(v.clone()))?;
            }
            Ok(format!("{name}: given as a session variable"))
        }
        Deliver::Broker | Deliver::File => {
            for (scope, v) in uses {
                env_edit(Some(vault), s, &scope, EnvOp::Remove(v.name))?;
            }
            let (d, word) = if deliver == Deliver::File {
                (SecretDelivery::File, "a file")
            } else {
                (SecretDelivery::Broker, "the broker")
            };
            vault
                .change_policy(&name, |p| p.delivery = d)
                .map_err(mono_core::err::text)?;
            Ok(format!("{name}: given through {word}"))
        }
    }
}

fn move_to_vault(
    vault: Option<&Vault>,
    s: &Settings,
    scope: &Scope,
    var: &str,
) -> Result<String, String> {
    let vault = need(vault)?;
    let value = EnvSettings::plain_value(s, scope, var)
        .map_err(mono_core::err::text)?
        .ok_or_else(gone)?;
    let mut v = EnvSettings::var(s, scope, var)
        .map_err(mono_core::err::text)?
        .ok_or_else(gone)?;
    let repos = Place::of_scope(scope).repos();
    let stored = free_name(
        vault,
        s,
        var,
        &Claim {
            scope: &repos,
            ..Claim::GLOBAL
        },
    )?;
    if value.is_empty() {
        return Err(format!("{var}: an empty value has nothing to keep"));
    }
    vault
        .set(&stored, &value, repos, SecretApproval::AlwaysAsk)
        .map_err(mono_core::err::text)?;
    v.value = EnvValue::Vault(stored);
    env_edit(Some(vault), s, scope, EnvOp::Put(v))?;
    Ok(format!("{var} moved to the vault"))
}

#[cfg(test)]
mod tests;
