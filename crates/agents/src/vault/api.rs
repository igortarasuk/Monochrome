use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mono_core::domain::{RepoId, Secret, SecretAction, SecretApproval, SecretAudit, SecretId};
use mono_core::settings::is_secret_name;
use mono_core::store::Store;
use mono_core::store::secrets::{self, SecretSource, VaultAction, VaultActor, VaultOutcome};
use zeroize::Zeroizing;

use super::file::{self, Entries};
use super::identity::{Keyring, KeyringError, VaultKey, keyring_user, legacy_identity};
use super::legacy::{self, LegacyError};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Keyring(#[from] KeyringError),
    #[error("vault file {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("vault file {} is a symbolic link", path.display())]
    Symlink { path: PathBuf },
    #[error("vault file {} is not a readable vault", path.display())]
    Corrupt { path: PathBuf },
    #[error("vault file {} is sealed under another key", path.display())]
    Foreign { path: PathBuf },
    #[error("vault file {} has no key in the keyring", path.display())]
    MissingKey { path: PathBuf },
    #[error("vault file {} could not be encrypted", path.display())]
    Encrypt { path: PathBuf },
    #[error("vault store: {0}")]
    Store(String),
}

impl From<mono_core::store::Error> for Error {
    fn from(e: mono_core::store::Error) -> Self {
        Error::Store(e.to_string())
    }
}

pub struct Vault {
    path: PathBuf,
    key: VaultKey,
    entries: Mutex<Entries>,
    store: Mutex<Store>,
    touched: Mutex<BTreeSet<String>>,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("entries", &self.lock_entries().len())
            .finish_non_exhaustive()
    }
}

