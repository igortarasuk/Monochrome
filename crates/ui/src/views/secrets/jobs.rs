use std::path::PathBuf;
use std::sync::Arc;

use mono_agents::audit::AuditStore;
use mono_agents::policy::Gatekeeper;
use mono_agents::secrets::{self, Catalog, Edit, Key, Revealed, Use};
use mono_agents::vault::{Shut, Vault};
use mono_core::domain::SecretAudit;
use mono_core::settings::Settings;

#[derive(Clone, Default)]
pub(super) struct Env {
    pub(super) db: Option<PathBuf>,
    pub(super) gate: Option<Arc<Gatekeeper>>,
    pub(super) archive: Option<Arc<AuditStore>>,
}

impl std::fmt::Debug for Env {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Env")
    }
}

impl Env {
    fn settings(&self) -> Result<Settings, String> {
        self.db
            .as_deref()
            .and_then(crate::views::repo::jobs::open_settings_at)
            .ok_or_else(|| "the settings are not open".to_owned())
    }

    fn vault(&self) -> Option<Arc<Vault>> {
        self.open().ok()
    }

    fn open(&self) -> Result<Arc<Vault>, Shut> {
        self.gate.as_ref().ok_or(Shut::Closed)?.open_vault()
    }

    pub(super) fn read(&self) -> Result<Catalog, String> {
        let s = self.settings()?;
        match self.open() {
            Ok(vault) => secrets::catalog(Some(&vault), secrets::VAULT_SHUT, &s),
            Err(Shut::Closed) => secrets::catalog(None, secrets::VAULT_SHUT, &s),
            Err(Shut::Failed(why)) => {
                let shut = format!("{}: {why}", secrets::VAULT_SHUT);
                secrets::catalog(None, &shut, &s)
            }
        }
    }

    pub(super) fn history(&self, key: &Key) -> Result<Vec<SecretAudit>, String> {
        secrets::history(&self.settings()?, key)
    }

    pub(super) fn reveal(&self, key: &Key, why: Use) -> Result<Revealed, String> {
        let s = self.settings()?;
        secrets::reveal(
            self.vault().as_deref(),
            self.archive.as_deref(),
            &s,
            key,
            why,
        )
    }

    pub(super) fn apply(&self, edit: Edit) -> Result<String, String> {
        secrets::apply(
            self.vault().as_deref(),
            self.archive.as_deref(),
            &self.settings()?,
            edit,
        )
    }
}

#[cfg(test)]
mod tests;