impl Vault {
    pub fn open(db: &Path, keyring: &dyn Keyring) -> Result<Self, Error> {
        let dir = db.parent().unwrap_or(Path::new("."));
        let dir = std::fs::canonicalize(dir).map_err(|source| Error::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let path = dir.join(file::FILE_NAME);
        let store = Store::open(db).map_err(|e| Error::Store(format!("{e:#}")))?;
        let exists = path.symlink_metadata().is_ok();
        let key = VaultKey::load(keyring, &keyring_user(&path), !exists)?
            .ok_or_else(|| Error::MissingKey { path: path.clone() })?;
        let entries = if exists {
            file::read(&path, &key)?
        } else {
            migrate(&dir.join(file::LEGACY_NAME), &path, &key, keyring)?
        };
        let vault = Self {
            path,
            key,
            entries: Mutex::new(entries),
            store: Mutex::new(store),
            touched: Mutex::new(BTreeSet::new()),
        };
        Ok(vault)
    }

    pub fn set(
        &self,
        name: &str,
        value: &str,
        scope: Vec<RepoId>,
        approval: SecretApproval,
    ) -> Result<(), Error> {
        self.audited(Some(name), VaultActor::Engineer, VaultAction::Set, || {
            self.put(name, value)?;
            upsert_policy(&self.lock_store(), name, scope, approval)?;
            Ok(((), VaultOutcome::Ok))
        })
    }

    pub fn remove(&self, name: &str) -> Result<bool, Error> {
        self.remove_as(name, VaultActor::Engineer)
    }

    pub fn names(&self) -> Result<Vec<String>, Error> {
        self.audited(None, VaultActor::Engineer, VaultAction::Names, || {
            Ok((
                self.lock_entries().keys().cloned().collect(),
                VaultOutcome::Ok,
            ))
        })
    }

    pub(crate) fn get(
        &self,
        name: &str,
        actor: VaultActor,
    ) -> Result<Option<Zeroizing<String>>, Error> {
        self.audited(Some(name), actor, VaultAction::Get, || {
            let v = self.lock_entries().get(name).cloned();
            let outcome = outcome_of(v.is_some());
            Ok((v, outcome))
        })
    }

    pub(crate) fn values(&self) -> Result<Vec<mono_core::redact::Named>, Error> {
        self.values_as(VaultActor::Broker)
    }

    pub fn values_for_remask(&self) -> Result<Vec<mono_core::redact::Named>, Error> {
        self.values_as(VaultActor::App)
    }

    pub(crate) fn values_as(
        &self,
        actor: VaultActor,
    ) -> Result<Vec<mono_core::redact::Named>, Error> {
        let names: Vec<String> = self.lock_entries().keys().cloned().collect();
        let mut out = Vec::with_capacity(names.len());
        for name in names {
            if let Some(v) = self.get(&name, actor)? {
                out.push((name, v));
            }
        }
        Ok(out)
    }

    pub(crate) fn policy(&self, name: &str) -> Result<Option<Secret>, Error> {
        Ok(secrets::get_by_name(self.lock_store().conn(), name)?)
    }

    pub(crate) fn secret_audit(&self, row: &SecretAudit) -> Result<i64, Error> {
        Ok(secrets::audit(self.lock_store().conn(), row)?)
    }

    pub(crate) fn put_value(&self, name: &str, value: &str) -> Result<(), Error> {
        self.audited(Some(name), VaultActor::Engineer, VaultAction::Set, || {
            self.put(name, value)?;
            ensure_policy(&self.lock_store(), name)?;
            Ok(((), VaultOutcome::Ok))
        })
    }

    pub(crate) fn ensure_policy(&self, name: &str) -> Result<Secret, Error> {
        let store = self.lock_store();
        policy_of(&store, name)
    }

    pub(crate) fn change_policy(
        &self,
        name: &str,
        change: impl FnOnce(&mut Secret),
    ) -> Result<Secret, Error> {
        let store = self.lock_store();
        let mut s = policy_of(&store, name)?;
        change(&mut s);
        secrets::update(store.conn(), &s)?;
        Ok(s)
    }

    pub(crate) fn change_policy_audited(
        &self,
        name: &str,
        change: impl FnOnce(&mut Secret),
        reason: &str,
    ) -> Result<Secret, Error> {
        let store = self.lock_store();
        let tx = store.conn().unchecked_transaction().map_err(sql)?;
        let mut s = policy_of(&store, name)?;
        change(&mut s);
        secrets::audit(
            &tx,
            &SecretAudit {
                id: 0,
                secret: s.id,
                session: None,
                action: SecretAction::Policy,
                argv: None,
                at: time::OffsetDateTime::now_utc(),
                exit_code: None,
                reason: Some(reason.to_owned()),
            },
        )?;
        secrets::update(&tx, &s)?;
        tx.commit().map_err(sql)?;
        Ok(s)
    }

    pub(crate) fn rename(&self, from: &str, to: &str) -> Result<(), Error> {
        self.audited(Some(to), VaultActor::Engineer, VaultAction::Set, || {
            let store = self.lock_store();
            let conn = store.conn();
            let mut entries = self.lock_entries();
            if entries.contains_key(to) || secrets::get_by_name(conn, to)?.is_some() {
                return Err(Error::Store(format!("{to} is taken")));
            }
            if let Some(value) = entries.get(from).cloned() {
                let mut next = entries.clone();
                next.remove(from);
                next.insert(to.to_owned(), value);
                file::write(&self.path, &next, &self.key)?;
                *entries = next;
            }
            drop(entries);
            if let Some(mut s) = secrets::get_by_name(conn, from)? {
                to.clone_into(&mut s.name);
                secrets::update(conn, &s)?;
            }
            let mut touched = self.lock_touched();
            touched.insert(from.to_owned());
            touched.insert(to.to_owned());
            secrets::vault_audit(
                conn,
                Some(from),
                VaultActor::Engineer,
                VaultAction::Remove,
                VaultOutcome::Ok,
            )?;
            Ok(((), VaultOutcome::Ok))
        })
    }

    pub(crate) fn delete(&self, name: &str) -> Result<bool, Error> {
        let removed = self.remove_as(name, VaultActor::Engineer)?;
        let store = self.lock_store();
        let dropped = match secrets::get_by_name(store.conn(), name)? {
            Some(s) => secrets::delete(store.conn(), s.id)?,
            None => false,
        };
        Ok(removed || dropped)
    }

    pub(crate) fn record_given(&self, names: &[String], session: &str) -> Result<(), Error> {
        let session = uuid::Uuid::parse_str(session)
            .ok()
            .map(mono_core::domain::SessionId);
        let store = self.lock_store();
        for name in names {
            if let Some(s) = secrets::get_by_name(store.conn(), name)? {
                secrets::audit(
                    store.conn(),
                    &SecretAudit {
                        id: 0,
                        secret: s.id,
                        session,
                        action: mono_core::domain::SecretAction::Env,
                        argv: None,
                        at: time::OffsetDateTime::now_utc(),
                        exit_code: None,
                        reason: None,
                    },
                )?;
            }
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn listing(
        &self,
        scopes: &[mono_core::settings::Scope],
    ) -> Result<(Vec<Secret>, Vec<mono_core::settings::EnvRow>), Error> {
        let store = self.lock_store();
        let policies = secrets::list(store.conn())?;
        let mut rows = Vec::new();
        for scope in scopes {
            let read = mono_core::settings::EnvSettings::rows_in(store.conn(), scope);
            rows.extend(read.map_err(sql)?);
        }
        Ok((policies, rows))
    }

    pub fn install(self: &Arc<Self>, db: &Path) -> Result<(), Error> {
        secrets::install_source(db, Arc::new(Source(self.clone())));
        let moved = self.migrate_plain();
        if moved.is_err() {
            secrets::remove_source(db);
        }
        moved
    }

    fn remove_as(&self, name: &str, actor: VaultActor) -> Result<bool, Error> {
        self.audited(Some(name), actor, VaultAction::Remove, || {
            self.lock_touched().insert(name.to_owned());
            let mut entries = self.lock_entries();
            if !entries.contains_key(name) {
                return Ok((false, VaultOutcome::Absent));
            }
            let mut next = entries.clone();
            next.remove(name);
            file::write(&self.path, &next, &self.key)?;
            *entries = next;
            Ok((true, VaultOutcome::Ok))
        })
    }

    fn put(&self, name: &str, value: &str) -> Result<(), Error> {
        self.lock_touched().insert(name.to_owned());
        let mut entries = self.lock_entries();
        let mut next = entries.clone();
        next.insert(name.to_owned(), Zeroizing::new(value.to_owned()));
        file::write(&self.path, &next, &self.key)?;
        *entries = next;
        Ok(())
    }

    fn audited<T>(
        &self,
        name: Option<&str>,
        actor: VaultActor,
        action: VaultAction,
        op: impl FnOnce() -> Result<(T, VaultOutcome), Error>,
    ) -> Result<T, Error> {
        let result = op();
        let outcome = match &result {
            Ok((_, o)) => *o,
            Err(_) => VaultOutcome::Failed,
        };
        secrets::vault_audit(self.lock_store().conn(), name, actor, action, outcome)?;
        result.map(|(v, _)| v)
    }

    fn migrate_plain(&self) -> Result<(), Error> {
        let store = self.lock_store();
        let conn = store.conn();
        match secrets::atomic_secure_delete(conn, || self.move_rows(&store)) {
            Ok(moved) => {
                if moved {
                    secrets::truncate_wal(conn)?;
                }
                Ok(())
            }
            Err(MoveFailed { error, names }) => {
                let (actor, action) = (VaultActor::Migration, VaultAction::Migrate);
                for name in &names {
                    let outcome = VaultOutcome::Failed;
                    secrets::vault_audit(conn, Some(name), actor, action, outcome)?;
                }
                Err(error)
            }
        }
    }

    fn move_rows(&self, store: &Store) -> Result<bool, MoveFailed> {
        let conn = store.conn();
        let names = secrets::plain_names(conn)?;
        if names.is_empty() {
            return Ok(false);
        }
        let fail = |error: Error| MoveFailed {
            error,
            names: names.clone(),
        };
        let mut entries = self.lock_entries();
        let mut next = entries.clone();
        {
            let touched = self.lock_touched();
            for name in &names {
                let plain = secrets::plain_value(conn, name).map_err(|e| fail(e.into()))?;
                if let Some(v) = plain
                    && !touched.contains(name)
                {
                    next.insert(name.clone(), Zeroizing::new(v));
                }
            }
        }
        file::write(&self.path, &next, &self.key).map_err(fail)?;
        *entries = next;
        drop(entries);
        let (actor, action) = (VaultActor::Migration, VaultAction::Migrate);
        for name in &names {
            ensure_policy(store, name).map_err(fail)?;
            secrets::plain_clear(conn, name).map_err(|e| fail(e.into()))?;
            secrets::vault_audit(conn, Some(name), actor, action, VaultOutcome::Ok)
                .map_err(|e| fail(e.into()))?;
        }
        Ok(true)
    }

    fn lock_touched(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.touched.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_entries(&self) -> MutexGuard<'_, Entries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn migrate(
    legacy: &Path,
    path: &Path,
    key: &VaultKey,
    keyring: &dyn Keyring,
) -> Result<Entries, Error> {
    let Some(bytes) = file::read_raw(legacy)? else {
        return Ok(Entries::new());
    };
    let identity =
        legacy_identity(keyring, &keyring_user(legacy))?.ok_or_else(|| Error::MissingKey {
            path: legacy.to_path_buf(),
        })?;
    let plain = legacy::decrypt(&bytes, &identity).map_err(|e| match e {
        LegacyError::Foreign => Error::Foreign {
            path: legacy.to_path_buf(),
        },
        LegacyError::Corrupt | LegacyError::BadIdentity => Error::Corrupt {
            path: legacy.to_path_buf(),
        },
    })?;
    let entries = file::decode(legacy, &plain)?;
    file::write(path, &entries, key)?;
    let backup = legacy.with_file_name(file::LEGACY_BACKUP);
    let io = |source| Error::Io {
        path: legacy.to_path_buf(),
        source,
    };
    std::fs::rename(legacy, &backup).map_err(io)?;
    file::sync_dir(&backup).map_err(io)?;
    tracing::info!(
        "vault moved from {} to {}; the old file is kept as {}",
        legacy.display(),
        path.display(),
        backup.display()
    );
    Ok(entries)
}

fn policy_of(store: &Store, name: &str) -> Result<Secret, Error> {
    ensure_policy(store, name)?;
    match secrets::get_by_name(store.conn(), name)? {
        Some(s) => Ok(s),
        None => Err(Error::Store(format!("{name}: no policy after adding one"))),
    }
}

fn sql(e: impl fmt::Display) -> Error {
    Error::Store(e.to_string())
}

struct MoveFailed {
    error: Error,
    names: Vec<String>,
}

impl From<mono_core::store::Error> for MoveFailed {
    fn from(e: mono_core::store::Error) -> Self {
        Self {
            error: e.into(),
            names: Vec::new(),
        }
    }
}

fn outcome_of(found: bool) -> VaultOutcome {
    if found {
        VaultOutcome::Ok
    } else {
        VaultOutcome::Absent
    }
}

fn upsert_policy(
    store: &Store,
    name: &str,
    scope: Vec<RepoId>,
    approval: SecretApproval,
) -> Result<(), Error> {
    let conn = store.conn();
    match secrets::get_by_name(conn, name)? {
        Some(mut s) => {
            s.scope = scope;
            s.approval = approval;
            secrets::update(conn, &s)?;
        }
        None => secrets::insert(conn, &new_secret(name, scope, approval))?,
    }
    Ok(())
}

fn ensure_policy(store: &Store, name: &str) -> Result<(), Error> {
    let conn = store.conn();
    if secrets::get_by_name(conn, name)?.is_none() {
        let s = new_secret(name, Vec::new(), SecretApproval::AlwaysAsk);
        secrets::insert(conn, &s)?;
    }
    Ok(())
}

fn new_secret(name: &str, scope: Vec<RepoId>, approval: SecretApproval) -> Secret {
    Secret {
        id: SecretId::new(),
        name: name.to_owned(),
        scope,
        approval,
        created_at: time::OffsetDateTime::now_utc(),
        delivery: mono_core::domain::SecretDelivery::Broker,
        note: String::new(),
        allow_shell: false,
        profile: None,
    }
}

struct Source(Arc<Vault>);

fn served(name: &str) -> Result<(), String> {
    if is_secret_name(name) {
        Ok(())
    } else {
        Err(format!("{name} is not a setting the vault serves"))
    }
}

impl SecretSource for Source {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        served(name)?;
        let v = self
            .0
            .get(name, VaultActor::App)
            .map_err(mono_core::err::text)?;
        Ok(v.map(|z| z.as_str().to_owned()))
    }

    fn put(&self, name: &str, value: &str) -> Result<(), String> {
        served(name)?;
        let v = &self.0;
        v.audited(Some(name), VaultActor::App, VaultAction::Set, || {
            v.put(name, value)?;
            ensure_policy(&v.lock_store(), name)?;
            Ok(((), VaultOutcome::Ok))
        })
        .map_err(mono_core::err::text)
    }

    fn remove(&self, name: &str) -> Result<bool, String> {
        served(name)?;
        self.0
            .remove_as(name, VaultActor::App)
            .map_err(mono_core::err::text)
    }

    fn contains(&self, name: &str) -> Result<bool, String> {
        served(name)?;
        let v = &self.0;
        v.audited(Some(name), VaultActor::App, VaultAction::Names, || {
            let found = v.lock_entries().contains_key(name);
            Ok((found, outcome_of(found)))
        })
        .map_err(mono_core::err::text)
    }
}

#[cfg(test)]
mod tests;
